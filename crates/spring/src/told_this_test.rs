//! What the tests share to look through `StepKind::This`.

use fg_extension::{ReceiverType, StepKind};
use tree_sitter::Tree;

use crate::code_model::this_in_function;

/// What `found` may be, with what its lambda's function says of `this` in place
/// of the step that asks for it. One that says nothing is left out.
pub(crate) fn with_this_told(language_id: &str, tree: &Tree, source: &str, found: ReceiverType) -> Vec<ReceiverType> {
    let told = |mut found: ReceiverType| {
        let Some(StepKind::This { at }) = found.steps.first().map(|step| step.kind.clone()) else {
            return vec![found];
        };
        found.steps.remove(0);
        let mut this = this_in_function(language_id, tree, source, at).map(ReceiverType::each).unwrap_or_default();
        this.iter_mut().for_each(|this| this.steps.extend_from_slice(&found.steps));
        this.into_iter().flat_map(|this| with_this_told(language_id, tree, source, this)).collect()
    };
    found.each().into_iter().flat_map(told).collect()
}
