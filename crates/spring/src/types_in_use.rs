//! The types a Java or Kotlin file names, for the ones it lacks an import for
//! to be marked. Better one too few than one too many: a name that anything in
//! the file declares is left out, whatever its scope.

use std::collections::HashSet;

use fg_extension::{TypeInUse, Walk, walk_tree};
use tree_sitter::{Node, Tree};

use crate::type_names::starts_with_a_capital;
use crate::{JAVA, KOTLIN};

const TYPE_BODIES: &[&str] = &["class_body", "interface_body", "enum_body", "enum_class_body", "annotation_type_body"];

/// What the likes of `Order` in `Order.create()` are part of, in Java.
const JAVA_QUALIFYING: &[&str] = &["method_invocation", "field_access", "method_reference"];

/// What declares the name that is one of its children, in Kotlin.
const KOTLIN_DECLARING: &[&str] = &[
    "class_declaration", "object_declaration", "companion_object", "type_alias", "type_parameter", "variable_declaration",
    "function_declaration", "parameter", "class_parameter", "enum_entry",
];

pub fn types_in_use(language_id: &str, tree: &Tree, source: &str) -> Vec<TypeInUse> {
    if !matches!(language_id, JAVA | KOTLIN) {
        return Vec::new();
    }
    let mut declared: HashSet<&str> = HashSet::new();
    let mut used: Vec<TypeInUse> = Vec::new();
    // Where the bodies of the types gone through end.
    let mut bodies: Vec<usize> = Vec::new();
    walk_tree(tree.root_node(), |node, _| {
        while bodies.last().is_some_and(|end| *end <= node.start_byte()) {
            bodies.pop();
        }
        // What is unfinished may be anything. An `object : Base()` has what its
        // `Base` does, which is not looked for.
        let is_unnamed = node.kind() == "object_literal"
            || (node.kind() == "class_body" && node.parent().is_some_and(|parent| parent.kind() == "object_creation_expression"));
        if node.is_error() || is_unnamed || is_header(node.kind()) {
            return Walk::Skip;
        }
        if TYPE_BODIES.contains(&node.kind()) {
            bodies.push(node.end_byte());
        }
        if node.child_count() > 0 {
            return Walk::Descend;
        }
        let Some(parent) = node.parent() else { return Walk::Descend };
        let name = &source[node.byte_range()];
        // One letter is what Android generates, its `R`, or a mistake.
        let is_name = matches!(node.kind(), "identifier" | "type_identifier") && starts_with_a_capital(name) && name.len() > 1;
        if !is_name {
            return Walk::Descend;
        }
        let (declares, uses) = match language_id {
            JAVA => (declares_in_java(node, parent), names_a_java_type(node, parent)),
            _ => (KOTLIN_DECLARING.contains(&parent.kind()), names_a_kotlin_type(node, parent)),
        };
        let is_called = language_id == KOTLIN && parent.kind() == "call_expression";
        if declares {
            declared.insert(name);
        } else if uses && !(is_called && may_be_of_this(name, node)) {
            used.push(TypeInUse {
                range: node.byte_range(),
                is_in_a_body: !bodies.is_empty(),
                is_called,
            });
        }
        Walk::Descend
    });
    used.retain(|used| !declared.contains(&source[used.range.clone()]));
    used
}

/// Whether the called `name` may be a function of what `this` is in a lambda
/// around it: the `IF` of `Shader { IF(a) { } }`.
fn may_be_of_this(name: &str, node: Node) -> bool {
    let mut around = std::iter::successors(node.parent(), |node| node.parent());
    !name.contains(char::is_lowercase) && around.any(|node| node.kind() == "lambda_literal")
}

fn is_header(kind: &str) -> bool {
    matches!(kind, "import_declaration" | "import" | "package_declaration" | "package_header")
}

fn declares_in_java(node: Node, parent: Node) -> bool {
    let is_name = parent.child_by_field_name("name") == Some(node);
    let is_use = matches!(parent.kind(), "method_invocation" | "marker_annotation" | "annotation" | "scoped_identifier");
    // `T` of `<T>`, and the `o` of `o -> ..`.
    (is_name && !is_use) || matches!(parent.kind(), "type_parameter" | "lambda_expression" | "inferred_parameters")
}

fn names_a_java_type(node: Node, parent: Node) -> bool {
    let is_first = parent.child(0) == Some(node);
    match parent.kind() {
        "marker_annotation" | "annotation" => true,
        // `Map` of `Map.Entry`.
        "scoped_type_identifier" | "scoped_identifier" => is_first,
        kind if JAVA_QUALIFYING.contains(&kind) => is_first && parent.child_count() > 1 && parent.child_by_field_name("name") != Some(node),
        _ => node.kind() == "type_identifier",
    }
}

fn names_a_kotlin_type(node: Node, parent: Node) -> bool {
    let is_first = parent.child(0) == Some(node);
    match parent.kind() {
        "user_type" | "navigation_expression" | "call_expression" | "callable_reference" => is_first,
        _ => false,
    }
}

#[cfg(test)]
#[path = "types_in_use_test.rs"]
mod types_in_use_test;
