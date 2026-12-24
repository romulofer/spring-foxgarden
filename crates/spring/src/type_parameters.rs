//! The type parameters that the project's sources declare (`T` of
//! `class Box<T>`), and what they stand for where a type is named with its
//! arguments: `Box<com.example.Order>`.

use fg_extension::TypeMember;
use tree_sitter::Node;

use crate::KOTLIN;
use crate::identifier_type::child_by_kind;
use crate::kotlin_names::{in_java_words, in_kotlin};
use crate::kotlin_view::with_arguments;
use crate::lambda_names::lambda_told_by;
use crate::jvm_library::shown;
use crate::type_signature::TypeArguments;

/// Those of `declaration` itself, a type or a function, each with its first
/// bound when it has one.
pub(crate) fn type_parameters(declaration: Node, source: &str) -> Vec<(String, Option<String>)> {
    let Some(parameters) = child_by_kind(declaration, "type_parameters") else {
        return Vec::new();
    };
    let written = |node: Node| source[node.byte_range()].to_string();
    let is_part = |part: &Node| !part.is_extra() && !part.kind().contains("modifier") && !part.kind().contains("annotation");
    let mut cursor = parameters.walk();
    let parameters = parameters.named_children(&mut cursor).filter(|part| part.kind() == "type_parameter");
    parameters.filter_map(|parameter| {
        let mut cursor = parameter.walk();
        let mut parts = parameter.named_children(&mut cursor).filter(is_part);
        let name = written(parts.next()?);
        let bound = parts.next().and_then(|bound| if bound.kind() == "type_bound" { bound.named_child(0) } else { Some(bound) });
        Some((name, bound.map(written)))
    }).collect()
}

/// The bound of the type parameter `name` that a function or a type around
/// `node` declares.
pub(crate) fn bound_around(node: Node, source: &str, name: &str) -> Option<String> {
    let name = name.trim_end_matches('?');
    let around = std::iter::successors(Some(node), |node| node.parent());
    around.flat_map(|node| type_parameters(node, source)).find(|(parameter, _)| parameter == name)?.1
}

/// `arguments`, by their names in full, as a source in `language_id` has them:
/// Java's `java.lang.Integer` is Kotlin's `kotlin.Int`.
pub(crate) fn in_words_of(language_id: &str, arguments: TypeArguments) -> TypeArguments {
    let translated = |written: &str| if language_id == KOTLIN { in_kotlin(written) } else { in_java_words(written) };
    arguments.into_iter().map(|(name, argument)| (name, translated(&argument))).collect()
}

/// `member` of a type given `arguments`, as a list in a file of the language
/// `reader` shows it.
pub(crate) fn fill(member: &mut TypeMember, arguments: &TypeArguments, reader: &str) {
    if arguments.is_empty() {
        return;
    }
    let as_shown = |argument: &str| match reader {
        KOTLIN => shown(argument, true),
        _ => shown(&in_java_words(argument), false),
    };
    let arguments: TypeArguments = arguments.iter().map(|(name, argument)| (name.clone(), as_shown(argument))).collect();
    let types = member.params.iter_mut().map(|(type_, _)| type_).chain([&mut member.type_text]);
    types.for_each(|type_| {
        *type_ = match type_.strip_suffix("...") {
            Some(repeated) => with_arguments(repeated, &arguments) + "...",
            None => with_arguments(type_, &arguments),
        };
    });
    // Its parameters are named by their types.
    if let (Some(lambda), Some((type_, _))) = (&mut member.lambda, member.params.last())
        && let Some(filled) = lambda_told_by(type_, lambda.after_others)
    {
        *lambda = filled;
    }
}

#[cfg(test)]
#[path = "type_parameters_test.rs"]
mod type_parameters_test;
