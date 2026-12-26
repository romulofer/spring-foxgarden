//! What a Java type has without a value of it: the members `Foo.` lists.

use tree_sitter::{Node, Tree};

use crate::fields::{FieldInfo, body_members, fields_of_declaration, has_modifier, type_body_java};
use crate::lombok_members::{field_name_constants, generated_methods, generated_types, is_utility_class};
use crate::methods::{MethodSignature, method_signature};
use crate::type_names::{JAVA_TYPES, declared_name};

/// `type_name`'s enum constants, interface constants and static fields, and
/// its static methods, `private` ones left out unless `is_inside`. An enum has two it does not
/// declare, and Lombok adds `builder()` and its like, or the whole type
/// (`Order.Fields`).
pub fn static_members(tree: &Tree, source: &str, type_name: &str, is_inside: bool) -> (Vec<FieldInfo>, Vec<MethodSignature>) {
    let (mut fields, mut methods) = (Vec::new(), Vec::new());
    let field_names = field_name_constants(tree, source, type_name);
    let Some(type_node) = JAVA_TYPES.find(tree, source, type_name) else {
        if let Some((names, is_enum)) = field_names {
            fields.extend(names);
            let name = type_name.rsplit('.').next().filter(|_| is_enum);
            methods.extend(name.into_iter().flat_map(|name| implicit_enum_methods(name, format!("{name}[]"))));
        }
        return (fields, methods);
    };
    fields.extend(enum_constants(type_node, source));
    let is_utility = is_utility_class(tree, source, type_node);
    let members = type_body_java(type_node).map(body_members).unwrap_or_default();
    let written = || members.iter().filter_map(|member| method_signature(*member, source)).collect::<Vec<_>>();
    let generated = generated_methods(tree, source, type_name, written);
    methods.extend(
        generated
            .into_iter()
            .filter(|method| method.has_modifier("static") && (is_inside || !method.has_modifier("private")))
            .map(|generated| generated.method),
    );
    for member in members {
        // An interface's constant is static without saying so.
        let is_static = member.kind() == "constant_declaration" || has_modifier(member, "static") || is_utility;
        if is_static && (is_inside || !has_modifier(member, "private")) {
            fields.extend(fields_of_declaration(member, source));
            methods.extend(method_signature(member, source));
        }
    }
    // A type declared for them has those it lacks added.
    for name in field_names.map(|(names, _)| names).unwrap_or_default() {
        if !fields.iter().any(|field| field.name == name.name) {
            fields.push(name);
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
            lambda: None,
        },
        MethodSignature {
            name: "valueOf".to_string(),
            return_type: enum_name.to_string(),
            params: vec![("String".to_string(), "name".to_string())],
            lambda: None,
        },
    ]
}

/// The constants of an enum, each a value of it. Empty for any other type.
pub(crate) fn enum_constants(type_node: Node, source: &str) -> Vec<FieldInfo> {
    if type_node.kind() != "enum_declaration" {
        return Vec::new();
    }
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

/// The types declared in `type_name`'s body, `private` ones left out unless
/// `is_inside`, each
/// with the keyword that declares it, and those Lombok adds to it.
pub fn nested_types(tree: &Tree, source: &str, type_name: &str, is_inside: bool) -> Vec<(String, &'static str)> {
    let Some(type_node) = JAVA_TYPES.find(tree, source, type_name) else {
        return Vec::new();
    };
    let mut types: Vec<(String, &'static str)> = type_body_java(type_node)
        .into_iter()
        .flat_map(body_members)
        .filter_map(|member| {
            let keyword = match member.kind() {
                "class_declaration" => "class",
                "interface_declaration" => "interface",
                "enum_declaration" => "enum",
                "record_declaration" => "record",
                "annotation_type_declaration" => "@interface",
                _ => return None,
            };
            // Asked last, as most members are no types.
            if !is_inside && has_modifier(member, "private") {
                return None;
            }
            Some((declared_name(member, source)?, keyword))
        })
        .collect();
    for generated in generated_types(tree, source, type_node) {
        if !types.iter().any(|(name, _)| *name == generated.0) {
            types.push(generated);
        }
    }
    types
}

#[cfg(test)]
#[path = "static_members_test.rs"]
mod static_members_test;
