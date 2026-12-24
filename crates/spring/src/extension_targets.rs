//! What a word of a Kotlin file may name of the functions and properties that
//! extend a type, told from what it is written after: `findByIdOrNull` in
//! `orders.findByIdOrNull(id)`; and the functions an operator or `by` stands
//! for. For the imports of those the file lacks.

use fg_extension::{CallTarget, MemberView, ReceiverType};
use tree_sitter::{Node, Tree};

use crate::KOTLIN;
use crate::code_model::{MAX_VALUES, Model};
use crate::identifier_type::declared_kotlin;
use crate::name_site::may_name_a_value;
use crate::type_names::starts_with_a_capital;

/// `Extension::extension_targets`
pub fn extension_targets(language_id: &str, tree: &Tree, source: &str, byte: usize) -> Vec<Vec<CallTarget>> {
    let word = tree.root_node().descendant_for_byte_range(byte, byte + 1);
    let (Some(word), Some(model), KOTLIN) = (word, Model::of(language_id, tree, source), language_id) else { return Vec::new() };
    if word.kind() != "identifier" {
        return of_operator(word, source, &model);
    }
    let name = &source[word.byte_range()];
    let value_type = |value: Node| model.value_type(value, MAX_VALUES).map(|value| model.by_own_names(value));

    let (owners, called) = match called_on(word) {
        // `Order::toDto` is of an order, not of the type.
        Some((value, "::")) if starts_with_a_capital(&source[value.byte_range()]) => {
            let owner = value_type(value).map(|owner| ReceiverType { view: MemberView::Outside, ..owner });
            (Vec::from_iter(owner), None)
        }
        Some((value, _)) => (Vec::from_iter(value_type(value)), word.parent()),
        None if may_name_a_value(language_id, tree, source, byte) => {
            let is_value = declared_kotlin(tree, source, byte, name).is_some();
            (model.implicit_receivers(byte).into_iter().map(|receiver| model.by_own_names(receiver)).collect(), is_value.then_some(word))
        }
        None => (Vec::new(), None),
    };
    let target = |name: &str, owner: ReceiverType| CallTarget { owner, name: name.to_string(), is_unqualified: false };
    let of_name = owners.into_iter().map(|owner| target(name, owner));
    // `http { }` calls the `invoke` of a value of that name.
    let invoked = called.filter(|value| is_called(*value)).and_then(value_type).map(|owner| target("invoke", owner));
    vec![of_name.chain(invoked).collect()]
}

/// The functions that the operator or keyword `word` stands for, each with the
/// value it is called on.
fn of_operator(word: Node, source: &str, model: &Model) -> Vec<Vec<CallTarget>> {
    let Some((value, names)) = called_by_operator(word, source) else { return Vec::new() };
    let Some(owner) = model.value_type(value, MAX_VALUES).map(|value| model.by_own_names(value)) else { return Vec::new() };
    let target = |name: &&str| CallTarget { owner: owner.clone(), name: name.to_string(), is_unqualified: false };
    names.iter().map(|alternatives| alternatives.iter().map(target).collect()).collect()
}

/// The value that `word` calls something on, and the names of all that it needs
/// there, each with those that may stand in for it.
fn called_by_operator<'t>(word: Node<'t>, source: &str) -> Option<(Node<'t>, &'static [&'static [&'static str]])> {
    let around = word.parent()?;
    let first = around.named_child(0)?;
    let last = around.named_child(around.named_child_count().checked_sub(1)? as u32)?;
    let names: &[&[&str]] = match (around.kind(), word.kind()) {
        ("binary_expression", "+") => &[&["plus"]],
        ("binary_expression", "-") => &[&["minus"]],
        ("binary_expression", "*") => &[&["times"]],
        ("binary_expression", "/") => &[&["div"]],
        ("binary_expression", "%") => &[&["rem"]],
        ("binary_expression", "<" | ">" | "<=" | ">=") => &[&["compareTo"]],
        // `a += b` is `a = a + b` as well.
        ("assignment", "+=") => &[&["plusAssign", "plus"]],
        ("assignment", "-=") => &[&["minusAssign", "minus"]],
        ("assignment", "*=") => &[&["timesAssign", "times"]],
        ("assignment", "/=") => &[&["divAssign", "div"]],
        ("assignment", "%=") => &[&["remAssign", "rem"]],
        ("range_expression", "..") => &[&["rangeTo"]],
        ("range_expression", "..<") => &[&["rangeUntil"]],
        ("in_expression", "in" | "!in") => return Some((last, &[&["contains"]])),
        ("for_statement", "in") => return Some((word.next_named_sibling()?, &[&["iterator"]])),
        ("unary_expression", "-") => &[&["unaryMinus"]],
        ("unary_expression", "+") => &[&["unaryPlus"]],
        ("unary_expression", "!") => &[&["not"]],
        ("unary_expression", "++") => &[&["inc"]],
        ("unary_expression", "--") => &[&["dec"]],
        ("index_expression", "[" | "]") => {
            let assignment = around.parent().filter(|parent| parent.kind() == "assignment" && parent.named_child(0) == Some(around));
            match assignment.and_then(|assignment| assignment.child(1)).map(|sign| sign.kind()) {
                Some("=") => &[&["set"]],
                Some(_) => &[&["get"], &["set"]],
                None => &[&["get"]],
            }
        }
        ("property_delegate", "by") => {
            let property = around.parent()?;
            let is_var = property.children(&mut property.walk()).any(|child| source[child.byte_range()] == *"var");
            if is_var { &[&["getValue"], &["setValue"]] } else { &[&["getValue"]] }
        }
        _ => return None,
    };
    Some((first, names))
}

/// The value that `word` is called on, and what stands between them, nothing
/// for an infix function: `a shouldBe b`.
fn called_on<'t>(word: Node<'t>) -> Option<(Node<'t>, &'static str)> {
    let parent = word.parent()?;
    let value = parent.child(0).filter(|value| *value != word)?;
    match parent.kind() {
        "navigation_expression" => Some((value, if word.prev_sibling()?.kind() == "::" { "::" } else { "." })),
        "callable_reference" => Some((value, "::")),
        "infix_expression" if parent.named_child(1) == Some(word) => Some((value, "")),
        _ => None,
    }
}

fn is_called(value: Node) -> bool {
    value.parent().is_some_and(|parent| parent.kind() == "call_expression" && parent.child(0) == Some(value))
}

#[cfg(test)]
#[path = "extension_targets_test.rs"]
mod extension_targets_test;
