//! The names a Java file writes alone where there is no `this`: in a `static`
//! method, in what a `static` field starts as, or in a type that has no value of
//! the one around it. A member of a value cannot be meant there. Better one too
//! few than one too many: what an anonymous class or one declared in a method
//! holds is left out, as is a name that a variable of the same member has.

use std::collections::{HashMap, HashSet};

use fg_extension::{StaticUse, Walk, walk_tree};
use tree_sitter::{Node, Tree};

use crate::JAVA;
use crate::fields::has_modifier;

const TYPES: &[&str] = &["class_declaration", "interface_declaration", "enum_declaration", "record_declaration", "annotation_type_declaration"];

/// Those of them that have no value of the type around, whatever they say.
const STATIC_TYPES: &[&str] = &["interface_declaration", "enum_declaration", "record_declaration", "annotation_type_declaration"];

const TYPE_BODIES: &[&str] = &["class_body", "interface_body", "enum_body", "enum_body_declarations", "annotation_type_body"];

pub fn uses_in_static_code(language_id: &str, tree: &Tree, source: &str) -> Vec<StaticUse> {
    if language_id != JAVA {
        return Vec::new();
    }
    let mut uses = Vec::new();
    // By the member of a type they are in.
    let mut variables: HashMap<usize, HashSet<&str>> = HashMap::new();
    walk_tree(tree.root_node(), |node, _| {
        if node.is_error() || matches!(node.kind(), "import_declaration" | "package_declaration") {
            return Walk::Skip;
        }
        let Some(is_called) = (node.kind() == "identifier").then(|| is_called(node)).flatten() else { return Walk::Descend };
        let Some((member, around)) = types_around(node, source) else { return Walk::Descend };
        let is_static = around.iter().any(|(_, has_value)| !has_value);
        let name = &source[node.byte_range()];
        let mut is_variable = || variables.entry(member.id()).or_insert_with(|| variables_of(member, source)).contains(name);
        if is_static && (is_called || !is_variable()) {
            uses.push(StaticUse { range: node.byte_range(), is_called, around });
        }
        Walk::Descend
    });
    uses
}

/// Whether `node`, an identifier, is the name of a method called on nothing.
/// `None` when it is neither that nor a variable that is used.
fn is_called(node: Node) -> Option<bool> {
    let parent = node.parent()?;
    let is_its = |field: &str| parent.child_by_field_name(field) == Some(node);
    match parent.kind() {
        "method_invocation" if is_its("name") => parent.child_by_field_name("object").is_none().then_some(true),
        "field_access" if is_its("field") => None,
        // `case RED` names a constant of the type that is switched on.
        "method_reference" | "scoped_identifier" | "switch_label" | "labeled_statement" | "break_statement" | "continue_statement"
        | "marker_annotation" | "annotation" | "element_value_pair" => None,
        _ => (!declares(node, parent)).then_some(false),
    }
}

/// Whether `node`, an identifier in `parent`, is the name of what that declares.
fn declares(node: Node, parent: Node) -> bool {
    let is_name = || parent.child_by_field_name("name") == Some(node);
    match parent.kind() {
        "method_invocation" => false,
        "inferred_parameters" | "type_pattern" | "record_pattern_component" | "variable_declarator" | "catch_formal_parameter" => {
            parent.child_by_field_name("value") != Some(node)
        }
        "lambda_expression" => parent.child_by_field_name("parameters") == Some(node),
        _ => is_name(),
    }
}

/// The names of the variables that `member` declares anywhere in it.
fn variables_of<'a>(member: Node, source: &'a str) -> HashSet<&'a str> {
    let mut names = HashSet::new();
    let is_field = matches!(member.kind(), "field_declaration" | "constant_declaration");
    walk_tree(member, |node, _| {
        if node.kind() == "identifier"
            && let Some(parent) = node.parent()
            && declares(node, parent)
            && !(is_field && parent.parent() == Some(member))
        {
            names.insert(&source[node.byte_range()]);
        }
        Walk::Descend
    });
    names
}

/// The types `node` is in, the innermost first, each by its path in the file and
/// with whether there is a value of it there, and the member of the innermost
/// that it is part of. `None` outside of any, and in one without a name others
/// can use.
fn types_around<'a>(node: Node<'a>, source: &str) -> Option<(Node<'a>, Vec<(String, bool)>)> {
    let mut found: Vec<(&str, bool)> = Vec::new();
    let mut own_member = None;
    let mut has_value = true;
    let mut child = node;
    while let Some(body) = child.parent() {
        // The constants of an enum come first in its body: what they are created
        // with is not looked at.
        if !TYPE_BODIES.contains(&body.kind()) {
            child = body;
            continue;
        }
        if child.kind() == "enum_body_declarations" {
            child = body;
            continue;
        }
        let is_static = match child.kind() {
            "static_initializer" | "constant_declaration" => true,
            kind => STATIC_TYPES.contains(&kind) || has_modifier(child, "static"),
        };
        // A type declared in an interface has no value of it either.
        let is_static = is_static || (TYPES.contains(&child.kind()) && matches!(body.kind(), "interface_body" | "annotation_type_body"));
        has_value &= !is_static;
        own_member.get_or_insert(child);
        let mut declaration = body.parent()?;
        if body.kind() == "enum_body_declarations" {
            declaration = declaration.parent()?;
        }
        let place = declaration.parent()?;
        let is_named = TYPES.contains(&declaration.kind()) && (place.kind() == "program" || TYPE_BODIES.contains(&place.kind()));
        if !is_named {
            return None;
        }
        found.push((&source[declaration.child_by_field_name("name")?.byte_range()], has_value));
        child = declaration;
    }
    let path = |index: usize| found[index..].iter().rev().map(|(name, _)| *name).collect::<Vec<_>>().join(".");
    let around = found.iter().enumerate().map(|(index, (_, has_value))| (path(index), *has_value)).collect();
    Some((own_member?, around))
}

#[cfg(test)]
#[path = "static_uses_test.rs"]
mod static_uses_test;
