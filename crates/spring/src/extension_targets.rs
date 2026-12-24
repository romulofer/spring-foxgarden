//! What a word of a Kotlin file may name of the functions and properties that
//! extend a type, told from what it is written after: `findByIdOrNull` in
//! `orders.findByIdOrNull(id)`. For the imports of those the file lacks.

use fg_extension::{CallTarget, MemberView, ReceiverType};
use tree_sitter::{Node, Tree};

use crate::KOTLIN;
use crate::code_model::{MAX_VALUES, Model};
use crate::identifier_type::declared_kotlin;
use crate::name_site::may_name_a_value;
use crate::type_names::starts_with_a_capital;

/// `Extension::extension_targets`
pub fn extension_targets(language_id: &str, tree: &Tree, source: &str, byte: usize) -> Vec<CallTarget> {
    let word = tree.root_node().descendant_for_byte_range(byte, byte + 1).filter(|word| word.kind() == "identifier");
    let (Some(word), Some(model), KOTLIN) = (word, Model::of(language_id, tree, source), language_id) else { return Vec::new() };
    let name = &source[word.byte_range()];
    let value_type = |value: Node| model.value_type(value, MAX_VALUES);

    let (owners, called) = match called_on(word) {
        // `Order::toDto` is of an order, not of the type.
        Some((value, "::")) if starts_with_a_capital(&source[value.byte_range()]) => {
            let owner = value_type(value).map(|owner| ReceiverType { view: MemberView::Outside, ..owner });
            (Vec::from_iter(owner), None)
        }
        Some((value, _)) => (Vec::from_iter(value_type(value)), word.parent()),
        None if may_name_a_value(language_id, tree, source, byte) => {
            let is_value = declared_kotlin(tree, source, byte, name).is_some();
            (model.implicit_receivers(byte), is_value.then_some(word))
        }
        None => (Vec::new(), None),
    };
    let target = |name: &str, owner: ReceiverType| CallTarget { owner, name: name.to_string(), is_unqualified: false };
    let of_name = owners.into_iter().map(|owner| target(name, owner));
    // `http { }` calls the `invoke` of a value of that name.
    let invoked = called.filter(|value| is_called(*value)).and_then(value_type).map(|owner| target("invoke", owner));
    of_name.chain(invoked).collect()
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
