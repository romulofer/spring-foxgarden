//! What creates a value of a type of the project's: the constructors it
//! declares, and those the compiler or Lombok adds.

use tree_sitter::{Node, Tree};

use crate::fields::{body_members, has_modifier, record_components, type_body_java};
use crate::identifier_type::{child_by_kind, type_body_kotlin};
use crate::kotlin_members::{has_private_modifier, kotlin_parameters, primary_constructor_parameters};
use crate::lombok_members::generated_constructors;
use crate::methods::{MethodSignature, parameters};
use crate::type_names::{JAVA_TYPES, KOTLIN_TYPES, declared_name};
use crate::{JAVA, KOTLIN};

/// Those of `type_name`, by its own name, the `private` ones last. None for a
/// type that has no values of its own, such as an interface.
pub(crate) fn constructors(language_id: &str, tree: &Tree, source: &str, type_name: &str) -> Vec<MethodSignature> {
    let found = match language_id {
        JAVA => JAVA_TYPES.find(tree, source, type_name).and_then(|node| Some((node, of_java(tree, source, node)?))),
        KOTLIN => KOTLIN_TYPES.find(tree, source, type_name).and_then(|node| Some((node, of_kotlin(source, node)?))),
        _ => None,
    };
    let Some((name, all)) = found.and_then(|(node, all)| Some((declared_name(node, source)?, all))) else {
        return Vec::new();
    };
    all.into_iter().map(|params| MethodSignature { name: name.clone(), return_type: String::new(), params, takes_lambda: false }).collect()
}

type Parameters = Vec<(String, String)>;

fn of_java(tree: &Tree, source: &str, type_node: Node) -> Option<Vec<Parameters>> {
    if !matches!(type_node.kind(), "class_declaration" | "enum_declaration" | "record_declaration") {
        return None;
    }
    let mut declared: Vec<Node> = type_body_java(type_node).map(body_members).unwrap_or_default();
    declared.retain(|member| member.kind() == "constructor_declaration");
    declared.sort_by_key(|constructor| has_modifier(*constructor, "private"));
    let mut all: Vec<Parameters> =
        declared.iter().filter_map(|constructor| Some(parameters(constructor.child_by_field_name("parameters")?, source))).collect();
    if type_node.kind() == "record_declaration" {
        let components: Parameters =
            record_components(type_node, source).into_iter().map(|component| (component.java_type, component.name)).collect();
        let types = |parameters: &Parameters| parameters.iter().map(|(type_, _)| type_.clone()).collect::<Vec<_>>();
        if !all.iter().any(|declared| types(declared) == types(&components)) {
            all.insert(0, components);
        }
        return Some(all);
    }
    let generated = generated_constructors(tree, source, type_node, !all.is_empty());
    let has_none = all.is_empty() && generated.is_none();
    all.extend(generated.unwrap_or_default());
    if has_none {
        all.push(Vec::new());
    }
    Some(all)
}

fn of_kotlin(source: &str, type_node: Node) -> Option<Vec<Parameters>> {
    if type_node.kind() != "class_declaration" || child_by_kind(type_node, "interface").is_some() {
        return None;
    }
    let primary = child_by_kind(type_node, "primary_constructor").map(|primary| {
        let given = primary_constructor_parameters(type_node);
        (has_private_modifier(primary, source), kotlin_parameters(given, source))
    });
    let mut all: Vec<(bool, Parameters)> = primary.into_iter().collect();
    if let Some(body) = type_body_kotlin(type_node) {
        let mut cursor = body.walk();
        let secondary = body.named_children(&mut cursor).filter(|member| member.kind() == "secondary_constructor");
        all.extend(secondary.filter_map(|constructor| {
            let list = child_by_kind(constructor, "function_value_parameters")?;
            let mut cursor = list.walk();
            let given = list.named_children(&mut cursor).collect();
            Some((has_private_modifier(constructor, source), kotlin_parameters(given, source)))
        }));
    }
    if all.is_empty() {
        all.push((false, Vec::new()));
    }
    all.sort_by_key(|(is_private, _)| *is_private);
    Some(all.into_iter().map(|(_, parameters)| parameters).collect())
}

#[cfg(test)]
#[path = "constructors_test.rs"]
mod constructors_test;
