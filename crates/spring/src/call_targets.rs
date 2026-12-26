//! What a call may be of, told from what is written before its parenthesis:
//! a method of the type a chain leads to, of a type around, or what creates a
//! value.

use fg_extension::{CallTarget, MemberView, ReceiverType, split_name};
use tree_sitter::Tree;

use crate::code_model::{MAX_VALUES, Model, supertypes};
use crate::imports::import_aliases;
use crate::receiver_chain::{Link, callee_before, is_after_new, is_identifier_char};
use crate::type_names::starts_with_a_capital;
use crate::{JAVA, KOTLIN};

/// `Extension::call_targets`
pub fn call_targets(language_id: &str, tree: &Tree, source: &str, start: usize) -> Vec<CallTarget> {
    let mut targets = targets(language_id, tree, source, start).unwrap_or_default();
    let aliases = import_aliases(tree.root_node(), source, language_id);
    if let Some(model) = Model::of(language_id, tree, source).filter(|_| !aliases.is_empty()) {
        for target in &mut targets {
            target.owner = model.by_own_names(target.owner.clone());
            if let Some((path, _)) = aliases.iter().find(|(_, called)| *called == target.name) {
                target.name = split_name(path).1.to_string();
            }
        }
    }
    targets
}

fn targets(language_id: &str, tree: &Tree, source: &str, start: usize) -> Option<Vec<CallTarget>> {
    let model = Model::of(language_id, tree, source)?;
    let open = start.checked_sub(1).filter(|open| source.as_bytes().get(*open) == Some(&b'('))?;
    let links = callee_before(tree, source, open)?;
    let (callee, owners) = links.split_last()?;
    let first = links[0].start;
    if callee.name.is_empty() || callee.arguments.is_some() || is_in_annotation(source, first) {
        return None;
    }
    let name = callee.name;
    let around = model.types_around(open);
    let nearest = around.first().map(String::as_str).unwrap_or_default();
    let created = |type_name: String| CallTarget {
        name: name.to_string(),
        owner: ReceiverType { view: MemberView::Constructors, ..model.receiver(type_name, MemberView::Outside) },
        is_unqualified: false,
    };
    // With the type arguments it is written with.
    let path = || {
        let path: Vec<&str> = links.iter().map(|link| link.name).collect();
        let arguments = model.type_arguments_after(callee);
        model.type_named(nearest, &(path.join(".") + arguments))
    };
    let of_itself = || (!nearest.is_empty()).then(|| vec![created(nearest.to_string())]);
    match name {
        "this" if owners.is_empty() => return of_itself(),
        "super" if owners.is_empty() => {
            let superclass = supertypes(language_id, tree, source, nearest).into_iter().next()?;
            let owner = ReceiverType { view: MemberView::Constructors, ..superclass };
            return Some(vec![CallTarget { owner, ..created(String::new()) }]);
        }
        _ if owners.is_empty() && is_constant(tree, callee) => return of_itself(),
        _ if language_id == JAVA && is_after_new(source, first) => return Some(vec![created(path())]),
        _ => {}
    }
    let method = |owner: ReceiverType| CallTarget { owner, name: name.to_string(), is_unqualified: owners.is_empty() };
    let mut targets = Vec::new();
    // Kotlin calls a type to create one. A package may come before it.
    let is_path = owners.iter().all(|link| link.arguments.is_none() && !link.name.is_empty());
    let is_after_types = owners.iter().skip_while(|link| !starts_with_a_capital(link.name)).all(|link| starts_with_a_capital(link.name));
    if language_id == KOTLIN && starts_with_a_capital(name) && is_path && is_after_types {
        targets.push(created(path()));
    }
    if !owners.is_empty() {
        targets.extend(model.follow(owners, open, MAX_VALUES).map(method));
        return Some(targets);
    }
    let called = Link { arguments: Some(0), ..callee.clone() };
    let owners = model.owner_of(&called, open, MAX_VALUES).map(ReceiverType::each).unwrap_or_default();
    targets.extend(owners.into_iter().map(method));
    for type_name in around {
        if !targets.iter().any(|target| target.owner.type_name == type_name && target.owner.view == MemberView::Inside) {
            targets.push(method(model.receiver(type_name.clone(), MemberView::Inside)));
        }
        // Its companion's, and what it has of those above it.
        if language_id == KOTLIN {
            targets.push(method(model.receiver(type_name, MemberView::StaticInside)));
        }
    }
    Some(targets)
}

/// Whether the name at `start` is an annotation's: `@Column(`, and Kotlin's
/// `@field:Column(`. `this@Outer.` is none.
fn is_in_annotation(source: &str, start: usize) -> bool {
    let before = source[..start].strip_suffix(':').map_or(&source[..start], |before| before.trim_end_matches(is_identifier_char));
    before.strip_suffix('@').is_some_and(|before| !before.ends_with("this") && !before.ends_with("super"))
}

/// Whether `callee` is a constant of an enum, which its constructor creates.
fn is_constant(tree: &Tree, callee: &Link) -> bool {
    let name = tree.root_node().descendant_for_byte_range(callee.start, callee.start + callee.name.len());
    name.and_then(|name| name.parent()).is_some_and(|parent| matches!(parent.kind(), "enum_constant" | "enum_entry"))
}

/// `Extension::argument_name`
pub fn argument_name<'a>(language_id: &str, argument: &'a str) -> Option<&'a str> {
    let argument = argument.trim_start();
    let (name, after) = argument.split_at(argument.find(|c| !is_identifier_char(c))?);
    let after = after.trim_start().strip_prefix('=')?;
    (language_id == KOTLIN && !name.is_empty() && !after.starts_with('=')).then_some(name)
}

/// `Extension::parameter_text`
pub fn parameter_text(language_id: &str, type_text: &str, name: &str) -> Option<String> {
    match language_id {
        JAVA => Some(format!("{type_text} {name}").trim().to_string()),
        KOTLIN => {
            let (modifier, type_text) = type_text.strip_suffix("...").map_or(("", type_text), |one| ("vararg ", one));
            let joint = if name.is_empty() || type_text.is_empty() { "" } else { ": " };
            Some(format!("{modifier}{name}{joint}{type_text}"))
        }
        _ => None,
    }
}

#[cfg(test)]
#[path = "call_targets_test.rs"]
mod call_targets_test;
