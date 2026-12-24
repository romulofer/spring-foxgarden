//! The types around a place, and whether a value of each is there: in a static
//! method, and in a type that is no `inner` one, only what the type around has
//! without a value can be named alone.

use tree_sitter::Node;

use crate::fields::has_modifier;
use crate::kotlin_members::modifiers_of;
use crate::type_names::TypeKinds;
use crate::KOTLIN;

/// A type around a place.
pub(crate) struct TypeAround<'a> {
    pub type_node: Node<'a>,
    /// Whether `this` has a value of it there.
    pub has_value: bool,
    /// Where it was looked for from: the place itself, else the declaration of
    /// the type before it.
    pub seen_from: Node<'a>,
}

/// The `types` around `node`, the nearest first.
pub(crate) fn types_around<'a>(language_id: &str, types: &TypeKinds, node: Node<'a>, source: &str) -> Vec<TypeAround<'a>> {
    let mut around = Vec::new();
    let mut has_value = true;
    let mut seen_from = Some(node);
    while let Some((node, type_node)) = seen_from.and_then(|node| Some((node, types.around(node)?))) {
        has_value = has_value && !is_in_a_static_member(node, type_node);
        around.push(TypeAround { type_node, has_value, seen_from: node });
        has_value = has_value && holds_what_is_around(language_id, type_node, source);
        seen_from = type_node.parent();
    }
    around
}

/// Whether `node` is in a method, a field or a block of the Java type
/// `type_node` that no value of the type has.
fn is_in_a_static_member(node: Node, type_node: Node) -> bool {
    let within = std::iter::successors(Some(node), |node| node.parent()).take_while(|node| *node != type_node);
    let member = within.into_iter().find(|node| {
        matches!(
            node.kind(),
            "method_declaration" | "field_declaration" | "static_initializer" | "constructor_declaration" | "constant_declaration"
        )
    });
    member.is_some_and(|member| matches!(member.kind(), "static_initializer" | "constant_declaration") || has_modifier(member, "static"))
}

/// Whether a value of the type `type_node` has one of the type around it.
fn holds_what_is_around(language_id: &str, type_node: Node, source: &str) -> bool {
    let is_member_of = |body: &[&str]| type_node.parent().is_some_and(|parent| body.contains(&parent.kind()));
    match type_node.kind() {
        "interface_declaration" | "enum_declaration" | "record_declaration" | "annotation_type_declaration" => false,
        "object_declaration" | "companion_object" => false,
        // One declared in a function has what is around the function.
        "class_declaration" if language_id == KOTLIN => {
            !is_member_of(&["class_body", "enum_class_body"]) || modifiers_of(type_node, source).contains(&"inner")
        }
        "class_declaration" => !is_member_of(&["interface_body", "annotation_type_body"]) && !has_modifier(type_node, "static"),
        // An object made in place, and a constant with a body.
        _ => true,
    }
}

#[cfg(test)]
#[path = "types_around_test.rs"]
mod types_around_test;
