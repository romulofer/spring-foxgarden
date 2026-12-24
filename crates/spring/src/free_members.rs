//! The functions and properties a Kotlin file declares outside of any type:
//! `fun Order.toDto()`, which every `Order` has where it is imported, and
//! `fun createOrder()`. Java has none.

use std::path::Path;

use fg_extension::{FreeMember, GivenValue, LambdaParameter, MemberKind, MemberStep, MemberView, ReceiverType, StepKind, TypeMember, Visibility, split_name};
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
use crate::type_names::{KOTLIN_TYPES, starts_with_a_capital, type_path};
use crate::type_parameters::{fill, type_parameters};
use crate::type_signature::{TypeArguments, without_packages};

/// The type every other one extends.
const ANY: &str = "Any";

/// One of them, and where it is declared.
pub(crate) struct Declared<'a> {
    pub node: Node<'a>,
    /// As its file writes it, empty when it does not.
    type_text: String,
    pub free: FreeMember,
}

/// Whether some line of `source` may start one. A declaration is taken to
/// start in the first column, so this can miss an indented one.
pub fn may_have_any(source: &str) -> bool {
    may_have_functions(source) || extends_in_an_object(source)
}

/// Whether `source` may declare an `object` with a function or a property that
/// extends a type.
fn extends_in_an_object(source: &str) -> bool {
    let is_object = |line: &str| !line.starts_with(char::is_whitespace) && line.split_whitespace().any(|word| word == "object");
    let extends = |line: &str| {
        let declared = ["fun ", "val ", "var "].iter().find_map(|keyword| line.split_once(keyword)).map(|(_, declared)| declared);
        declared.is_some_and(|declared| declared.split(['(', '=', ':']).next().is_some_and(|before| before.contains('.')))
    };
    source.lines().any(is_object) && source.lines().any(extends)
}

/// The same of what is declared outside of any type.
pub(crate) fn may_have_functions(source: &str) -> bool {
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
    if language_id == KOTLIN {
        // `import shop.Mapping.toLine`, of an `object`.
        let mut cursor = tree.root_node().walk();
        let objects = tree.root_node().named_children(&mut cursor).filter(|node| node.kind() == "object_declaration");
        let objects = objects.filter(|object| !has_private_modifier(*object, source)).filter_map(|object| KOTLIN_TYPES.name_of(object, source));
        members.extend(objects.flat_map(|name| member_extensions(language_id, tree, source, &name)));
    }
    members.iter_mut().filter(|_| is_script).for_each(|member| member.visibility = Visibility::File);
    members
}

/// The first of `types` that `member` extends, `Any` being the last of all.
pub fn extended_type(member: &FreeMember, types: &[String], up_from: &dyn Fn(&str) -> Vec<String>) -> Option<usize> {
    if member.extends.first().is_some_and(|name| name == ANY) {
        return types.len().checked_sub(1);
    }
    // Java's `List`, among the names of Kotlin's `MutableList`, does not tell.
    let itself = |name: &str| vec![name.to_string()];
    let up_from = if member.extends.first().is_some_and(|name| gives_only(name)) { up_from } else { &itself };
    types.iter().position(|type_| member.extends.iter().any(|extended| is_one(type_, extended, up_from)))
}

/// `Extension::extending_member`
pub fn extending_member(member: &FreeMember, types: &[String]) -> Option<TypeMember> {
    if member.type_parameters.is_empty() || member.receiver.is_empty() {
        return None;
    }
    let written = match member.type_parameters.contains(&member.receiver) {
        true => in_full(types)?,
        false => &types[extended_type(member, types, &|_| Vec::new())?],
    };
    let arguments = inferred_arguments::found_in(&member.type_parameters, &member.receiver, &in_kotlin(written));
    let mut filled = member.member.clone();
    fill(&mut filled, &arguments, KOTLIN);
    Some(filled)
}

/// The first of `types`, by its name in full where a library has it.
fn in_full(types: &[String]) -> Option<&String> {
    let first = types.first()?;
    let name = |written: &str| name_and_arguments(written).map_or(written, |(name, _)| name).to_string();
    let is_it = |known: &&String| type_path(&name(known)) != name(known) && type_path(&name(known)) == type_path(&name(first));
    Some(types.iter().find(is_it).unwrap_or(first))
}

/// The type that an extension's `written` names, without what is around it.
fn extended(written: &str) -> &str {
    written.trim_matches(['(', ')']).trim_end_matches('?').trim()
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
    declared.told(tree, source, declared.called(step, types, source))
}

/// `free_member_type`, for a `step` that is given the value the member extends
/// as Java gives it, before the others.
pub(crate) fn type_seen_from_java(tree: &Tree, source: &str, member: &FreeMember, step: &MemberStep) -> Option<ReceiverType> {
    declaration_of(KOTLIN, tree, source, member)?.told(tree, source, step.clone())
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
    let (within, _) = split_name(&member.qualified_name);
    let type_name = type_path(within);
    let declared = match starts_with_a_capital(&type_name) {
        true => declared_in(language_id, tree, source, &type_name, |_| true),
        false => declared(language_id, tree, source),
    };
    declared.into_iter().find(|declared| {
        let free = &declared.free;
        free.member == member.member && free.extends == member.extends
    })
}

impl Declared<'_> {
    /// The type it extends, as written.
    fn extended<'s>(&self, source: &'s str) -> Option<&'s str> {
        Some(extended(&source[receiver_type_node(self.node)?.byte_range()]))
    }

    /// What it takes and gives. What it extends is the first value it takes.
    pub fn signature(&self, source: &str) -> Signature {
        let extended = self.extended(source).map(|type_| (type_.to_string(), "this".to_string()));
        Signature {
            parameters: type_parameters(self.node, source),
            takes: extended.into_iter().chain(self.free.member.params.iter().cloned()).collect(),
            returns: self.type_text.clone(),
        }
    }

    /// The type of the call `called`, whose first value is what this extends.
    fn told(&self, tree: &Tree, source: &str, called: MemberStep) -> Option<ReceiverType> {
        let model = Model::of(KOTLIN, tree, source)?;
        let signature = self.signature(source);
        if let StepKind::LambdaParameter(parameter) = &called.kind {
            return model.taken("", &Vec::new(), inferred_arguments::taken(&[signature], &called, parameter)?, parameter);
        }
        if let StepKind::LambdaReceiver { function } = called.kind {
            return Some(model.receiver_taken("", &Vec::new(), inferred_arguments::receiver(&[signature], &called, function)?));
        }
        let value = match self.free.member.kind {
            MemberKind::Method => child_by_kind(self.node, "function_body").and_then(expression_after_equals),
            _ => property_value(self.node, source),
        };
        let type_text = &self.type_text;
        if !type_text.is_empty()
            && !signature.parameters.is_empty()
            && let Some(told) = inferred_arguments::returned(&[signature], &called)
        {
            return Some(model.receiver(model.type_named("", &told), MemberView::Outside));
        }
        if !type_text.is_empty() && !value.is_some_and(|value| is_told_by_creation(value, source, type_text)) {
            return Some(model.receiver(model.type_named("", type_text), MemberView::Outside));
        }
        model.value_type(value?, MAX_VALUES).map(|value| model.by_own_names(value))
    }

    /// `step` with the value it is called on, of `types`, as the first it is
    /// given.
    fn called(&self, step: &MemberStep, types: &[String], source: &str) -> MemberStep {
        let mut step = step.clone();
        let Some(extended) = self.extended(source) else { return step };
        let is_own = type_parameters(self.node, source).iter().any(|(name, _)| name == extended);
        // `T` is the type itself.
        let type_ = if is_own { in_full(types) } else { extended_type(&self.free, types, &|_| Vec::new()).and_then(|at| types.get(at)) };
        let type_ = type_.map(|type_name| ReceiverType {
            type_name: in_kotlin(type_name),
            source_name: String::new(),
            view: MemberView::Outside,
            in_this_file: false,
            library_names: Vec::new(),
            steps: Vec::new(),
            is_the_receivers: false,
            otherwise: None,
            excluded: Vec::new(),
        });
        step.given.insert(0, GivenValue { supertypes: Vec::new(), range: 0..0, is_function: false, name: None, type_ });
        step.arguments = Some(step.arguments.unwrap_or_default() + 1);
        match &mut step.kind {
            StepKind::LambdaParameter(LambdaParameter { function, .. }) | StepKind::LambdaReceiver { function } => *function += 1,
            _ => {}
        }
        step
    }
}

pub(crate) fn declared<'a>(language_id: &str, tree: &'a Tree, source: &str) -> Vec<Declared<'a>> {
    let Some(model) = Model::of(language_id, tree, source).filter(|_| language_id == KOTLIN) else {
        return Vec::new();
    };
    let root = tree.root_node();
    declared_by(&model, root, package_of(root, source).unwrap_or_default(), source, |_| true)
}

/// `Extension::member_extensions`
pub fn member_extensions(language_id: &str, tree: &Tree, source: &str, type_name: &str) -> Vec<FreeMember> {
    declared_in(language_id, tree, source, type_name, |node| receiver_type_node(node).is_some()).into_iter().map(|declared| declared.free).collect()
}

/// What the body of `type_name` declares, each named after the type: those that
/// `is_wanted`, as the others need not be read then.
pub(crate) fn declared_in<'a>(language_id: &str, tree: &'a Tree, source: &str, type_name: &str, is_wanted: impl Fn(Node) -> bool) -> Vec<Declared<'a>> {
    let Some(model) = Model::of(language_id, tree, source).filter(|_| language_id == KOTLIN) else {
        return Vec::new();
    };
    let type_name = name_and_arguments(type_name).map_or(type_name, |(name, _)| name);
    let body = KOTLIN_TYPES.find(tree, source, type_name).and_then(|type_node| {
        child_by_kind(type_node, "class_body").or_else(|| child_by_kind(type_node, "enum_class_body"))
    });
    let package = package_of(tree.root_node(), source).map(|package| format!("{package}.")).unwrap_or_default();
    body.map(|body| declared_by(&model, body, &format!("{package}{}", type_path(type_name)), source, is_wanted)).unwrap_or_default()
}

/// What stands right in `scope`, a file or the body of a type called `within`.
fn declared_by<'a>(model: &Model, scope: Node<'a>, within: &str, source: &str, is_wanted: impl Fn(Node) -> bool) -> Vec<Declared<'a>> {
    let mut cursor = scope.walk();
    let declarations = scope.named_children(&mut cursor);
    // A file is gone through for each name, and many extend the same type.
    let mut known: Vec<(&str, Vec<String>)> = Vec::new();
    let mut names_of = |node: Node, receiver: Node| {
        let written = &source[receiver.byte_range()];
        if !type_parameters(node, source).is_empty() {
            return extended_names(model, node, written, source);
        }
        if let Some((_, names)) = known.iter().find(|(name, _)| *name == written) {
            return names.clone();
        }
        let names = extended_names(model, node, written, source);
        known.push((written, names.clone()));
        names
    };
    declarations.filter(|node| is_wanted(*node)).filter_map(|node| {
        let (kind, name, type_text, params, read_only, lambda) = match kotlin_function_signature(node, source, true) {
            Some(function) => (MemberKind::Method, function.name, function.return_type, function.params, false, function.lambda),
            None => {
                let property = kotlin_member_property(node, source)?;
                (MemberKind::Field, property.name, property.java_type, Vec::new(), property.is_final, None)
            }
        };
        let extends = receiver_type_node(node).map(|receiver| names_of(node, receiver));
        let is_common = extends.as_ref().is_some_and(|names| names[0] == ANY);
        let free = FreeMember {
            qualified_name: if within.is_empty() { name.clone() } else { format!("{within}.{name}") },
            member: TypeMember { name, kind, type_text: without_packages(&type_text), params, read_only, is_common, lambda },
            receiver: receiver_type_node(node).map(|receiver| extended(&source[receiver.byte_range()]).to_string()).unwrap_or_default(),
            type_parameters: type_parameters(node, source).into_iter().map(|(name, _)| name).collect(),
            extends: extends.unwrap_or_default(),
            visibility: if has_private_modifier(node, source) { Visibility::File } else { Visibility::Everywhere },
            holder: None,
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
/// arguments open: `List<Order>` is a `List<?>`. What it holds may be told by
/// the types `up_from` that.
fn is_one(type_: &str, extended: &str, up_from: &dyn Fn(&str) -> Vec<String>) -> bool {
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
    let is_held = |held: &str, wanted: &str| {
        let is_any_of_its = || gives_only(extended_name) && !held.is_empty() && up_from(held).iter().any(|type_| is_one(type_, wanted, &|_| Vec::new()));
        is_one(held, wanted, up_from) || is_any_of_its()
    };
    is_same(name, extended_name) && (is_open || wanted.into_iter().all(|wanted| is_held(arguments.next().unwrap_or_default(), wanted)))
}

/// Whether a value of `type_name` that holds an `Order` is one that holds an
/// `Entity` too: Kotlin's types that take none.
fn gives_only(type_name: &str) -> bool {
    const GIVING: &[&str] = &[
        "Collection", "Deferred", "Flow", "IndexedValue", "Iterable", "Iterator", "Lazy", "List", "ListIterator", "Map", "Pair", "Result",
        "Sequence", "Set", "SharedFlow", "StateFlow", "Triple",
    ];
    let name = type_name.split('<').next().unwrap_or(type_name);
    GIVING.contains(&type_path(name).as_str())
}

#[cfg(test)]
#[path = "free_members_test.rs"]
mod free_members_test;
