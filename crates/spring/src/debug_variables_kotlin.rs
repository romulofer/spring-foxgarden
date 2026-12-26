//! The same as `debug_variables.rs` for Kotlin, whose variables the debugger
//! knows by the names `debug_stand_in::variable_name` gives. What `this` is in a
//! lambda depends on the function that is given it: only the frame tells whether
//! the lambda has one of its own. The compiler holds what is around an object as
//! Java's does, but calls the object around always `this$0`, also in a function
//! made of a lambda, and a copy of a variable `$order`. The properties of a file,
//! of an `object` and of a `companion object` are `static` fields: of the file's
//! class, the object's, and the one the companion is in.

use fg_extension::{DebugVariablePath, DebugVariableStart, DebugVariableStep, Walk, walk_tree};
use tree_sitter::{Node, Tree};

use crate::debug_stand_in::LAMBDAS_THIS;
use crate::debug_variables::{held_by_this, node_at, text};

pub fn variable_path(tree: &Tree, source: &str, byte: usize, paused_byte: usize) -> Option<DebugVariablePath> {
    let node = node_at(tree, byte)?;
    let paused = node_at(tree, paused_byte)?;
    let mut fields = Vec::new();
    let mut root = whole_name(node)?;
    while root.kind() == "navigation_expression" {
        fields.push(text(root.named_child(1)?, source));
        root = root.named_child(0)?;
    }
    let mut path = match root.kind() {
        "this_expression" if root.named_child_count() > 0 => labeled_this(root, paused, source)?,
        // The second is how `"$this"` is read.
        "this_expression" | "identifier" if text(root, source) == "this" => listed(this_of(root, paused, source)?),
        "identifier" => match fields.last().and_then(|field| own_static(root, field, paused, source)) {
            Some(path) => {
                fields.pop();
                path
            }
            None => path_of(root, paused, source)?,
        },
        _ => return None,
    };
    path.steps.extend(fields.into_iter().rev().map(DebugVariableStep::named));
    Some(path)
}

fn listed(first: DebugVariableStep) -> DebugVariablePath {
    DebugVariablePath { start: DebugVariableStart::Listed, steps: vec![first] }
}

/// The expression that ends in `node`'s name (`order.id` for its `id`); `None`
/// when `node` does not name a variable.
fn whole_name(node: Node) -> Option<Node> {
    let is_this = matches!(node.kind(), "this_expression" | "this" | "this@");
    if !is_this && node.kind() != "identifier" {
        return None;
    }
    let node = if matches!(node.kind(), "this" | "this@") { node.parent()? } else { node };
    if is_this {
        return Some(node);
    }
    let parent = node.parent()?;
    if parent.kind() == "this_expression" {
        return Some(parent);
    }
    let is_child = |index: u32| parent.named_child(index) == Some(node);
    let is_called = |callee: Node| callee.parent().is_some_and(|call| call.kind() == "call_expression" && call.named_child(0) == Some(callee));
    match parent.kind() {
        "navigation_expression" if is_child(1) => (!is_called(parent)).then_some(parent),
        "call_expression" if is_child(0) => None,
        "infix_expression" if is_child(1) => None,
        // The name of a parameter it is given for.
        "value_argument" if is_child(0) && parent.named_child_count() > 1 => None,
        "function_declaration" | "class_declaration" | "object_declaration" | "companion_object" | "enum_entry" | "type_alias"
        | "type_parameter" | "user_type" | "qualified_identifier" | "import" | "package_header" | "callable_reference"
        | "annotation" | "this_expression" | "super_expression" | "label" => None,
        _ => Some(node),
    }
}

/// How the frame paused at `paused` reaches the variable `name` stands for.
fn path_of(name: Node, paused: Node, source: &str) -> Option<DebugVariablePath> {
    let written = text(name, source);
    let here = declaration(name, written, source);
    let there = declaration(paused, written, source);
    match here {
        Some(Declaration::Local(scope)) => {
            // A lambda or a loop may start further along the line.
            let starts_there = scope.start_position().row == paused.start_position().row && scope.start_byte() > paused.start_byte();
            if !(there == here || starts_there) {
                return None;
            }
            // An object made in the function has a copy of it.
            if type_around(paused).is_some_and(|object| !is_type(scope) && is_inside(object, scope)) {
                return captured(name, scope, paused, source);
            }
            Some(DebugVariablePath::listed([written]))
        }
        // An extension's own receiver may have one of that name too.
        Some(Declaration::Property(declaring)) if there == here && receiver_of(function_around(name)).is_none() => {
            let this = object_of(name, paused, source)?;
            let mut path = path_to_outer(this, paused, |object| object == declaring, written)?;
            path.steps.push(DebugVariableStep::named(written));
            Some(path)
        }
        Some(Declaration::Static(declaring)) if there == here && receiver_of(function_around(name)).is_none() => {
            static_field(declaring, written, name, paused, source)
        }
        // Inherited, or the receiver's, unless it is written like a type or a
        // constant.
        None if there.is_none() && !written.starts_with(char::is_uppercase) && written != "it" => {
            let is_of_two = receiver_of(function_around(name)).is_some() && type_around(name).is_some();
            (!is_of_two).then_some(())?;
            let mut path = listed(object_of(name, paused, source)?);
            path.steps.push(DebugVariableStep::named(written));
            Some(path)
        }
        _ => None,
    }
}

/// The path to `written`, a property that is a `static` field of the class of
/// `declaring`, if that is the one the paused code is in.
fn static_field(declaring: Node, written: &str, name: Node, paused: Node, source: &str) -> Option<DebugVariablePath> {
    let is_its_own = match type_around(paused) {
        Some(object) => object == declaring,
        None => declaring.kind() == "source_file",
    };
    // What a lambda is a function of may have one of that name.
    let unless_beside = lambdas_this(name, paused, source)?;
    let step = DebugVariableStep { unless_beside, ..DebugVariableStep::named(written) };
    is_its_own.then_some(DebugVariablePath { start: DebugVariableStart::Static, steps: vec![step] })
}

/// `Config.port`, in the code of `Config` itself.
fn own_static(root: Node, field: &str, paused: Node, source: &str) -> Option<DebugVariablePath> {
    let written = text(root, source);
    let object = type_around(paused).filter(|object| named(*object, source) == Some(written))?;
    let Some(Declaration::Static(declaring)) = declaration_in(object, field, source) else { return None };
    let is_its_own = declaring == object && declaration(root, written, source).is_none();
    let steps = vec![DebugVariableStep::named(field)];
    is_its_own.then_some(DebugVariablePath { start: DebugVariableStart::Static, steps })
}

fn named<'a>(declaration: Node, source: &'a str) -> Option<&'a str> {
    declaration.child_by_field_name("name").map(|name| text(name, source))
}

fn is_inside(node: Node, outer: Node) -> bool {
    node != outer && outer.start_byte() <= node.start_byte() && node.end_byte() <= outer.end_byte()
}

/// The path to the copy of a variable of the function around the object that
/// the program is paused in.
fn captured(name: Node, scope: Node, paused: Node, source: &str) -> Option<DebugVariablePath> {
    let this = object_of(name, paused, source).filter(|this| this.names[0] == "this")?;
    let written = text(name, source);
    declaring_node(scope, written, source)?;
    // It is the object's, whatever a lambda in it is a function of.
    let mut path = listed(DebugVariableStep { unless_beside: Vec::new(), ..this });
    path.steps.push(held_by_this(vec![format!("${written}")], written, written));
    Some(path)
}

/// `this@Shop`: the object of that class around the paused code; or `this@toDto`,
/// what the paused function extends.
fn labeled_this(this: Node, paused: Node, source: &str) -> Option<DebugVariablePath> {
    let written = text(this, source);
    let label = written.strip_prefix("this@")?;
    if function_around(this).is_some_and(|function| function.child_by_field_name("name").is_some_and(|name| text(name, source) == label)) {
        return Some(listed(DebugVariableStep { unless_beside: Vec::new(), ..object_of(this, paused, source)? }));
    }
    let object = object_of(this, paused, source).filter(|this| this.names[0] == "this")?;
    let object = DebugVariableStep { unless_beside: Vec::new(), ..object };
    path_to_outer(object, paused, |object| named(object, source) == Some(label), written)
}

/// The path to the nearest of the objects around `paused` that `is_it`, called
/// `written`; `this` for the one the code itself is in.
fn path_to_outer(this: DebugVariableStep, paused: Node, is_it: impl Fn(Node) -> bool, written: &str) -> Option<DebugVariablePath> {
    let mut path = listed(this);
    let mut object = type_around(paused)?;
    while !is_it(object) {
        object = object_around(object)?;
        path.steps.push(held_by_this(vec!["this$0".to_string()], written, written));
    }
    Some(path)
}

/// The type of the object that each object of `inner` belongs to, if any and if
/// it is what `this` is around `inner`.
fn object_around(inner: Node) -> Option<Node> {
    let around = inner.parent()?;
    let is_inner = match inner.kind() {
        "object_literal" => true,
        "class_declaration" => is_local(inner) || has_modifier(inner, "inner"),
        _ => false,
    };
    (is_inner && !is_in_a_lambda(around) && receiver_of(function_around(around)).is_none()).then(|| type_around(around))?
}

/// Whether `declaration` is declared in a function's code.
fn is_local(declaration: Node) -> bool {
    declaration.parent().is_some_and(|parent| !matches!(parent.kind(), "class_body" | "enum_class_body" | "source_file"))
}

fn has_modifier(declaration: Node, modifier: &str) -> bool {
    declaration.children(&mut declaration.walk()).filter(|child| child.kind() == "modifiers").any(|modifiers| {
        modifiers.children(&mut modifiers.walk()).any(|child| child.child(0).is_some_and(|word| word.kind() == modifier))
    })
}

/// What the debugger calls the `this` that `node` is written with, if it is that
/// of the paused frame.
fn this_of(node: Node, paused: Node, source: &str) -> Option<DebugVariableStep> {
    let mut own = lambdas_this(node, paused, source)?;
    let object = object_of(node, paused, source);
    let is_in_one = lambdas_around(node).count() == 1;
    // Which of several lambdas has one the names do not tell.
    if !is_in_one {
        return object;
    }
    // That of the lambda, if it has one.
    own.extend(object.into_iter().flat_map(|object| object.names));
    Some(DebugVariableStep { names: own, ..DebugVariableStep::named("this") })
}

/// What the debugger calls the object that the function around `node` is of, or
/// extends, if it is that of the paused frame. Nothing where a lambda around
/// `node` may have a `this` of its own that is meant.
fn object_of(node: Node, paused: Node, source: &str) -> Option<DebugVariableStep> {
    let unless_beside = lambdas_this(node, paused, source)?;
    let function = function_around(node);
    if receiver_of(function).is_some() {
        let name = format!("this@{}", named(function?, source)?);
        return (function == function_around(paused)).then(|| DebugVariableStep { unless_beside, ..DebugVariableStep::named(&name) });
    }
    (type_around(node)? == type_around(paused)? && receiver_of(function_around(paused)).is_none()).then_some(())?;
    // The second is what a function made of a lambda has.
    let names = ["this", "this$0"].into_iter().take(if is_in_a_lambda(paused) { 2 } else { 1 });
    Some(DebugVariableStep { names: names.map(str::to_string).collect(), unless_beside, ..DebugVariableStep::named("this") })
}

/// What the debugger may call the `this` of the lambdas around `node`; `None`
/// when the program is not paused in the same.
fn lambdas_this(node: Node, paused: Node, source: &str) -> Option<Vec<String>> {
    let mut names = Vec::new();
    if let Some(lambda) = lambdas_around(node).next() {
        (Some(lambda) == lambdas_around(paused).next()).then_some(())?;
        names.push(LAMBDAS_THIS.to_string());
    }
    for lambda in lambdas_around(node) {
        names.push(format!("this@{}", function_given(lambda, source)?));
    }
    Some(names)
}

/// The name of the function that `lambda` is given to.
fn function_given<'a>(lambda: Node, source: &'a str) -> Option<&'a str> {
    let call = std::iter::successors(lambda.parent(), |node| node.parent())
        .take(4)
        .find(|node| !matches!(node.kind(), "annotated_lambda" | "value_argument" | "value_arguments"))
        .filter(|node| node.kind() == "call_expression")?;
    let mut callee = call.named_child(0)?;
    // `fold(0) { .. }` is a call of what `fold(0)` gives.
    if callee.kind() == "call_expression" {
        callee = callee.named_child(0)?;
    }
    if callee.kind() == "navigation_expression" {
        callee = callee.named_child(1)?;
    }
    (callee.kind() == "identifier").then(|| text(callee, source))
}

fn lambdas_around(node: Node) -> impl Iterator<Item = Node> {
    std::iter::successors(Some(node), |node| node.parent())
        .take_while(|node| !is_type(*node))
        .filter(|node| matches!(node.kind(), "lambda_literal" | "anonymous_function"))
}

fn is_type(node: Node) -> bool {
    matches!(node.kind(), "class_declaration" | "object_declaration" | "companion_object" | "object_literal" | "enum_entry")
}

/// The nearest node around `node` that `is_wanted`, not beyond the type it is in.
fn around(node: Node, is_wanted: impl Fn(Node) -> bool) -> Option<Node> {
    let mut node = node;
    while !is_wanted(node) {
        if is_type(node) {
            return None;
        }
        node = node.parent()?;
    }
    Some(node)
}

fn type_around(node: Node) -> Option<Node> {
    around(node, is_type)
}

fn function_around(node: Node) -> Option<Node> {
    around(node, |node| node.kind() == "function_declaration")
}

fn is_in_a_lambda(node: Node) -> bool {
    lambdas_around(node).next().is_some()
}

/// The type that `function` extends.
fn receiver_of(function: Option<Node>) -> Option<Node> {
    let function = function?;
    let name = function.child_by_field_name("name")?;
    let mut cursor = function.walk();
    let dot = function.children(&mut cursor).find(|child| child.kind() == ".")?;
    (dot.start_byte() < name.start_byte()).then(|| dot.prev_sibling())?
}

/// Where a variable is declared: the part of the source that knows its name.
#[derive(PartialEq)]
enum Declaration<'tree> {
    Local(Node<'tree>),
    Property(Node<'tree>),
    /// A `static` field of the class made of this.
    Static(Node<'tree>),
}

/// The declaration `name` stands for at `node`, the innermost there is.
fn declaration<'tree>(node: Node<'tree>, name: &str, source: &str) -> Option<Declaration<'tree>> {
    let mut scope = Some(node);
    while let Some(node) = scope {
        if let Some(declaration) = declaration_in(node, name, source) {
            return Some(declaration);
        }
        // Without parameters of its own.
        if name == "it" && node.kind() == "lambda_literal" && !node.children(&mut node.walk()).any(|child| child.kind() == "lambda_parameters") {
            return Some(Declaration::Local(node));
        }
        scope = node.parent();
    }
    None
}

/// The declaration of `name` in `scope` itself, if that is one.
fn declaration_in<'tree>(scope: Node<'tree>, name: &str, source: &str) -> Option<Declaration<'tree>> {
    let is_file = scope.kind() == "source_file";
    if !is_file && !is_type(scope) && !is_local_scope(scope) {
        return None;
    }
    let Some(declaring) = declaring_node(scope, name, source) else {
        let companion = companion_of(scope)?;
        return declaring_node(companion, name, source).map(|_| Declaration::Static(scope));
    };
    // A constructor's parameter without `val` is only that.
    let is_only_a_parameter = declaring.kind() == "class_parameter"
        && !declaring.children(&mut declaring.walk()).any(|child| matches!(child.kind(), "val" | "var"));
    Some(match () {
        // Its body's parent, the class.
        () if scope.kind() == "companion_object" => Declaration::Static(scope.parent()?.parent()?),
        () if is_file || scope.kind() == "object_declaration" => Declaration::Static(scope),
        () if is_type(scope) && !is_only_a_parameter => Declaration::Property(scope),
        () => Declaration::Local(scope),
    })
}

fn companion_of(class: Node) -> Option<Node> {
    let body = class.children(&mut class.walk()).find(|child| matches!(child.kind(), "class_body" | "enum_class_body"))?;
    body.children(&mut body.walk()).find(|child| child.kind() == "companion_object")
}

fn is_local_scope(node: Node) -> bool {
    matches!(
        node.kind(),
        "function_declaration"
            | "secondary_constructor"
            | "anonymous_function"
            | "lambda_literal"
            | "block"
            | "for_statement"
            | "catch_block"
            | "when_expression"
    )
}

/// The node that declares `name` in `scope` itself, not in a scope inside it.
fn declaring_node<'tree>(scope: Node<'tree>, name: &str, source: &str) -> Option<Node<'tree>> {
    let mut found = None;
    walk_tree(scope, |node, depth| {
        if depth > 0 && (is_type(node) || is_local_scope(node)) {
            return Walk::Skip;
        }
        if matches!(node.kind(), "variable_declaration" | "parameter" | "class_parameter" | "catch_block")
            && node.children(&mut node.walk()).find(|child| child.kind() == "identifier").is_some_and(|named| text(named, source) == name)
        {
            found = Some(node);
            return Walk::Stop;
        }
        Walk::Descend
    });
    found
}

#[cfg(test)]
#[path = "debug_variables_kotlin_test.rs"]
mod debug_variables_kotlin_test;
