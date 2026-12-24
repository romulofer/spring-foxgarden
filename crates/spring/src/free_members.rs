//! The functions and properties a Kotlin file declares outside of any type:
//! `fun Order.toDto()`, which every `Order` has where it is imported, and
//! `fun createOrder()`. Java has none.

use std::path::Path;

use fg_extension::{FreeMember, MemberKind, MemberView, ReceiverType, TypeMember, Visibility};
use tree_sitter::{Node, Tree};

use crate::KOTLIN;
use crate::code_model::{MAX_VALUES, Model};
use crate::identifier_type::{child_by_kind, expression_after_equals, property_value, receiver_type_node};
use crate::imports::package_of;
use crate::kotlin_members::{has_private_modifier, kotlin_function_signature, kotlin_member_property};
use crate::kotlin_view::with_arguments;
use crate::library_types::{UNKNOWN, name_and_arguments};
use crate::type_signature::{TypeArguments, without_packages};

/// The type every other one extends.
const ANY: &str = "Any";

/// One of them, and where it is declared.
struct Declared<'a> {
    node: Node<'a>,
    /// As its file writes it, empty when it does not.
    type_text: String,
    free: FreeMember,
}

/// Whether some line of `source` may start one. A declaration is taken to
/// start in the first column, so this can miss an indented one.
pub fn may_have_any(source: &str) -> bool {
    source.lines().filter(|line| !line.starts_with(char::is_whitespace)).any(|line| {
        let declares = |word: &str| matches!(word, "fun" | "val" | "var") || word.starts_with("fun<");
        let is_other = |word: &str| {
            matches!(word, "class" | "interface" | "object" | "import" | "package" | "typealias") || word.starts_with("//") || word.starts_with(['*', '}'])
        };
        line.split_whitespace().take_while(|word| !is_other(word)).any(declares)
    })
}

pub fn free_members(language_id: &str, path: &Path, tree: &Tree, source: &str) -> Vec<FreeMember> {
    // A script's are its own.
    let is_script = path.extension().is_some_and(|extension| extension == "kts");
    let mut members: Vec<FreeMember> = declared(language_id, tree, source).into_iter().map(|declared| declared.free).collect();
    members.iter_mut().filter(|_| is_script).for_each(|member| member.visibility = Visibility::File);
    members
}

/// The first of `types` that `member` extends, `Any` being the last of all.
pub fn extended_type(member: &FreeMember, types: &[String]) -> Option<usize> {
    if member.extends.first().is_some_and(|name| name == ANY) {
        return types.len().checked_sub(1);
    }
    types.iter().position(|type_| member.extends.iter().any(|extended| is_one(type_, extended)))
}

pub fn free_member_type(language_id: &str, tree: &Tree, source: &str, member: &FreeMember) -> Option<ReceiverType> {
    let declared = declared(language_id, tree, source).into_iter().find(|declared| {
        let free = &declared.free;
        free.member == member.member && free.extends == member.extends
    })?;
    let model = Model::of(language_id, tree, source)?;
    if !declared.type_text.is_empty() {
        return Some(model.receiver(model.type_named("", &declared.type_text), MemberView::Outside));
    }
    let value = match declared.free.member.kind {
        MemberKind::Method => expression_after_equals(child_by_kind(declared.node, "function_body")?),
        _ => property_value(declared.node, source),
    };
    model.value_type(value?, MAX_VALUES)
}

fn declared<'a>(language_id: &str, tree: &'a Tree, source: &str) -> Vec<Declared<'a>> {
    let Some(model) = Model::of(language_id, tree, source).filter(|_| language_id == KOTLIN) else {
        return Vec::new();
    };
    let root = tree.root_node();
    let package = package_of(root, source).unwrap_or_default();
    let mut cursor = root.walk();
    let declarations = root.named_children(&mut cursor);
    declarations.filter_map(|node| {
        let (kind, name, type_text, params, read_only) = match kotlin_function_signature(node, source, true) {
            Some(function) => (MemberKind::Method, function.name, function.return_type, function.params, false),
            None => {
                let property = kotlin_member_property(node, source)?;
                (MemberKind::Field, property.name, property.java_type, Vec::new(), property.is_final)
            }
        };
        let extends = receiver_type_node(node).map(|receiver| extended_names(&model, node, &source[receiver.byte_range()], source));
        let is_common = extends.as_ref().is_some_and(|names| names[0] == ANY);
        let free = FreeMember {
            qualified_name: if package.is_empty() { name.clone() } else { format!("{package}.{name}") },
            member: TypeMember { name, kind, type_text: without_packages(&type_text), params, read_only, is_common },
            extends: extends.unwrap_or_default(),
            visibility: if has_private_modifier(node, source) { Visibility::File } else { Visibility::Everywhere },
        };
        Some(Declared { node, type_text, free })
    }).collect()
}

/// The names of the type `receiver` that `declaration` extends. A type parameter
/// is its bound, and in the arguments of another type it is any.
fn extended_names(model: &Model, declaration: Node, receiver: &str, source: &str) -> Vec<String> {
    let parameters = type_parameters(declaration, source);
    let receiver = receiver.trim_matches(['(', ')']).trim_end_matches('?').trim();
    let written = match parameters.iter().find(|(name, _)| name == receiver) {
        Some((_, bound)) => bound.trim_end_matches('?').to_string(),
        None => receiver.to_string(),
    };
    let unknown: TypeArguments = parameters.into_iter().map(|(name, _)| (name, UNKNOWN.to_string())).collect();
    let extended = model.receiver(model.type_named("", &with_arguments(&written, &unknown)), MemberView::Outside);
    [extended.type_name].into_iter().chain(extended.library_names).collect()
}

/// Those of `declaration` itself, each with its bound.
fn type_parameters(declaration: Node, source: &str) -> TypeArguments {
    let Some(parameters) = child_by_kind(declaration, "type_parameters") else {
        return Vec::new();
    };
    let mut cursor = parameters.walk();
    let parameters = parameters.named_children(&mut cursor).filter(|part| part.kind() == "type_parameter");
    parameters.filter_map(|parameter| {
        let mut cursor = parameter.walk();
        let mut parts = parameter.named_children(&mut cursor).filter(|part| !part.is_extra() && !part.kind().contains("modifier"));
        let name = source[parts.next()?.byte_range()].to_string();
        Some((name, parts.next().map_or(ANY, |bound| &source[bound.byte_range()]).to_string()))
    }).collect()
}

/// Whether a value of `type_` is one of `extended`, which may leave some of its
/// arguments open: `List<Order>` is a `List<?>`.
fn is_one(type_: &str, extended: &str) -> bool {
    if extended == UNKNOWN || type_ == extended {
        return true;
    }
    let (name, arguments) = name_and_arguments(type_).unwrap_or((type_, Vec::new()));
    let Some((extended, wanted)) = name_and_arguments(extended) else { return false };
    // The arguments of a type may not be known.
    let mut arguments = arguments.into_iter();
    name == extended && wanted.into_iter().all(|wanted| is_one(arguments.next().unwrap_or_default(), wanted))
}

#[cfg(test)]
#[path = "free_members_test.rs"]
mod free_members_test;
