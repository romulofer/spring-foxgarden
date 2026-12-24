//! The same as `debug_variables.rs` for Kotlin, whose variables the debugger
//! knows by the names `debug_stand_in::variable_name` gives. What `this` is in a
//! lambda depends on the function that is given it, so nothing in one is taken
//! for a property of `this`.

use fg_extension::{Walk, walk_tree};
use tree_sitter::{Node, Tree};

use crate::debug_variables::{node_at, text};

pub fn variable_path(tree: &Tree, source: &str, byte: usize, paused_byte: usize) -> Option<Vec<String>> {
    let node = node_at(tree, byte)?;
    let paused = node_at(tree, paused_byte)?;
    let mut fields = Vec::new();
    let mut root = whole_name(node)?;
    while root.kind() == "navigation_expression" {
        fields.push(text(root.named_child(1)?, source));
        root = root.named_child(0)?;
    }
    let mut path = match root.kind() {
        "this_expression" => vec![this_of(root, paused, source)?],
        "identifier" => path_of(root, paused, source)?,
        _ => return None,
    };
    path.extend(fields.into_iter().rev().map(str::to_string));
    Some(path)
}

/// The expression that ends in `node`'s name (`order.id` for its `id`); `None`
/// when `node` does not name a variable.
fn whole_name(node: Node) -> Option<Node> {
    let is_this = node.kind() == "this_expression" || node.kind() == "this";
    if !is_this && node.kind() != "identifier" {
        return None;
    }
    let node = if node.kind() == "this" { node.parent()? } else { node };
    // `this@Shop` may be another object than the paused frame's.
    if is_this {
        return (node.named_child_count() == 0).then_some(node);
    }
    let parent = node.parent()?;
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
fn path_of(name: Node, paused: Node, source: &str) -> Option<Vec<String>> {
    let written = text(name, source);
    let here = declaration(name, written, source);
    let there = declaration(paused, written, source);
    match here {
        Some(Declaration::Local(scope)) => {
            // A lambda or a loop may start further along the line.
            let starts_there = scope.start_position().row == paused.start_position().row && scope.start_byte() > paused.start_byte();
            (there == here || starts_there).then(|| vec![written.to_string()])
        }
        // An extension's own receiver may have one of that name too.
        Some(Declaration::Property(_)) if there == here && receiver_of(function_around(name)).is_none() => {
            Some(vec![this_of(name, paused, source)?, written.to_string()])
        }
        // Inherited, or the receiver's, unless it is written like a type or a
        // constant.
        None if there.is_none() && !written.starts_with(char::is_uppercase) => {
            let is_of_two = receiver_of(function_around(name)).is_some() && type_around(name).is_some();
            (!is_of_two).then_some(())?;
            Some(vec![this_of(name, paused, source)?, written.to_string()])
        }
        _ => None,
    }
}

/// What the debugger calls the `this` that `node` is written with, if it is that
/// of the paused frame.
fn this_of(node: Node, paused: Node, source: &str) -> Option<String> {
    if is_in_a_lambda(node) {
        return None;
    }
    let function = function_around(node);
    if receiver_of(function).is_some() {
        let name = function?.child_by_field_name("name")?;
        return (function == function_around(paused)).then(|| format!("this@{}", text(name, source)));
    }
    (type_around(node)? == type_around(paused)? && receiver_of(function_around(paused)).is_none()).then(|| "this".to_string())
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
    around(node, |node| matches!(node.kind(), "lambda_literal" | "anonymous_function")).is_some()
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
}

/// The declaration `name` stands for at `node`, the innermost there is.
fn declaration<'tree>(node: Node<'tree>, name: &str, source: &str) -> Option<Declaration<'tree>> {
    let mut scope = Some(node);
    while let Some(node) = scope {
        if (is_type(node) || is_local_scope(node))
            && let Some(declaring) = declaring_node(node, name, source)
        {
            // A constructor's parameter without `val` is only that.
            let is_only_a_parameter = declaring.kind() == "class_parameter"
                && !declaring.children(&mut declaring.walk()).any(|child| matches!(child.kind(), "val" | "var"));
            let is_property = is_type(node) && !is_only_a_parameter;
            return Some(if is_property { Declaration::Property(node) } else { Declaration::Local(node) });
        }
        // Without parameters of its own.
        if name == "it" && node.kind() == "lambda_literal" && !node.children(&mut node.walk()).any(|child| child.kind() == "lambda_parameters") {
            return Some(Declaration::Local(node));
        }
        scope = node.parent();
    }
    None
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
