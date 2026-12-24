//! What a word written alone in Java or Kotlin may be a member of, for the
//! completion that lists those members: `csrf` in Kotlin's `http { csrf { } }`,
//! an inherited method in the class around.

use fg_extension::ReceiverType;
use tree_sitter::Tree;

use crate::code_model::Model;
use crate::name_site::may_name_a_value;

/// `Extension::implicit_receivers`
pub fn implicit_receivers(language_id: &str, tree: &Tree, source: &str, byte: usize) -> Vec<ReceiverType> {
    let model = Model::of(language_id, tree, source).filter(|_| may_name_a_value(language_id, tree, source, byte));
    model.map(|model| model.implicit_receivers(byte)).unwrap_or_default()
}

#[cfg(test)]
#[path = "implicit_receivers_test.rs"]
mod implicit_receivers_test;
