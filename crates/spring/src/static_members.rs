//! What a Java type has without a value of it: the members `Foo.` lists.

use fg_extension::{Walk, walk_tree};
use tree_sitter::{Node, Tree};

use crate::fields::{FieldInfo, fields_of_declaration, has_modifier};
use crate::methods::{MethodSignature, method_signature};

/// The class, interface, enum or record called `type_name`.
pub fn find_type_node<'a>(tree: &'a Tree, source: &str, type_name: &str) -> Option<Node<'a>> {
    let mut found = None;
    walk_tree(tree.root_node(), |node, _| {
        let is_type = matches!(
            node.kind(),
            "class_declaration" | "interface_declaration" | "enum_declaration" | "record_declaration"
        );
        if is_type && node.child_by_field_name("name").is_some_and(|name| &source[name.byte_range()] == type_name) {
            found = Some(node);
            return Walk::Stop;
        }
        Walk::Descend
    });
    found
}

/// `type_name`'s enum constants, interface constants and static fields, and
/// its static methods, `private` ones left out.
pub fn static_members(tree: &Tree, source: &str, type_name: &str) -> (Vec<FieldInfo>, Vec<MethodSignature>) {
    let (mut fields, mut methods) = (Vec::new(), Vec::new());
    let Some(body) = find_type_node(tree, source, type_name).and_then(|node| node.child_by_field_name("body")) else {
        return (fields, methods);
    };
    let mut cursor = body.walk();
    for member in body.named_children(&mut cursor) {
        match member.kind() {
            "enum_constant" => fields.extend(member.child_by_field_name("name").map(|name| FieldInfo {
                name: source[name.byte_range()].to_string(),
                java_type: type_name.to_string(),
                is_final: true,
            })),
            // What an enum declares after its constants.
            "enum_body_declarations" => {
                let mut cursor = member.walk();
                for member in member.named_children(&mut cursor) {
                    add_static(member, source, &mut fields, &mut methods);
                }
            }
            _ => add_static(member, source, &mut fields, &mut methods),
        }
    }
    (fields, methods)
}

fn add_static(member: Node, source: &str, fields: &mut Vec<FieldInfo>, methods: &mut Vec<MethodSignature>) {
    // An interface's constant is static without saying so.
    let is_static = member.kind() == "constant_declaration" || has_modifier(member, "static");
    if is_static && !has_modifier(member, "private") {
        fields.extend(fields_of_declaration(member, source));
        methods.extend(method_signature(member, source, true));
    }
}

#[cfg(test)]
#[path = "static_members_test.rs"]
mod static_members_test;
