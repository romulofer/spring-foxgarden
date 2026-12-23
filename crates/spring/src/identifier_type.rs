//! Receiver-type resolution for dot-completion: given a bare
//! identifier `x` and where the cursor sits, what's `x`'s declared type?
//! `this.`/`super.` aren't handled here — those route directly through
//! `enclosing_class`/`superclass_name` at the call site ("no new resolution logic, just
//! routing"). This
//! module only resolves case 2, a bare identifier: nearest declaration
//! wins, in order parameter, then local variable, then field.
//!
//! Purely syntactic, same as `methods.rs`/`fields.rs`: a JDK/stdlib-typed
//! local resolves here exactly like a project-local type would (e.g.
//! `String s` resolves to `Some("String")`) — there's no classpath
//! knowledge at this layer to tell the difference. Filtering those out is
//! the member lookup's job, where the resolved name fails to find a matching
//! project source file and the caller falls back to word-completion.

use fg_extension::{Walk, walk_tree};
use tree_sitter::{Node, Tree};

use crate::fields::fields_in_class_body;
use crate::methods::simple_name;

fn enclosing_function(node: Node) -> Option<Node> {
    let mut node = node;
    loop {
        if matches!(node.kind(), "method_declaration" | "constructor_declaration") {
            return Some(node);
        }
        node = node.parent()?;
    }
}

fn enclosing_class_body(node: Node) -> Option<Node> {
    let mut node = node;
    loop {
        if node.kind() == "class_declaration" {
            return node.child_by_field_name("body");
        }
        node = node.parent()?;
    }
}

fn parameter_type(function: Node, source: &str, name: &str) -> Option<String> {
    let params = function.child_by_field_name("parameters")?;
    let mut cursor = params.walk();
    for param in params.children(&mut cursor) {
        if param.kind() != "formal_parameter" {
            continue;
        }
        let param_name = param.child_by_field_name("name")?;
        if &source[param_name.byte_range()] == name {
            let type_node = param.child_by_field_name("type")?;
            return Some(source[type_node.byte_range()].to_string());
        }
    }
    None
}

/// The nearest declaration of local `name` at or before `cursor_byte` in
/// the subtree: a variable declared after the cursor is not in scope yet,
/// and of two same-named locals the later preceding one wins. Subtrees that
/// begin after the cursor are not walked. Block scoping is not modelled.
fn local_variable_type(node: Node, source: &str, name: &str, cursor_byte: usize) -> Option<String> {
    nearest_local_variable(node, source, name, cursor_byte).map(|(_, raw_type)| raw_type)
}

fn nearest_local_variable(root: Node, source: &str, name: &str, cursor_byte: usize) -> Option<(usize, String)> {
    let mut best: Option<(usize, String)> = None;
    walk_tree(root, |node, _| {
        if node.start_byte() > cursor_byte {
            return Walk::Skip;
        }
        if node.kind() == "local_variable_declaration"
            && let Some(type_node) = node.child_by_field_name("type")
            && best.as_ref().is_none_or(|(start, _)| node.start_byte() >= *start)
        {
            let mut declarator_cursor = node.walk();
            for declarator in node.children_by_field_name("declarator", &mut declarator_cursor) {
                if let Some(decl_name) = declarator.child_by_field_name("name")
                    && &source[decl_name.byte_range()] == name
                {
                    best = Some((node.start_byte(), source[type_node.byte_range()].to_string()));
                }
            }
        }
        Walk::Descend
    });
    best
}

/// Resolves a bare identifier `name`'s declared type at `cursor_byte`:
/// the innermost enclosing method/constructor's parameters, then its local
/// variables, then the enclosing class's own fields — nearest scope wins.
/// `None` if nothing in scope declares `name`.
pub fn type_of_identifier_java(tree: &Tree, source: &str, cursor_byte: usize, name: &str) -> Option<String> {
    let start = tree
        .root_node()
        .named_descendant_for_byte_range(cursor_byte, cursor_byte)?;

    if let Some(function) = enclosing_function(start) {
        if let Some(raw_type) = parameter_type(function, source, name) {
            return Some(simple_name(&raw_type));
        }
        if let Some(raw_type) = local_variable_type(function, source, name, cursor_byte) {
            return Some(simple_name(&raw_type));
        }
    }

    let body = enclosing_class_body(start)?;
    // `include_static: true` — a bare identifier referring to one of the
    // enclosing class's own static fields is legitimate, unlike
    // `fields_in_type`'s external-listing call sites which skip statics.
    let field = fields_in_class_body(body, source, true, true)
        .into_iter()
        .find(|f| f.name == name)?;
    Some(simple_name(&field.java_type))
}

// --- Kotlin ---
//
// None of the node kinds below (`parameter`, `class_parameter`,
// `variable_declaration`, `property_declaration`, `class_parameters`,
// `function_value_parameters`) carry field names in
// `tree-sitter-kotlin-ng`'s own `node-types.json` (verified fresh against
// 1.1.0's grammar, per `TECHNICAL_DEBT.md` #3's discipline) — everything
// here is `child_by_kind`, never `child_by_field_name`.

pub(crate) fn child_by_kind<'a>(node: Node<'a>, kind: &str) -> Option<Node<'a>> {
    let mut cursor = node.walk();
    node.children(&mut cursor).find(|c| c.kind() == kind)
}

/// `parameter`/`class_parameter` both shape as `identifier` then a type
/// node (concretely `user_type` or another `type` subtype — `type` itself
/// never appears as a literal node kind) as their two relevant named
/// children, `class_parameter` additionally allowing an optional
/// `modifiers` before and a default-value `expression` after. Taking the
/// first non-`identifier`/non-`modifiers` named child as the type relies
/// on `type` always preceding a default `expression` in source order,
/// true for both node kinds.
pub(crate) fn identifier_and_type_children<'a>(node: Node<'a>) -> (Option<Node<'a>>, Option<Node<'a>>) {
    let mut identifier = None;
    let mut type_node = None;
    let mut cursor = node.walk();
    for child in node.named_children(&mut cursor) {
        match child.kind() {
            "identifier" if identifier.is_none() => identifier = Some(child),
            "modifiers" => {}
            _ if type_node.is_none() => type_node = Some(child),
            _ => {}
        }
    }
    (identifier, type_node)
}

/// The class or named `object` around `node`.
pub(crate) fn enclosing_class_kotlin(node: Node) -> Option<Node> {
    let mut node = node;
    loop {
        if matches!(node.kind(), "class_declaration" | "object_declaration") {
            return Some(node);
        }
        node = node.parent()?;
    }
}

/// The nodes whose body is a type without a name to find it by.
pub(crate) const UNNAMED_TYPES_KOTLIN: &[&str] = &["companion_object", "object_literal", "enum_entry"];

/// The body of a Kotlin type, an `enum class` included.
pub(crate) fn type_body_kotlin(node: Node) -> Option<Node> {
    child_by_kind(node, "class_body").or_else(|| child_by_kind(node, "enum_class_body"))
}

/// The type `declaration` extends, when it is an extension function or
/// property (`fun Foo.bar()`).
pub(crate) fn receiver_type_node(declaration: Node) -> Option<Node> {
    if !matches!(declaration.kind(), "function_declaration" | "anonymous_function" | "property_declaration") {
        return None;
    }
    let mut cursor = declaration.walk();
    // Past the name or the parameters, a type is the one returned.
    declaration
        .named_children(&mut cursor)
        .take_while(|c| !matches!(c.kind(), "identifier" | "variable_declaration" | "function_value_parameters"))
        .find(|c| matches!(c.kind(), "user_type" | "nullable_type" | "parenthesized_type"))
}

/// The type the extension around `node` extends, which is what `this` is
/// there, unless a type is nearer.
pub(crate) fn extension_receiver_kotlin(node: Node) -> Option<Node> {
    let this_type = this_type_kotlin(node);
    let mut node = node;
    while this_type != Some(node) {
        if let Some(receiver) = receiver_type_node(node) {
            return Some(receiver);
        }
        node = node.parent()?;
    }
    None
}

/// What `this` means at `node`: the class or named `object` around it, or the
/// `companion object`, object expression or enum entry whose body it is in.
/// (The arguments of `object : Base(this)` are still the outer type's.) An
/// extension's receiver comes before it: `extension_receiver_kotlin`.
pub(crate) fn this_type_kotlin(node: Node) -> Option<Node> {
    let mut node = node;
    loop {
        if matches!(node.kind(), "class_declaration" | "object_declaration") {
            return Some(node);
        }
        let parent = node.parent()?;
        if node.kind() == "class_body" && UNNAMED_TYPES_KOTLIN.contains(&parent.kind()) {
            return Some(parent);
        }
        node = parent;
    }
}

fn parameter_type_kotlin(function: Node, source: &str, name: &str) -> Option<String> {
    let params = child_by_kind(function, "function_value_parameters")?;
    let mut cursor = params.walk();
    for param in params.named_children(&mut cursor) {
        if param.kind() != "parameter" {
            continue;
        }
        let (ident, ty) = identifier_and_type_children(param);
        if ident.is_some_and(|n| &source[n.byte_range()] == name) {
            return ty.map(|n| source[n.byte_range()].to_string());
        }
    }
    None
}

fn primary_constructor_class_parameter_type(class_node: Node, source: &str, name: &str) -> Option<String> {
    let primary_constructor = child_by_kind(class_node, "primary_constructor")?;
    let class_parameters = child_by_kind(primary_constructor, "class_parameters")?;
    let mut cursor = class_parameters.walk();
    for param in class_parameters.named_children(&mut cursor) {
        if param.kind() != "class_parameter" {
            continue;
        }
        let (ident, ty) = identifier_and_type_children(param);
        if ident.is_some_and(|n| &source[n.byte_range()] == name) {
            return ty.map(|n| source[n.byte_range()].to_string());
        }
    }
    None
}

/// A `property_declaration`'s type: its `variable_declaration` child's own
/// explicit `type` if there is one, checked *first* and returned without
/// ever looking at the initializer — otherwise what the initializer says by
/// itself (`expression_type_kotlin`).
pub(crate) fn property_declaration_type(property: Node, source: &str) -> Option<String> {
    let var_decl = child_by_kind(property, "variable_declaration")?;
    let (_, explicit_type) = identifier_and_type_children(var_decl);
    if let Some(explicit_type) = explicit_type {
        return Some(source[explicit_type.byte_range()].to_string());
    }

    expression_type_kotlin(expression_after_equals(property)?, source)
}

/// The expression after `node`'s own `=`: a property's initializer, or the
/// body of a function written `fun f() = ...`.
pub(crate) fn expression_after_equals(node: Node) -> Option<Node> {
    let mut cursor = node.walk();
    node.children(&mut cursor)
        .skip_while(|child| child.kind() != "=")
        .skip(1)
        .find(|child| !child.is_extra())
}

/// The type `expression` has by its form alone: a literal's, or the class of
/// what looks like a constructor call (a bare, uppercase-leading callee). This
/// is not real type inference — anything else (another function call, an
/// existing variable) is `None` rather than a wrong guess.
pub(crate) fn expression_type_kotlin(expression: Node, source: &str) -> Option<String> {
    let text = &source[expression.byte_range()];
    let type_name = match expression.kind() {
        "string_literal" | "multiline_string_literal" => "String",
        "character_literal" => "Char",
        // The grammar has no node of their own for these.
        _ if matches!(text, "true" | "false") => "Boolean",
        "float_literal" if text.ends_with(['f', 'F']) => "Float",
        "float_literal" => "Double",
        "number_literal" => return number_type_kotlin(text).map(str::to_string),
        // `-1`: the sign changes nothing.
        "unary_expression" if text.starts_with('-') => {
            let number = expression.named_child(0)?;
            return matches!(number.kind(), "number_literal" | "float_literal")
                .then(|| expression_type_kotlin(number, source))?;
        }
        "call_expression" => {
            let callee = expression.named_child(0).filter(|callee| callee.kind() == "identifier")?;
            let name = &source[callee.byte_range()];
            name.starts_with(char::is_uppercase).then_some(name)?
        }
        _ => return None,
    };
    Some(type_name.to_string())
}

/// `Int`, or `Long` with an `L` or when the value does not fit. An unsigned
/// number is `None`.
fn number_type_kotlin(literal: &str) -> Option<&'static str> {
    let digits = literal.replace('_', "").to_lowercase();
    if digits.ends_with('l') {
        return (!digits.ends_with("ul")).then_some("Long");
    }
    let value = match (digits.strip_prefix("0x"), digits.strip_prefix("0b")) {
        (Some(hex), _) => u64::from_str_radix(hex, 16),
        (_, Some(binary)) => u64::from_str_radix(binary, 2),
        _ => digits.parse(),
    }
    .ok()?;
    Some(if value <= i32::MAX as u64 { "Int" } else { "Long" })
}

/// Kotlin's counterpart of `local_variable_type`: the nearest
/// `property_declaration` of `name` at or before `cursor_byte`.
fn local_property_type(node: Node, source: &str, name: &str, cursor_byte: usize) -> Option<String> {
    nearest_local_property(node, source, name, cursor_byte)?.1
}

/// The type is `None` when the nearest declaration's type cannot be told,
/// so an earlier, typed declaration of the same name is not used instead.
fn nearest_local_property(root: Node, source: &str, name: &str, cursor_byte: usize) -> Option<(usize, Option<String>)> {
    let mut best: Option<(usize, Option<String>)> = None;
    walk_tree(root, |node, _| {
        if node.start_byte() > cursor_byte {
            return Walk::Skip;
        }
        if node.kind() == "property_declaration"
            && best.as_ref().is_none_or(|(start, _)| node.start_byte() >= *start)
            && let Some(var_decl) = child_by_kind(node, "variable_declaration")
        {
            let (ident, _) = identifier_and_type_children(var_decl);
            if ident.is_some_and(|n| &source[n.byte_range()] == name) {
                best = Some((node.start_byte(), property_declaration_type(node, source)));
            }
        }
        Walk::Descend
    });
    best
}

fn class_body_property_type(class_body: Node, source: &str, name: &str) -> Option<String> {
    let mut cursor = class_body.walk();
    for member in class_body.named_children(&mut cursor) {
        if member.kind() != "property_declaration" {
            continue;
        }
        let Some(var_decl) = child_by_kind(member, "variable_declaration") else {
            continue;
        };
        let (ident, _) = identifier_and_type_children(var_decl);
        if ident.is_some_and(|n| &source[n.byte_range()] == name) {
            return property_declaration_type(member, source);
        }
    }
    None
}

/// The type a scope around the cursor (a function or a type) declares `name`
/// with, as written. A type's constructor `val`/`var`s come before its body's
/// properties. `None` for any other node.
fn type_in_scope_kotlin(scope: Node, source: &str, cursor_byte: usize, name: &str) -> Option<String> {
    match scope.kind() {
        "function_declaration" => parameter_type_kotlin(scope, source, name)
            .or_else(|| local_property_type(scope, source, name, cursor_byte)),
        "class_declaration" | "object_declaration" | "companion_object" | "object_literal" => {
            primary_constructor_class_parameter_type(scope, source, name)
                .or_else(|| class_body_property_type(type_body_kotlin(scope)?, source, name))
        }
        _ => None,
    }
}

/// Resolves a bare identifier `name`'s declared type at `cursor_byte` for
/// Kotlin, nearest scope first: a function's parameters, then its local
/// properties, then the members of the type around it, so a local `val repo`
/// shadows a constructor's `val repo`. An object expression or a local class
/// also sees what is around it; the search ends at a type that is a member of
/// another or of the file.
pub fn type_of_identifier_kotlin(tree: &Tree, source: &str, cursor_byte: usize, name: &str) -> Option<String> {
    let mut scope = tree
        .root_node()
        .named_descendant_for_byte_range(cursor_byte, cursor_byte)?;
    loop {
        if let Some(raw_type) = type_in_scope_kotlin(scope, source, cursor_byte, name) {
            return Some(simple_name(&raw_type));
        }
        let parent = scope.parent()?;
        let is_type = matches!(scope.kind(), "class_declaration" | "object_declaration" | "companion_object");
        if is_type && matches!(parent.kind(), "class_body" | "enum_class_body" | "source_file") {
            return None;
        }
        scope = parent;
    }
}

#[cfg(test)]
#[path = "identifier_type_test.rs"]
mod identifier_type_test;

#[cfg(test)]
#[path = "identifier_type_kotlin_test.rs"]
mod identifier_type_kotlin_test;
