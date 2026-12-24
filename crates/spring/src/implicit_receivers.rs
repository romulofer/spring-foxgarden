//! What a word written alone in Java or Kotlin may be a member of, for the
//! completion that lists those members: `csrf` in Kotlin's `http { csrf { } }`,
//! an inherited method in the class around.

use fg_extension::ReceiverType;
use tree_sitter::Tree;

use crate::KOTLIN;
use crate::code_model::Model;
use crate::name_site::may_name_a_value;

/// `Extension::implicit_receivers`
pub fn implicit_receivers(language_id: &str, tree: &Tree, source: &str, byte: usize) -> Vec<ReceiverType> {
    if !may_name_a_value(language_id, tree, source, byte) {
        return Vec::new();
    }
    all_around(language_id, tree, source, byte)
}

/// `Extension::receivers_around`: Java has no functions that extend a type.
pub fn receivers_around(language_id: &str, tree: &Tree, source: &str, byte: usize) -> Vec<ReceiverType> {
    if language_id == KOTLIN { all_around(language_id, tree, source, byte) } else { Vec::new() }
}

fn all_around(language_id: &str, tree: &Tree, source: &str, byte: usize) -> Vec<ReceiverType> {
    let Some(model) = Model::of(language_id, tree, source) else { return Vec::new() };
    model.implicit_receivers(byte).into_iter().map(|receiver| model.by_own_names(receiver)).collect()
}

#[cfg(test)]
#[path = "implicit_receivers_test.rs"]
mod implicit_receivers_test;
