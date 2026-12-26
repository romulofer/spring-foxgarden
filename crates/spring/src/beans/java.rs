//! What a Java file declares, for the beans in it.

use tree_sitter::{Node, Tree};

use super::{Annotation, Callable, Declaration, Field, Kind, Slot};
use crate::fields::has_modifier;

pub(super) fn declarations(tree: &Tree, source: &str) -> Vec<Declaration> {
    let mut found = Vec::new();
    let mut left = vec![(tree.root_node(), String::new())];
    while let Some((around, prefix)) = left.pop() {
        for node in children(around) {
            let kind = match node.kind() {
                "class_declaration" | "record_declaration" | "enum_declaration" => Kind::Class,
                "interface_declaration" => Kind::Interface,
                "annotation_type_declaration" => Kind::Annotation,
                _ => continue,
            };
            let Some(name) = node.child_by_field_name("name") else { continue };
            let path = format!("{prefix}{}", &source[name.byte_range()]);
            let body = node.child_by_field_name("body");
            let members = body.map(children).unwrap_or_default();
            let of_kind = |kind: &'static str| members.iter().copied().filter(move |member| member.kind() == kind);
            let mut constructors: Vec<Callable> =
                of_kind("constructor_declaration").filter_map(|node| callable(node, source)).collect();
            // A record's own.
            if constructors.is_empty() && node.child_by_field_name("parameters").is_some() {
                constructors.extend(callable(node, source));
            }
            found.push(Declaration {
                at: name.start_byte(),
                kind,
                is_abstract: has_modifier(node, "abstract"),
                annotations: annotations(node, source),
                parents: parents(node, source),
                constructors,
                fields: of_kind("field_declaration").flat_map(|node| fields(node, source)).collect(),
                methods: of_kind("method_declaration").filter_map(|node| callable(node, source)).collect(),
                path: path.clone(),
            });
            left.extend(body.map(|body| (body, format!("{path}."))));
        }
    }
    found.sort_by_key(|declaration| declaration.at);
    found
}

fn children(node: Node) -> Vec<Node> {
    let mut cursor = node.walk();
    node.named_children(&mut cursor).collect()
}

fn parents(node: Node, source: &str) -> Vec<String> {
    let mut parents = Vec::new();
    for clause in children(node) {
        match clause.kind() {
            "superclass" => parents.extend(children(clause).into_iter().map(|type_| text(type_, source))),
            "super_interfaces" | "extends_interfaces" => {
                parents.extend(children(clause).into_iter().flat_map(children).map(|type_| text(type_, source)));
            }
            _ => {}
        }
    }
    parents
}

fn text(node: Node, source: &str) -> String {
    source[node.byte_range()].to_string()
}

fn annotations(node: Node, source: &str) -> Vec<Annotation> {
    let modifiers = children(node).into_iter().filter(|child| child.kind() == "modifiers");
    modifiers.flat_map(children).filter_map(|annotation| {
        let name = annotation.child_by_field_name("name")?;
        let name = source[name.byte_range()].rsplit('.').next()?.to_string();
        let arguments = annotation.child_by_field_name("arguments").map(children).unwrap_or_default();
        let value = arguments.into_iter().find_map(|argument| {
            let Some(key) = argument.child_by_field_name("key") else { return first_text(argument, source) };
            let is_name = matches!(&source[key.byte_range()], "value" | "name");
            argument.child_by_field_name("value").filter(|_| is_name).and_then(|value| first_text(value, source))
        });
        Some(Annotation { name, value, text: text(annotation, source) })
    }).collect()
}

/// A text, or the first one of `{"a", "b"}`.
fn first_text(node: Node, source: &str) -> Option<String> {
    match node.kind() {
        "string_literal" => Some(source[node.byte_range()].trim_matches('"').to_string()).filter(|text| !text.is_empty()),
        "element_value_array_initializer" => children(node).into_iter().find_map(|child| first_text(child, source)),
        _ => None,
    }
}

fn callable(node: Node, source: &str) -> Option<Callable> {
    let name = node.child_by_field_name("name")?;
    let parameters = node.child_by_field_name("parameters").map(children).unwrap_or_default();
    Some(Callable {
        name: text(name, source),
        at: name.start_byte(),
        annotations: annotations(node, source),
        parameters: parameters.into_iter().filter_map(|parameter| slot(parameter, parameter, source)).collect(),
        gives: node.child_by_field_name("type").map(|type_| text(type_, source)),
    })
}

/// What `declaration` declares by the name `named` has.
fn slot(declaration: Node, named: Node, source: &str) -> Option<Slot> {
    let name = named.child_by_field_name("name")?;
    Some(Slot {
        name: text(name, source),
        type_: text(declaration.child_by_field_name("type")?, source),
        annotations: annotations(declaration, source),
        at: name.start_byte(),
    })
}

fn fields(declaration: Node, source: &str) -> Vec<Field> {
    let declarators = children(declaration).into_iter().filter(|child| child.kind() == "variable_declarator");
    declarators.filter_map(|declarator| {
        Some(Field {
            slot: slot(declaration, declarator, source)?,
            is_static: has_modifier(declaration, "static"),
            is_final: has_modifier(declaration, "final"),
            has_value: declarator.child_by_field_name("value").is_some(),
        })
    }).collect()
}
