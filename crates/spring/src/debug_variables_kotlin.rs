//! The same as `debug_variables.rs` for Kotlin, whose variables the debugger
//! knows by the names `debug_stand_in::variable_name` gives. What `this` is in a
//! lambda depends on the function that is given it, so nothing in one is taken
//! for a property of `this`. The compiler holds what is around an object as
//! Java's does, but calls the object around always `this$0`, and a copy of a
//! variable `$order`.

use fg_extension::{DebugVariablePath, DebugVariableStep, Walk, walk_tree};
use tree_sitter::{Node, Tree};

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
        "this_expression" | "identifier" if text(root, source) == "this" => DebugVariablePath::listed([this_of(root, paused, source)?.as_str()]),
        "identifier" => path_of(root, paused, source)?,
        _ => return None,
    };
    path.steps.extend(fields.into_iter().rev().map(DebugVariableStep::named));
    Some(path)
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
            this_of(name, paused, source)?;
            let mut path = path_to_outer(paused, |object| object == declaring, written)?;
            path.steps.push(DebugVariableStep::named(written));
            Some(path)
        }
        // Inherited, or the receiver's, unless it is written like a type or a
        // constant.
        None if there.is_none() && !written.starts_with(char::is_uppercase) => {
            let is_of_two = receiver_of(function_around(name)).is_some() && type_around(name).is_some();
            (!is_of_two).then_some(())?;
            Some(DebugVariablePath::listed([this_of(name, paused, source)?.as_str(), written]))
        }
        _ => None,
    }
}

fn is_inside(node: Node, outer: Node) -> bool {
    node != outer && outer.start_byte() <= node.start_byte() && node.end_byte() <= outer.end_byte()
}

/// The path to the copy of a variable of the function around the object that
/// the program is paused in.
fn captured(name: Node, scope: Node, paused: Node, source: &str) -> Option<DebugVariablePath> {
    this_of(name, paused, source).filter(|this| this == "this")?;
    let written = text(name, source);
    // One that may change is shared through an object of the compiler's.
    let declaration = declaring_node(scope, written, source)?.parent()?;
    if declaration.children(&mut declaration.walk()).any(|child| child.kind() == "var") {
        return None;
    }
    let mut path = DebugVariablePath::listed(["this"]);
    path.steps.push(held_by_this(vec![format!("${written}")], written, written));
    Some(path)
}

/// `this@Shop`: the object of that class around the paused code; or `this@toDto`,
/// what the paused function extends.
fn labeled_this(this: Node, paused: Node, source: &str) -> Option<DebugVariablePath> {
    let written = text(this, source);
    let label = written.strip_prefix("this@")?;
    if function_around(this).is_some_and(|function| function.child_by_field_name("name").is_some_and(|name| text(name, source) == label)) {
        return Some(DebugVariablePath::listed([this_of(this, paused, source)?.as_str()]));
    }
    this_of(this, paused, source).filter(|this| this == "this")?;
    let is_it = |object: Node| object.child_by_field_name("name").is_some_and(|name| text(name, source) == label);
    path_to_outer(paused, is_it, written)
}

/// The path to the nearest of the objects around `paused` that `is_it`, called
/// `written`; `this` for the one the code itself is in.
fn path_to_outer(paused: Node, is_it: impl Fn(Node) -> bool, written: &str) -> Option<DebugVariablePath> {
    let mut path = DebugVariablePath::listed(["this"]);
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
