//! Receiver-type resolution for dot-completion: given a bare
//! identifier `x` and where the cursor sits, what's `x`'s declared type?
//! `this.`/`super.` aren't handled here — those route directly through
//! `enclosing_class`/`superclass_name` at the call site ("no new resolution logic, just
//! routing"). This
//! module only resolves case 2, a bare identifier: nearest declaration
//! wins, in order parameter, then local variable, then field.
//!
//! Purely syntactic, same as `methods.rs`/`fields.rs`: a JDK/stdlib-typed
//! local resolves here exactly like a project-local type would (e.g.
//! `String s` resolves to `Some("String")`) — there's no classpath
//! knowledge at this layer to tell the difference. Filtering those out is
//! the member lookup's job, where the resolved name fails to find a matching
//! project source file and the caller falls back to word-completion.

mod java;
mod kotlin;

use std::ops::Range;

use fg_extension::{GivenValue, LambdaParameter, MemberStep, StepKind, Walk, walk_tree};
use tree_sitter::Node;
use crate::library_types::{call, steps_to_lambda_parameter};

pub(crate) use java::declared_java;
pub(crate) use kotlin::{
    LambdaCall, This, declared_kotlin, enclosing_class_kotlin, expression_after_equals, expression_type_kotlin,
    is_open_creation, is_property_named, is_told_by_creation, last_child, property_declaration_type, property_value,
    receiver_type_node, this_kotlin, this_labelled, this_of_lambda, type_body_kotlin,
};

/// What the declaration of a variable tells of its type.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Declared<'a> {
    /// The type as written, or as the form of its value alone tells it.
    Type(String),
    /// No type is written: the value it comes from, and the members to follow
    /// from that value's type to its own, none when it is set to the value.
    Value(Node<'a>, Vec<MemberStep>),
    /// The same, from what the function named here, called on nothing, is a
    /// member of. In Java it may be the type that a `new` creates.
    OfFunction(Node<'a>, Vec<MemberStep>),
    /// What a stream is collected by, `Collectors.mapping(..)`, and which value
    /// of how many a function takes that it is given.
    Collected(Node<'a>, (usize, usize)),
    /// Neither, so nothing further out by the same name is meant.
    Unknown,
}

fn parameter_type(function: Node, source: &str, name: &str) -> Option<String> {
    let params = function.child_by_field_name("parameters")?;
    let mut cursor = params.walk();
    for param in params.children(&mut cursor) {
        if param.kind() != "formal_parameter" {
            continue;
        }
        let param_name = param.child_by_field_name("name")?;
        if &source[param_name.byte_range()] == name {
            let type_node = param.child_by_field_name("type")?;
            return Some(source[type_node.byte_range()].to_string());
        }
    }
    None
}

/// The nearest declaration of local `name` that ends before `cursor_byte` in
/// the subtree: a variable is not in scope before its declaration nor in its
/// own value, and of two same-named locals the later preceding one wins.
/// Subtrees that begin after the cursor are not walked. Block scoping is not
/// modelled.
fn local_variable<'a>(root: Node<'a>, source: &str, name: &str, cursor_byte: usize) -> Option<Declared<'a>> {
    let mut best: Option<(usize, Declared<'a>)> = None;
    walk_tree(root, |node, _| {
        // What another method declares, in a class inside this one, is its own.
        let is_elsewhere = node != root && node.kind() == "method_declaration" && node.end_byte() <= cursor_byte;
        if node.start_byte() > cursor_byte || is_elsewhere {
            return Walk::Skip;
        }
        if node.end_byte() < cursor_byte
            && best.as_ref().is_none_or(|(start, _)| node.start_byte() >= *start)
            && let Some(declared) = declared_by(node, source, name)
        {
            best = Some((node.start_byte(), declared));
        }
        Walk::Descend
    });
    best.map(|(_, declared)| declared)
}

/// What `node` declares `name` with, if it is a statement or a pattern that
/// declares a local of that name.
fn declared_by<'a>(node: Node<'a>, source: &str, name: &str) -> Option<Declared<'a>> {
    let is_named = |node: &Node| &source[node.byte_range()] == name;
    match node.kind() {
        "local_variable_declaration" => {
            let mut cursor = node.walk();
            let declarator = node
                .children_by_field_name("declarator", &mut cursor)
                .find(|declarator| declarator.child_by_field_name("name").as_ref().is_some_and(is_named))?;
            Some(variable_type(node.child_by_field_name("type")?, declarator.child_by_field_name("value"), source))
        }
        // `try (Foo foo = ...)`
        "resource" => {
            node.child_by_field_name("name").filter(is_named)?;
            Some(variable_type(node.child_by_field_name("type")?, node.child_by_field_name("value"), source))
        }
        // `foo instanceof Foo name`
        "instanceof_expression" => {
            node.child_by_field_name("name").filter(is_named)?;
            Some(variable_type(node.child_by_field_name("right")?, None, source))
        }
        // `catch (Foo name)`, `case Foo name`, `Point(Foo name)`
        "catch_formal_parameter" | "type_pattern" | "record_pattern_component" => {
            let mut cursor = node.walk();
            let parts: Vec<Node> = node.named_children(&mut cursor).filter(|part| part.kind() != "modifiers").collect();
            let [type_node, variable] = parts[..] else {
                return None;
            };
            is_named(&variable).then(|| variable_type(type_node, None, source))
        }
        _ => None,
    }
}

/// The type a local is declared with. For a `var`, or Lombok's `val`, it is the one its value is
/// created with (`new Foo()`), else its value tells it, as it does the type
/// arguments left out of `new Foo<>(bar)`.
fn variable_type<'a>(type_node: Node, value: Option<Node<'a>>, source: &str) -> Declared<'a> {
    let written = |node: Node| Declared::Type(source[node.byte_range()].to_string());
    if !matches!(&source[type_node.byte_range()], "var" | "val") {
        return written(type_node);
    }
    let Some(value) = value else {
        return Declared::Unknown;
    };
    let is_open = |type_: &Node| child_by_kind(*type_, "type_arguments").is_some_and(|arguments| arguments.named_child_count() == 0);
    let created = value.child_by_field_name("type").filter(|_| value.kind() == "object_creation_expression");
    created.filter(|type_| !is_open(type_)).map_or(Declared::Value(value, Vec::new()), written)
}

/// The step to the `index`th of the `count` parameters of a lambda, the
/// `function`th of the values `given` to a call of `method`. `on_value` tells
/// whether the call is on something.
fn lambda_parameter(
    method: &str,
    given: Vec<Range<usize>>,
    function: usize,
    (index, count): (usize, usize),
    on_value: bool,
) -> Vec<MemberStep> {
    let otherwise = steps_to_lambda_parameter(method, index, count).filter(|_| on_value);
    if let Some(steps) = otherwise.as_ref().filter(|steps| steps.is_empty()) {
        return steps.clone();
    }
    let given: Vec<GivenValue> =
        given.into_iter().map(|range| GivenValue { supertypes: Vec::new(), range, is_function: false, name: None, type_: None }).collect();
    vec![MemberStep {
        arguments: Some(given.len()),
        given,
        kind: StepKind::LambdaParameter(LambdaParameter { function, index, count, otherwise }),
        ..call(method)
    }]
}

/// Where each of a Java call's `arguments` is, and which of them `lambda` is.
fn given_with(arguments: Node, lambda: Node) -> Option<(Vec<Range<usize>>, usize)> {
    let mut cursor = arguments.walk();
    let given: Vec<Node> = arguments.named_children(&mut cursor).filter(|given| !given.is_extra() && !given.is_error()).collect();
    let function = given.iter().position(|given| *given == lambda)?;
    Some((given.iter().map(Node::byte_range).collect(), function))
}

// --- Kotlin ---
//
// None of the node kinds below (`parameter`, `class_parameter`,
// `variable_declaration`, `property_declaration`, `class_parameters`,
// `function_value_parameters`) carry field names in
// `tree-sitter-kotlin-ng`'s own `node-types.json` (verified fresh against
// 1.1.0's grammar, per `TECHNICAL_DEBT.md` #3's discipline) — everything
// here is `child_by_kind`, never `child_by_field_name`.

pub(crate) fn child_by_kind<'a>(node: Node<'a>, kind: &str) -> Option<Node<'a>> {
    let mut cursor = node.walk();
    node.children(&mut cursor).find(|c| c.kind() == kind)
}

/// `parameter`/`class_parameter` both shape as `identifier` then a type
/// node (concretely `user_type` or another `type` subtype — `type` itself
/// never appears as a literal node kind) as their two relevant named
/// children, `class_parameter` additionally allowing an optional
/// `modifiers` before and a default-value `expression` after. Taking the
/// first non-`identifier`/non-`modifiers` named child as the type relies
/// on `type` always preceding a default `expression` in source order,
/// true for both node kinds.
pub(crate) fn identifier_and_type_children<'a>(node: Node<'a>) -> (Option<Node<'a>>, Option<Node<'a>>) {
    let mut identifier = None;
    let mut type_node = None;
    let mut cursor = node.walk();
    for child in node.named_children(&mut cursor) {
        match child.kind() {
            "identifier" if identifier.is_none() => identifier = Some(child),
            "modifiers" => {}
            _ if type_node.is_none() => type_node = Some(child),
            _ => {}
        }
    }
    (identifier, type_node)
}

#[cfg(test)]
#[path = "identifier_type_test.rs"]
mod identifier_type_test;

#[cfg(test)]
#[path = "identifier_type_kotlin_test.rs"]
mod identifier_type_kotlin_test;
