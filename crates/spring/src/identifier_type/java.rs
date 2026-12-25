//! Where a name is declared in Java, and with what type.

use tree_sitter::{Node, Tree};

use super::{Declared, given_with, lambda_parameter, local_variable, parameter_type, variable_type};
use crate::fields::{fields_in_class_body, record_components, type_body_java};
use crate::library_types::{steps_to_element, steps_to_lambda_parameter};
use crate::static_members::enum_constants;

/// What the parameter `name` of `lambda` is: its written type, else what the
/// method given the lambda gives to it.
fn lambda_parameter_java<'a>(lambda: Node<'a>, source: &str, name: &str) -> Option<Declared<'a>> {
    if let Some(written) = parameter_type(lambda, source, name).filter(|written| written != "var") {
        return Some(Declared::Type(written));
    }
    let parameters = lambda.child_by_field_name("parameters")?;
    let mut cursor = parameters.walk();
    let names: Vec<Node> = match parameters.kind() {
        "identifier" => vec![parameters],
        "formal_parameters" => {
            parameters.named_children(&mut cursor).filter_map(|parameter| parameter.child_by_field_name("name")).collect()
        }
        _ => parameters.named_children(&mut cursor).filter(|parameter| parameter.kind() == "identifier").collect(),
    };
    let index = names.iter().position(|parameter| &source[parameter.byte_range()] == name)?;
    let call_given = |argument: Node<'a>| argument.parent()?.parent().filter(|call| call.kind() == "method_invocation");
    let is_of_collectors = |call: &Node| {
        let object = call.child_by_field_name("object").map(|object| &source[object.byte_range()]);
        object.is_some_and(|object| matches!(object.split('.').next(), Some("Collectors" | "Comparator")))
    };
    if let Some(collector) = call_given(lambda).filter(|call| is_of_collectors(call) && source[call.byte_range()].starts_with("Collectors")) {
        return Some(Declared::Collected(collector, (index, names.len())));
    }
    let mut call = call_given(lambda);
    let is_collected = names.len() == 1 && call.as_ref().is_some_and(is_of_collectors);
    // `Comparator.comparing(order -> ...)` is given what the stream sorts.
    while let Some(collector) = call.filter(|call| names.len() == 1 && is_of_collectors(call)) {
        call = call_given(collector);
    }
    let creation = lambda.parent().and_then(|list| list.parent()).filter(|call| call.kind() != "method_invocation");
    if let Some((creation, created)) = creation.and_then(|creation| Some((creation, created_java(creation)?))) {
        let (given, function) = given_with(creation.child_by_field_name("arguments")?, lambda)?;
        let steps = lambda_parameter("", given, function, (index, names.len()), false);
        return Some(Declared::OfFunction(created, steps));
    }
    let part = call.and_then(|call| {
        let name = call.child_by_field_name("name")?;
        let method = &source[name.byte_range()];
        let object = call.child_by_field_name("object");
        if is_collected {
            return Some(Declared::Value(object?, steps_to_lambda_parameter(method, index, names.len())?));
        }
        let (given, function) = given_with(call.child_by_field_name("arguments")?, lambda)?;
        let steps = lambda_parameter(method, given, function, (index, names.len()), object.is_some());
        Some(object.map_or_else(|| Declared::OfFunction(name, steps.clone()), |object| Declared::Value(object, steps.clone())))
    });
    Some(part.unwrap_or(Declared::Unknown))
}

/// The type whose constructor `creation` calls, as it is written there or where
/// the type around is declared: `new Reply<Line>(..)`, `super(..)`, `this(..)`
/// and an enum's constant.
fn created_java(creation: Node) -> Option<Node> {
    let around = |kinds: &[&str]| {
        std::iter::successors(creation.parent(), Node::parent).find(|node| kinds.contains(&node.kind()))
    };
    match creation.kind() {
        "object_creation_expression" => creation.child_by_field_name("type"),
        "enum_constant" => around(&["enum_declaration"])?.child_by_field_name("name"),
        "explicit_constructor_invocation" => {
            let declaration = around(&["class_declaration", "enum_declaration", "record_declaration"])?;
            match creation.child_by_field_name("constructor")?.kind() {
                "super" => declaration.child_by_field_name("superclass")?.named_child(0),
                _ => declaration.child_by_field_name("name"),
            }
        }
        _ => None,
    }
}

/// What a scope around the cursor (a loop, a lambda, a method or a type)
/// declares `name` with. `None` for any other node.
fn declared_in_scope_java<'a>(scope: Node<'a>, source: &str, cursor_byte: usize, name: &str) -> Option<Declared<'a>> {
    match scope.kind() {
        // `for (Foo foo : foos)`
        "enhanced_for_statement" => {
            let variable = scope.child_by_field_name("name")?;
            let type_node = scope.child_by_field_name("type")?;
            let values = scope.child_by_field_name("value")?;
            let is_it = &source[variable.byte_range()] == name && cursor_byte > values.end_byte();
            is_it.then(|| match variable_type(type_node, Some(values), source) {
                Declared::Value(values, _) => Declared::Value(values, steps_to_element()),
                written => written,
            })
        }
        "lambda_expression" => lambda_parameter_java(scope, source, name),
        "method_declaration" | "constructor_declaration" | "compact_constructor_declaration" | "static_initializer" => {
            parameter_type(scope, source, name)
                .map(Declared::Type)
                .or_else(|| local_variable(scope, source, name, cursor_byte))
        }
        "class_declaration" | "interface_declaration" | "enum_declaration" | "record_declaration"
        | "object_creation_expression" | "enum_constant" => {
            // Statics too: a type's own code names them bare.
            let fields = type_body_java(scope).map(|body| fields_in_class_body(body, source, true, true));
            record_components(scope, source)
                .into_iter()
                .chain(enum_constants(scope, source))
                .chain(fields.unwrap_or_default())
                .find(|field| field.name == name)
                .map(|field| Declared::Type(field.java_type))
        }
        _ => None,
    }
}

/// What the variable `name` is declared with at `cursor_byte`, nearest scope
/// first: a loop's variable or a lambda's parameters, a method's parameters,
/// then its local variables, then the fields of the type around it, then whatever is around that type. `None` if nothing in
/// scope declares `name`.
pub(crate) fn declared_java<'a>(tree: &'a Tree, source: &str, cursor_byte: usize, name: &str) -> Option<Declared<'a>> {
    let mut scope = tree
        .root_node()
        .named_descendant_for_byte_range(cursor_byte, cursor_byte)?;
    loop {
        if let Some(declared) = declared_in_scope_java(scope, source, cursor_byte, name) {
            return Some(declared);
        }
        scope = scope.parent()?;
    }
}
