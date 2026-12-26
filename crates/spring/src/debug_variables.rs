//! Which of a paused program's variables a place in the source names
//! (`Extension::debug_variable_path`). Only names are looked at: nothing here
//! may need the program to run any of its code to give the value.
//!
//! The debugger knows the variables of one frame, by name. So a name counts
//! only when it means the same variable where the pointer is as it does where
//! that frame is paused: another method's `order`, or the `i` of another loop,
//! must not be given this frame's value.
//!
//! What the frame does not list itself is reached the way the compiler does:
//! an object of an inner class holds the one around it (`this$0`) and copies of
//! the variables it was made among (`val$order`). A `static` field is in no
//! object, so the debugger evaluates its name, but only when that sets nothing
//! off: neither the class's initialization nor a `toString()`. One inherited
//! from another file is looked for among those of the paused class.

use fg_extension::{DebugHeldField, DebugVariablePath, DebugVariableStart, DebugVariableStep, Walk, walk_tree};
use tree_sitter::{Node, Tree};

pub fn debug_variable_path(language_id: &str, tree: &Tree, source: &str, byte: usize, paused_byte: usize) -> Option<DebugVariablePath> {
    match language_id {
        crate::JAVA => {}
        crate::KOTLIN => return crate::debug_variables_kotlin::variable_path(tree, source, byte, paused_byte),
        _ => return None,
    }
    let node = node_at(tree, byte)?;
    let paused = node_at(tree, paused_byte)?;
    let mut fields = Vec::new();
    let mut root = whole_name(node)?;
    while root.kind() == "field_access" {
        // `super` between the two is not a field of the object's own.
        if root.named_child_count() != 2 {
            return None;
        }
        let field = root.child_by_field_name("field")?;
        if field.kind() == "this" {
            break;
        }
        fields.push(text(field, source));
        root = root.child_by_field_name("object")?;
    }
    let mut path = match root.kind() {
        "this" => {
            is_same_object(root, paused).then_some(())?;
            DebugVariablePath::listed(["this"])
        }
        "field_access" => {
            let name = text(root.child_by_field_name("object")?, source);
            let mut types = is_same_object(root, paused).then(|| objects_around(paused))?;
            let outer = types.position(|it| name_of(it, source) == Some(name))?;
            path_to_outer(paused, outer, &format!("{name}.this"))
        }
        "identifier" => match fields.last().and_then(|field| static_field_of(root, field, paused, source)) {
            Some(path) => {
                fields.pop();
                path
            }
            None => variable_path(root, paused, source)?,
        },
        _ => return None,
    };
    path.steps.extend(fields.into_iter().rev().map(DebugVariableStep::named));
    Some(path)
}

/// `Extension::debug_element_count`: an array's length, and in Kotlin the size
/// of a collection too, which is a property there.
pub fn element_count(language_id: &str, kind: &str, elements: usize, name: &str) -> Option<String> {
    let is_array = kind.ends_with("[]");
    let is_count = match language_id {
        crate::JAVA => is_array && name == "length",
        crate::KOTLIN => (is_array || elements > 0) && name == "size",
        _ => false,
    };
    is_count.then(|| "int".to_string())
}

/// `Extension::debug_held_field`: Kotlin's `Ref$IntRef` and the like, in which a
/// variable is that a lambda or an object changes.
pub fn held_field(language_id: &str, kind: &str) -> Option<DebugHeldField> {
    let of = kind.rsplit('.').next()?.strip_prefix("Ref$").filter(|_| language_id == crate::KOTLIN)?;
    Some(DebugHeldField { name: "element".to_string(), is_plain: of != "ObjectRef" })
}

/// The smallest node over the character at `byte`.
pub(crate) fn node_at(tree: &Tree, byte: usize) -> Option<Node<'_>> {
    tree.root_node().descendant_for_byte_range(byte, byte + 1)
}

pub(crate) fn text<'a>(node: Node, source: &'a str) -> &'a str {
    &source[node.byte_range()]
}

/// The expression that ends in `node`'s name (`order.id` for its `id`); `None`
/// when `node` does not name a variable.
fn whole_name(node: Node) -> Option<Node> {
    if !matches!(node.kind(), "identifier" | "this") {
        return None;
    }
    let parent = node.parent()?;
    let is = |field: &str| parent.child_by_field_name(field) == Some(node);
    match parent.kind() {
        "field_access" if is("field") => Some(parent),
        "method_reference" => (parent.child(0) == Some(node)).then_some(node),
        "method_invocation"
        | "method_declaration"
        | "constructor_declaration"
        | "compact_constructor_declaration"
        | "class_declaration"
        | "record_declaration"
        | "enum_declaration"
        | "interface_declaration"
        | "annotation_type_declaration"
        | "annotation_type_element_declaration"
        | "enum_constant"
            if is("name") =>
        {
            None
        }
        "element_value_pair" if is("key") => None,
        "scoped_identifier" | "annotation" | "marker_annotation" | "package_declaration" | "import_declaration"
        | "labeled_statement" | "break_statement" | "continue_statement" | "record_pattern" | "receiver_parameter"
        | "explicit_constructor_invocation" => None,
        _ => Some(node),
    }
}

/// How the frame paused at `paused` reaches the variable `name` stands for.
fn variable_path(name: Node, paused: Node, source: &str) -> Option<DebugVariablePath> {
    let written = text(name, source);
    let here = declaration(name, written, source);
    let there = declaration(paused, written, source);
    match here {
        Some(Declaration::Local(scope)) => {
            // A lambda, a loop or a `catch` may start further along the line.
            let starts_there = scope.start_position().row == paused.start_position().row && scope.start_byte() > paused.start_byte();
            if !(there == here || starts_there) {
                return None;
            }
            let is_captured = enclosing_type(paused).is_some_and(|object| is_inside(object, scope));
            let mut path = DebugVariablePath::listed(is_captured.then_some("this"));
            path.steps.push(if is_captured { held_by_this(vec![format!("val${written}")], written, written) } else { DebugVariableStep::named(written) });
            Some(path)
        }
        Some(Declaration::Field(declaring)) if there == here && is_same_object(name, paused) => {
            let object = enclosing_type(paused)?;
            // One of an enum's constants with a body is an object of the enum.
            let is_its_own = object.parent().is_some_and(|parent| parent.kind() == "enum_constant" && enclosing_type(parent) == Some(declaring));
            let outer = objects_around(paused).position(|object| object == declaring).or(is_its_own.then_some(0))?;
            let mut path = path_to_outer(paused, outer, written);
            path.steps.push(DebugVariableStep::named(written));
            Some(path)
        }
        Some(Declaration::Static(declaring)) if there == here => static_field(declaring, written, written, paused, source),
        // Inherited, unless it is written like a type.
        None if there.is_none() && is_same_object(name, paused) => {
            let is_constant = written.len() > 1 && !written.contains(char::is_lowercase);
            let path = DebugVariablePath::listed(["this", written]);
            if is_constant || is_in_static_code(paused) {
                let steps = vec![DebugVariableStep::named(written)];
                return (is_constant || !written.starts_with(char::is_uppercase)).then_some(DebugVariablePath { start: DebugVariableStart::Static, steps });
            }
            (!written.starts_with(char::is_uppercase)).then_some(path)
        }
        _ => None,
    }
}

/// Whether the code at `node` has no `this`.
fn is_in_static_code(node: Node) -> bool {
    std::iter::successors(Some(node), |node| node.parent())
        .take_while(|node| !is_type(*node))
        .any(|node| node.kind() == "static_initializer" || matches!(node.kind(), "method_declaration" | "field_declaration") && has_modifier(node, "static"))
}

fn is_inside(node: Node, outer: Node) -> bool {
    node != outer && outer.start_byte() <= node.start_byte() && node.end_byte() <= outer.end_byte()
}

/// Whether `this` is the same one at `node` and at `paused`.
fn is_same_object(node: Node, paused: Node) -> bool {
    enclosing_type(node).is_some_and(|it| Some(it) == enclosing_type(paused))
}

/// A field the compiler gave the class of `this` to hold what is around it.
/// `field` would hide that, were it inherited.
pub(crate) fn held_by_this(names: Vec<String>, written: &str, field: &str) -> DebugVariableStep {
    DebugVariableStep { names, written: written.to_string(), unless_beside: vec![field.to_string()] }
}

/// The types of the objects that code at `node` can name fields of: that of
/// `this`, that of the object around it, and so on.
fn objects_around<'tree>(node: Node<'tree>) -> impl Iterator<Item = Node<'tree>> {
    std::iter::successors(enclosing_type(node), |inner| object_around(*inner))
}

/// The type of the object that each object of `inner` belongs to, if any.
fn object_around(inner: Node) -> Option<Node> {
    if !matches!(inner.kind(), "class_declaration" | "class_body") || has_modifier(inner, "static") {
        return None;
    }
    let mut node = inner.parent()?;
    while !is_type(node) {
        // Code with no `this`, or none yet.
        let is_static = match node.kind() {
            "static_initializer" | "enum_constant" | "explicit_constructor_invocation" => true,
            "method_declaration" | "field_declaration" => has_modifier(node, "static"),
            _ => false,
        };
        if is_static {
            return None;
        }
        node = node.parent()?;
    }
    // What an interface or an annotation declares is `static`.
    (!matches!(node.kind(), "interface_declaration" | "annotation_type_declaration") || !is_member(inner)).then_some(node)
}

/// Whether `declaration` is declared in a type itself, not in its code.
fn is_member(declaration: Node) -> bool {
    declaration
        .parent()
        .is_some_and(|parent| matches!(parent.kind(), "class_body" | "interface_body" | "enum_body_declarations" | "annotation_type_body"))
}

/// The path to the object that is number `outer` of those around `paused`,
/// called `written`; `this` for the first.
fn path_to_outer(paused: Node, outer: usize, written: &str) -> DebugVariablePath {
    let mut path = DebugVariablePath::listed(["this"]);
    for object in objects_around(paused).skip(1).take(outer) {
        // Numbered by how deep in it is: javac counts only the types with an
        // object around them, Eclipse's compiler, which jdt.ls has, all.
        let inner = objects_around(object).count() - 1;
        let all = std::iter::successors(object.parent().and_then(enclosing_type), |it| it.parent().and_then(enclosing_type)).count();
        let mut names = vec![format!("this${inner}")];
        if all != inner {
            names.push(format!("this${all}"));
        }
        path.steps.push(held_by_this(names, written, written));
    }
    path
}

fn has_modifier(declaration: Node, modifier: &str) -> bool {
    let mut cursor = declaration.walk();
    declaration.children(&mut cursor).filter(|child| child.kind() == "modifiers").any(|modifiers| {
        let mut cursor = modifiers.walk();
        modifiers.children(&mut cursor).any(|child| child.kind() == modifier)
    })
}

fn name_of<'a>(declaration: Node, source: &'a str) -> Option<&'a str> {
    Some(text(declaration.child_by_field_name("name")?, source))
}

/// How the debugger gets the value of `field` of the type called as `root` is:
/// `Shop.count`.
fn static_field_of(root: Node, field: &str, paused: Node, source: &str) -> Option<DebugVariablePath> {
    let name = text(root, source);
    if declaration(root, name, source).is_some() {
        return None;
    }
    let declaring = std::iter::successors(enclosing_type(root), |it| it.parent().and_then(enclosing_type)).find_map(|around| {
        let is_it = |it: &Node| is_type(*it) && name_of(*it, source) == Some(name);
        let body = around.child_by_field_name("body").unwrap_or(around);
        let mut cursor = body.walk();
        Some(around).filter(is_it).or_else(|| body.named_children(&mut cursor).find(is_it))
    })?;
    static_field(declaring, field, &format!("{name}.{field}"), paused, source)
}

/// How the debugger gets the value of the `static` field `name` of `declaring`,
/// which the paused code calls `expression`.
fn static_field(declaring: Node, name: &str, expression: &str, paused: Node, source: &str) -> Option<DebugVariablePath> {
    let declared = declaring_node(declaring, name, source).filter(|declared| is_static(*declared))?;
    let kind = declared.parent()?.child_by_field_name("type").filter(|_| declared.kind() == "variable_declarator");
    // Those have no code to show them by, unless it is an array of them.
    let is_plain = declared.child_by_field_name("dimensions").is_none()
        && kind.is_some_and(|kind| {
            matches!(kind.kind(), "integral_type" | "floating_point_type" | "boolean_type") || text(kind, source) == "String"
        });
    let is_final = has_modifier(declared.parent()?, "final") || declared.parent()?.kind() == "constant_declaration";
    let constant = declared.child_by_field_name("value").filter(|value| is_plain && is_final && is_literal(*value));
    // Naming a field of another class may be what initializes that one: the
    // debugger does not put a constant's value in its place, as compilers do.
    let expression = match constant {
        _ if is_initialized(declaring, paused) => expression.to_string(),
        Some(value) => format!("({}) {}", text(kind?, source), text(value, source)),
        None => return None,
    };
    let step = |expression: String| DebugVariableStep { names: vec![expression], written: name.to_string(), unless_beside: Vec::new() };
    let steps = if is_plain {
        vec![step(expression)]
    } else {
        // The debugger runs the `toString()` of what an expression gives, but
        // not of what an array has in it.
        vec![step(format!("java.util.stream.Stream.of((Object) {expression}).toArray()")), step("0".to_string())]
    };
    Some(DebugVariablePath { start: DebugVariableStart::Evaluated, steps })
}

fn is_literal(value: Node) -> bool {
    let value = if value.kind() == "unary_expression" { value.child_by_field_name("operand").unwrap_or(value) } else { value };
    matches!(value.kind(), "true" | "false") || value.kind().ends_with("_literal") && value.kind() != "class_literal"
}

/// Whether the class `declaring` has been initialized, or is being, when the
/// program is at `paused`: it runs code of that class, or of a class that only
/// such code makes objects of.
fn is_initialized(declaring: Node, paused: Node) -> bool {
    std::iter::successors(enclosing_type(paused), |inner| {
        let around = inner.parent().and_then(enclosing_type)?;
        (!is_member(*inner) || object_around(*inner).is_some()).then_some(around)
    })
    .any(|it| it == declaring)
}

/// Where a variable is declared: the part of the source that knows its name.
#[derive(PartialEq)]
enum Declaration<'tree> {
    Local(Node<'tree>),
    Field(Node<'tree>),
    /// A constant or a `static` field, which no object holds.
    Static(Node<'tree>),
}

/// The declaration `name` stands for at `node`, the innermost there is.
fn declaration<'tree>(node: Node<'tree>, name: &str, source: &str) -> Option<Declaration<'tree>> {
    let mut scope = Some(node);
    while let Some(node) = scope {
        // A record's compact constructor has the components as parameters, and
        // sets the fields of the same names only at its end.
        if node.kind() == "compact_constructor_declaration"
            && enclosing_type(node).is_some_and(|record| declaring_node(record, name, source).is_some_and(|it| it.kind() == "formal_parameter"))
        {
            return Some(Declaration::Local(node));
        }
        if (is_type(node) || is_local_scope(node))
            && let Some(declared) = declaring_node(node, name, source)
        {
            return Some(match () {
                () if !is_type(node) => Declaration::Local(node),
                () if is_static(declared) => Declaration::Static(node),
                () => Declaration::Field(node),
            });
        }
        scope = node.parent();
    }
    None
}

/// Whether `node` declares a type, an anonymous one included: what has a `this`.
fn is_type(node: Node) -> bool {
    match node.kind() {
        "class_declaration" | "record_declaration" | "enum_declaration" | "interface_declaration" | "annotation_type_declaration" => {
            true
        }
        "class_body" => node
            .parent()
            .is_some_and(|parent| matches!(parent.kind(), "object_creation_expression" | "enum_constant")),
        _ => false,
    }
}

fn enclosing_type(node: Node) -> Option<Node> {
    let mut node = node;
    while !is_type(node) {
        node = node.parent()?;
    }
    Some(node)
}

fn is_local_scope(node: Node) -> bool {
    matches!(
        node.kind(),
        "method_declaration"
            | "constructor_declaration"
            | "compact_constructor_declaration"
            | "lambda_expression"
            | "block"
            | "constructor_body"
            | "for_statement"
            | "enhanced_for_statement"
            | "try_with_resources_statement"
            | "catch_clause"
            | "switch_block"
            | "switch_rule"
    )
}

/// The node that declares `name` in `scope` itself, not in a scope inside it.
fn declaring_node<'tree>(scope: Node<'tree>, name: &str, source: &str) -> Option<Node<'tree>> {
    let mut found = None;
    walk_tree(scope, |node, depth| {
        if depth > 0 && (is_type(node) || is_local_scope(node)) {
            return Walk::Skip;
        }
        let named = match node.kind() {
            "variable_declarator" | "formal_parameter" | "catch_formal_parameter" | "resource" | "instanceof_expression"
            | "enhanced_for_statement" => node.child_by_field_name("name"),
            "enum_constant" => {
                if node.child_by_field_name("name").is_some_and(|constant| text(constant, source) == name) {
                    found = Some(node);
                }
                return Walk::Skip;
            }
            "lambda_expression" => node.child_by_field_name("parameters").filter(|parameter| parameter.kind() == "identifier"),
            "type_pattern" | "record_pattern_component" => {
                let last = node.named_child_count().checked_sub(1);
                last.and_then(|last| node.named_child(last as _)).filter(|name| name.kind() == "identifier")
            }
            "identifier" if node.parent().is_some_and(|parent| parent.kind() == "inferred_parameters") => Some(node),
            _ => None,
        };
        if named.is_some_and(|named| text(named, source) == name) {
            found = Some(node);
        }
        if found.is_some() { Walk::Stop } else { Walk::Descend }
    });
    found
}

/// Whether the field `declared` belongs to no object.
fn is_static(declared: Node) -> bool {
    let Some(declaration) = declared.parent() else { return false };
    declared.kind() == "enum_constant" || declaration.kind() == "constant_declaration" || has_modifier(declaration, "static")
}

#[cfg(test)]
#[path = "debug_variables_test.rs"]
pub(crate) mod debug_variables_test;
