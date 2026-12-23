//! What a Java type has without a value of it: the members `Foo.` lists.

use tree_sitter::{Node, Tree};

use crate::fields::{FieldInfo, body_members, fields_of_declaration, has_modifier, type_body_java};
use crate::methods::{MethodSignature, method_signature};
use crate::type_names::{JAVA_TYPES, declared_name};

/// `type_name`'s enum constants, interface constants and static fields, and
/// its static methods, `private` ones left out. An enum has two it does not
/// declare.
pub fn static_members(tree: &Tree, source: &str, type_name: &str) -> (Vec<FieldInfo>, Vec<MethodSignature>) {
    let (mut fields, mut methods) = (Vec::new(), Vec::new());
    let Some(type_node) = JAVA_TYPES.find(tree, source, type_name) else {
        return (fields, methods);
    };
    fields.extend(enum_constants(type_node, source));
    for member in type_body_java(type_node).into_iter().flat_map(body_members) {
        // An interface's constant is static without saying so.
        let is_static = member.kind() == "constant_declaration" || has_modifier(member, "static");
        if is_static && !has_modifier(member, "private") {
            fields.extend(fields_of_declaration(member, source));
            methods.extend(method_signature(member, source, true));
        }
    }
    if type_node.kind() == "enum_declaration"
        && let Some(name) = declared_name(type_node, source)
    {
        methods.extend(implicit_enum_methods(&name, format!("{name}[]")));
    }
    (fields, methods)
}

/// `values()` and `valueOf(name)`, which the compiler adds to every enum.
pub(crate) fn implicit_enum_methods(enum_name: &str, array_type: String) -> [MethodSignature; 2] {
    [
        MethodSignature {
            name: "values".to_string(),
            return_type: array_type,
            params: Vec::new(),
        },
        MethodSignature {
            name: "valueOf".to_string(),
            return_type: enum_name.to_string(),
            params: vec![("String".to_string(), "name".to_string())],
        },
    ]
}

/// The constants of an enum, each a value of it. Empty for any other type.
pub(crate) fn enum_constants(type_node: Node, source: &str) -> Vec<FieldInfo> {
    let (Some(enum_name), Some(body)) = (declared_name(type_node, source), type_body_java(type_node)) else {
        return Vec::new();
    };
    body_members(body)
        .into_iter()
        .filter(|member| member.kind() == "enum_constant")
        .filter_map(|constant| declared_name(constant, source))
        .map(|name| FieldInfo {
            name,
            java_type: enum_name.clone(),
            is_final: true,
        })
        .collect()
}

/// The types declared in `type_name`'s body, `private` ones left out, each
/// with the keyword that declares it.
pub fn nested_types(tree: &Tree, source: &str, type_name: &str) -> Vec<(String, &'static str)> {
    let body = JAVA_TYPES.find(tree, source, type_name).and_then(type_body_java);
    body.into_iter()
        .flat_map(body_members)
        .filter(|member| !has_modifier(*member, "private"))
        .filter_map(|member| {
            let keyword = match member.kind() {
                "class_declaration" => "class",
                "interface_declaration" => "interface",
                "enum_declaration" => "enum",
                "record_declaration" => "record",
                "annotation_type_declaration" => "@interface",
                _ => return None,
            };
            Some((declared_name(member, source)?, keyword))
        })
        .collect()
}

#[cfg(test)]
#[path = "static_members_test.rs"]
mod static_members_test;
