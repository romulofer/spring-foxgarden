//! The functions and properties a Kotlin file declares outside of any type:
//! `fun Order.toDto()`, which every `Order` has where it is imported, and
//! `fun createOrder()`. Java has none.

use std::path::Path;

use fg_extension::{FreeMember, GivenValue, LambdaParameter, MemberKind, MemberStep, MemberView, ReceiverType, StepKind, TypeMember, Visibility};
use tree_sitter::{Node, Tree};

use crate::KOTLIN;
use crate::code_model::{MAX_VALUES, Model};
use crate::identifier_type::{child_by_kind, expression_after_equals, is_told_by_creation, property_value, receiver_type_node};
use crate::imports::package_of;
use crate::inferred_arguments::{self, Signature};
use crate::kotlin_members::{has_private_modifier, kotlin_function_signature, kotlin_member_property};
use crate::kotlin_names::in_kotlin;
use crate::kotlin_view::with_arguments;
use crate::library_types::{UNKNOWN, holds_others, name_and_arguments};
use crate::type_names::type_path;
use crate::type_parameters::type_parameters;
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

/// `Extension::free_member_type`
pub fn free_member_type(
    language_id: &str,
    tree: &Tree,
    source: &str,
    member: &FreeMember,
    step: &MemberStep,
    types: &[String],
) -> Option<ReceiverType> {
    let declared = declaration_of(language_id, tree, source, member)?;
    let model = Model::of(language_id, tree, source)?;
    let signature = declared.signature(source);
    let called = || declared.called(step, types, source);
    if let StepKind::LambdaParameter(parameter) = &step.kind {
        let called = called();
        let StepKind::LambdaParameter(of_called) = &called.kind else { return None };
        return model.taken("", &Vec::new(), inferred_arguments::taken(&[signature], &called, of_called)?, parameter);
    }
    if step.kind.is_of_function_given() {
        let called = called();
        let StepKind::LambdaReceiver { function } = called.kind else { return None };
        let written = inferred_arguments::receiver(&[signature], &called, function)?;
        return Some(model.receiver(model.type_named("", &written), MemberView::Outside));
    }
    let value = match declared.free.member.kind {
        MemberKind::Method => child_by_kind(declared.node, "function_body").and_then(expression_after_equals),
        _ => property_value(declared.node, source),
    };
    let type_text = &declared.type_text;
    if !type_text.is_empty()
        && !signature.parameters.is_empty()
        && let Some(told) = inferred_arguments::returned(&[signature], &called())
    {
        return Some(model.receiver(model.type_named("", &told), MemberView::Outside));
    }
    if !type_text.is_empty() && !value.is_some_and(|value| is_told_by_creation(value, source, type_text)) {
        return Some(model.receiver(model.type_named("", type_text), MemberView::Outside));
    }
    model.value_type(value?, MAX_VALUES)
}

/// `Extension::free_member_depends_on_arguments`
pub fn free_member_depends_on_arguments(language_id: &str, tree: &Tree, source: &str, member: &FreeMember, step: &MemberStep) -> bool {
    let signature = declaration_of(language_id, tree, source, member).map(|declared| [declared.signature(source)]);
    signature.is_some_and(|signature| match step.kind.is_of_function_given() {
        true => inferred_arguments::taken_depends_on_arguments(&signature, step),
        false => inferred_arguments::depends_on_arguments(&signature, step),
    })
}

fn declaration_of<'a>(language_id: &str, tree: &'a Tree, source: &str, member: &FreeMember) -> Option<Declared<'a>> {
    declared(language_id, tree, source).into_iter().find(|declared| {
        let free = &declared.free;
        free.member == member.member && free.extends == member.extends
    })
}

impl Declared<'_> {
    /// The type it extends, as written.
    fn extended<'s>(&self, source: &'s str) -> Option<&'s str> {
        let written = &source[receiver_type_node(self.node)?.byte_range()];
        Some(written.trim_matches(['(', ')']).trim_end_matches('?').trim())
    }

    /// What it takes and gives. What it extends is the first value it takes.
    fn signature(&self, source: &str) -> Signature {
        let extended = self.extended(source).map(|type_| (type_.to_string(), "this".to_string()));
        Signature {
            parameters: type_parameters(self.node, source),
            takes: extended.into_iter().chain(self.free.member.params.iter().cloned()).collect(),
            returns: self.type_text.clone(),
        }
    }

    /// `step` with the value it is called on, of `types`, as the first it is
    /// given.
    fn called(&self, step: &MemberStep, types: &[String], source: &str) -> MemberStep {
        let mut step = step.clone();
        let Some(extended) = self.extended(source) else { return step };
        let is_own = type_parameters(self.node, source).iter().any(|(name, _)| name == extended);
        // `T` is the type itself, by its name in full where a library has it.
        let name = |written: &str| name_and_arguments(written).map_or(written, |(name, _)| name).to_string();
        let itself = types.first().map(|first| {
            let in_full = |known: &&String| type_path(&name(known)) != name(known) && type_path(&name(known)) == type_path(&name(first));
            types.iter().find(in_full).unwrap_or(first)
        });
        let type_ = if is_own { itself } else { extended_type(&self.free, types).and_then(|at| types.get(at)) };
        let type_ = type_.map(|type_name| ReceiverType {
            type_name: in_kotlin(type_name),
            source_name: String::new(),
            view: MemberView::Outside,
            in_this_file: false,
            library_names: Vec::new(),
            steps: Vec::new(),
            is_the_receivers: false,
            otherwise: None,
        });
        step.given.insert(0, GivenValue { range: 0..0, is_function: false, name: None, type_ });
        step.arguments = Some(step.arguments.unwrap_or_default() + 1);
        match &mut step.kind {
            StepKind::LambdaParameter(LambdaParameter { function, .. }) | StepKind::LambdaReceiver { function } => *function += 1,
            _ => {}
        }
        step
    }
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
        let (kind, name, type_text, params, read_only, takes_lambda) = match kotlin_function_signature(node, source, true) {
            Some(function) => (MemberKind::Method, function.name, function.return_type, function.params, false, function.takes_lambda),
            None => {
                let property = kotlin_member_property(node, source)?;
                (MemberKind::Field, property.name, property.java_type, Vec::new(), property.is_final, false)
            }
        };
        let extends = receiver_type_node(node).map(|receiver| extended_names(&model, node, &source[receiver.byte_range()], source));
        let is_common = extends.as_ref().is_some_and(|names| names[0] == ANY);
        let free = FreeMember {
            qualified_name: if package.is_empty() { name.clone() } else { format!("{package}.{name}") },
            member: TypeMember { name, kind, type_text: without_packages(&type_text), params, read_only, is_common, takes_lambda },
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
        Some((_, bound)) => bound.as_deref().unwrap_or(ANY).trim_end_matches('?').to_string(),
        None => receiver.to_string(),
    };
    let unknown: TypeArguments = parameters.into_iter().map(|(name, _)| (name, UNKNOWN.to_string())).collect();
    let extended = model.receiver(model.type_named("", &with_arguments(&written, &unknown)), MemberView::Outside);
    [extended.type_name].into_iter().chain(extended.library_names).collect()
}

/// Whether a value of `type_` is one of `extended`, which may leave some of its
/// arguments open: `List<Order>` is a `List<?>`.
fn is_one(type_: &str, extended: &str) -> bool {
    // One of them may be named without its package.
    let is_same = |one: &str, other: &str| {
        one == other || ((type_path(one) == one || type_path(other) == other) && type_path(one) == type_path(other))
    };
    if extended == UNKNOWN {
        return true;
    }
    // The arguments of a type may not be known: of `Box(order)` they are not
    // told, and of a library's type that is taken for another one.
    let (name, arguments) = name_and_arguments(type_).unwrap_or((type_, Vec::new()));
    let (extended_name, wanted) = name_and_arguments(extended).unwrap_or((extended, Vec::new()));
    let is_open = arguments.is_empty() && !holds_others(extended);
    let mut arguments = arguments.into_iter();
    is_same(name, extended_name)
        && (is_open || wanted.into_iter().all(|wanted| is_one(arguments.next().unwrap_or_default(), wanted)))
}

#[cfg(test)]
#[path = "free_members_test.rs"]
mod free_members_test;
