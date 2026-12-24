//! Which of a paused program's variables a place in the source names
//! (`Extension::debug_variable_path`). Only names are looked at: nothing here
//! may need the program to run any of its code to give the value.
//!
//! The debugger knows the variables of one frame, by name. So a name counts
//! only when it means the same variable where the pointer is as it does where
//! that frame is paused: another method's `order`, or the `i` of another loop,
//! must not be given this frame's value.

use fg_extension::{Walk, walk_tree};
use tree_sitter::{Node, Tree};

pub fn debug_variable_path(language_id: &str, tree: &Tree, source: &str, byte: usize, paused_byte: usize) -> Option<Vec<String>> {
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
        fields.push(text(root.child_by_field_name("field")?, source));
        root = root.child_by_field_name("object")?;
    }
    let mut path = match root.kind() {
        "this" => {
            (enclosing_type(root)? == enclosing_type(paused)?).then_some(())?;
            vec!["this".to_string()]
        }
        "identifier" => variable_path(root, paused, source)?,
        _ => return None,
    };
    path.extend(fields.into_iter().rev().map(str::to_string));
    Some(path)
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
        // `Outer.this` is another object than the paused frame's.
        "field_access" if is("field") => (node.kind() == "identifier").then_some(parent),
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
fn variable_path(name: Node, paused: Node, source: &str) -> Option<Vec<String>> {
    let written = text(name, source);
    let here = declaration(name, written, source);
    let there = declaration(paused, written, source);
    let through_this = || {
        let same_object = enclosing_type(name)? == enclosing_type(paused)?;
        same_object.then(|| vec!["this".to_string(), written.to_string()])
    };
    match here {
        Some(Declaration::Local(scope)) => {
            // A lambda, a loop or a `catch` may start further along the line.
            let starts_there = scope.start_position().row == paused.start_position().row && scope.start_byte() > paused.start_byte();
            (there == here || starts_there).then(|| vec![written.to_string()])
        }
        Some(Declaration::Field(_)) if there == here => through_this(),
        // Inherited, unless it is written like a type or a constant.
        None if there.is_none() && !written.starts_with(char::is_uppercase) => through_this(),
        _ => None,
    }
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
                () if is_static(declared, source) => Declaration::Static(node),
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
fn is_static(declared: Node, source: &str) -> bool {
    let Some(declaration) = declared.parent() else { return false };
    let mut cursor = declaration.walk();
    declared.kind() == "enum_constant"
        || declaration.kind() == "constant_declaration"
        || declaration
            .children(&mut cursor)
            .any(|child| child.kind() == "modifiers" && text(child, source).split_whitespace().any(|word| word == "static"))
}

#[cfg(test)]
#[path = "debug_variables_test.rs"]
mod debug_variables_test;
