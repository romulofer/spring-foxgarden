//! What a Kotlin file declares, for the beans in it.

use tree_sitter::{Node, Tree};

use super::{Annotation, Callable, Declaration, Field, Kind, Slot};
use crate::type_names::starts_with_a_capital;

pub(super) fn declarations(tree: &Tree, source: &str) -> Vec<Declaration> {
    let mut found = Vec::new();
    let mut left = vec![(tree.root_node(), String::new())];
    while let Some((around, prefix)) = left.pop() {
        for node in children(around) {
            if node.kind() == "annotated_expression" {
                found.extend(misread_annotation(node, source));
                continue;
            }
            if !matches!(node.kind(), "class_declaration" | "object_declaration") {
                continue;
            }
            let Some(name) = node.child_by_field_name("name") else { continue };
            let path = format!("{prefix}{}", &source[name.byte_range()]);
            let is_word = |word: &str| {
                let mut cursor = node.walk();
                node.children(&mut cursor).any(|child| child.kind() == word)
            };
            let modifiers = modifiers(node, source);
            let has = |modifier: &str| modifiers.iter().any(|text| text == modifier);
            let body = part(node, "class_body");
            let members = body.map(children).unwrap_or_default();
            let of_kind = |kind: &'static str| members.iter().copied().filter(move |member| member.kind() == kind);
            let primary = part(node, "primary_constructor").map(|constructor| Callable {
                name: text(name, source),
                at: name.start_byte(),
                annotations: annotations(constructor, source),
                parameters: parameters(part(constructor, "class_parameters"), source),
                gives: None,
            });
            let secondary = of_kind("secondary_constructor").map(|constructor| Callable {
                name: text(name, source),
                at: constructor.start_byte(),
                annotations: annotations(constructor, source),
                parameters: parameters(part(constructor, "function_value_parameters"), source),
                gives: None,
            });
            // The primary one is the one used where nothing says otherwise.
            let mut constructors: Vec<Callable> = primary.into_iter().collect();
            constructors.extend(secondary.filter(|secondary| constructors_apart(&constructors, secondary)).collect::<Vec<_>>());
            found.push(Declaration {
                at: name.start_byte(),
                kind: if has("annotation") {
                    Kind::Annotation
                } else if is_word("interface") {
                    Kind::Interface
                } else {
                    Kind::Class
                },
                is_abstract: has("abstract") || has("sealed"),
                annotations: annotations(node, source),
                parents: parents(node, source),
                constructors,
                fields: of_kind("property_declaration").filter_map(|node| field(node, source)).collect(),
                methods: of_kind("function_declaration").filter_map(|node| method(node, source)).collect(),
                path: path.clone(),
            });
            left.extend(body.map(|body| (body, format!("{path}."))));
        }
    }
    found.sort_by_key(|declaration| declaration.at);
    found
}

/// Whether a secondary constructor is to be looked at beside those there are:
/// Spring takes the primary one, unless another is annotated.
fn constructors_apart(primary: &[Callable], secondary: &Callable) -> bool {
    primary.is_empty() || !secondary.annotations.is_empty()
}

/// `@Component annotation class UseCase`, which the grammar takes for an
/// expression where no body follows.
fn misread_annotation(node: Node, source: &str) -> Option<Declaration> {
    let mut found = Vec::new();
    let mut rest = node;
    // Of several annotations, each is around the next.
    while rest.kind() == "annotated_expression" {
        let parts = children(rest);
        found.extend(parts.iter().filter_map(|part| annotation(*part, source)));
        rest = *parts.last()?;
    }
    let mut words = source[rest.byte_range()].split_whitespace();
    if words.next() != Some("annotation") || words.next() != Some("class") {
        return None;
    }
    let name = words.next()?.split(['(', '{']).next()?.to_string();
    let at = rest.start_byte() + source[rest.byte_range()].find(&name)?;
    Some(Declaration {
        path: name,
        at,
        kind: Kind::Annotation,
        is_abstract: false,
        annotations: found,
        parents: Vec::new(),
        constructors: Vec::new(),
        fields: Vec::new(),
        methods: Vec::new(),
    })
}

fn children(node: Node) -> Vec<Node> {
    let mut cursor = node.walk();
    node.named_children(&mut cursor).collect()
}

fn part<'a>(node: Node<'a>, kind: &str) -> Option<Node<'a>> {
    children(node).into_iter().find(|child| child.kind() == kind)
}

fn text(node: Node, source: &str) -> String {
    source[node.byte_range()].to_string()
}

fn modifiers(node: Node, source: &str) -> Vec<String> {
    let modifiers = part(node, "modifiers").map(children).unwrap_or_default();
    modifiers.into_iter().filter(|child| child.kind() != "annotation").map(|child| text(child, source)).collect()
}

fn annotations(node: Node, source: &str) -> Vec<Annotation> {
    let modifiers = children(node).into_iter().filter(|child| matches!(child.kind(), "modifiers" | "parameter_modifiers"));
    modifiers.flat_map(children).filter_map(|child| annotation(child, source)).collect()
}

fn annotation(node: Node, source: &str) -> Option<Annotation> {
    if node.kind() != "annotation" {
        return None;
    }
    let call = part(node, "constructor_invocation");
    let type_ = part(call.unwrap_or(node), "user_type")?;
    let name = children(type_).into_iter().rfind(|child| child.kind() == "identifier")?;
    let arguments = call.and_then(|call| part(call, "value_arguments")).map(children).unwrap_or_default();
    let value = arguments.into_iter().find_map(|argument| {
        let parts = children(argument);
        let key = parts.first().filter(|key| parts.len() > 1 && key.kind() == "identifier");
        let is_name = key.is_none_or(|key| matches!(&source[key.byte_range()], "value" | "name"));
        parts.last().filter(|_| is_name).and_then(|value| first_text(*value, source))
    });
    Some(Annotation { name: text(name, source), value, text: text(node, source) })
}

/// A text, or the first one of `["a", "b"]`.
fn first_text(node: Node, source: &str) -> Option<String> {
    match node.kind() {
        "string_literal" => part(node, "string_content").map(|content| text(content, source)),
        "collection_literal" => children(node).into_iter().find_map(|child| first_text(child, source)),
        _ => None,
    }
}

fn parents(node: Node, source: &str) -> Vec<String> {
    let specifiers = part(node, "delegation_specifiers").map(children).unwrap_or_default();
    // `Base(x)`, `Port` and `Port by other`: the type is the first there is.
    let type_in = |specifier: Node| {
        let mut left = vec![specifier];
        while let Some(node) = left.pop() {
            if node.kind() == "user_type" {
                return Some(text(node, source));
            }
            left.extend(children(node).into_iter().rev());
        }
        None
    };
    specifiers.into_iter().filter_map(type_in).collect()
}

/// The type written directly in `node`.
fn written_type(node: Node, source: &str) -> Option<String> {
    let type_ = children(node).into_iter().find(|child| matches!(child.kind(), "user_type" | "nullable_type"))?;
    Some(text(type_, source))
}

/// The parameters of a list. The modifiers of a function's stand before them,
/// those of a class' inside.
fn parameters(list: Option<Node>, source: &str) -> Vec<Slot> {
    let mut found = Vec::new();
    let mut before = Vec::new();
    for node in list.map(children).unwrap_or_default() {
        match node.kind() {
            "parameter_modifiers" | "modifiers" => {
                before = children(node).into_iter().filter_map(|child| annotation(child, source)).collect();
            }
            "parameter" | "class_parameter" => {
                let mut annotations = annotations(node, source);
                annotations.append(&mut before);
                found.extend(slot(node, annotations, source));
            }
            _ => {}
        }
    }
    found
}

fn slot(node: Node, annotations: Vec<Annotation>, source: &str) -> Option<Slot> {
    let name = part(node, "identifier")?;
    Some(Slot { name: text(name, source), type_: written_type(node, source)?, annotations, at: name.start_byte() })
}

fn field(node: Node, source: &str) -> Option<Field> {
    let slot = slot(part(node, "variable_declaration")?, annotations(node, source), source)?;
    Some(Field { slot, is_static: false, is_final: false, has_value: false })
}

fn method(node: Node, source: &str) -> Option<Callable> {
    let name = node.child_by_field_name("name")?;
    let list = part(node, "function_value_parameters");
    let after = children(node).into_iter().skip_while(|child| child.kind() != "function_value_parameters");
    let gives = after.into_iter().find(|child| matches!(child.kind(), "user_type" | "nullable_type"));
    Some(Callable {
        name: text(name, source),
        at: name.start_byte(),
        annotations: annotations(node, source),
        parameters: parameters(list, source),
        gives: gives.map(|type_| text(type_, source)).or_else(|| created_type(node, source)),
    })
}

/// What `= OrderClient(url)` gives: the type of the one it creates.
fn created_type(node: Node, source: &str) -> Option<String> {
    let mut value = part(node, "function_body")?;
    value = *children(value).first()?;
    let called = children(value).into_iter().next().filter(|_| value.kind() == "call_expression")?;
    let name = text(called, source);
    (called.kind() == "identifier" && starts_with_a_capital(&name)).then_some(name)
}
