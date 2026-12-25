//! What the editor has to know of the Java and Kotlin grammars.

use fg_extension::{CommentTokens, LanguageContribution, LanguageId, NodeKinds};

/// Java's node vocabulary. Declarations for sticky scroll, bodies and block
/// comments for folding, `import_declaration` for folding an import block as
/// a unit — every name taken from `tree-sitter-java`'s own parse output.
pub(super) fn java_node_kinds() -> NodeKinds {
    NodeKinds {
        scopes: names(&[
            "class_declaration",
            "interface_declaration",
            "enum_declaration",
            "record_declaration",
            "annotation_type_declaration",
            "method_declaration",
            "constructor_declaration",
        ]),
        foldable: names(&[
            "class_body",
            "interface_body",
            "enum_body",
            "annotation_type_body",
            "constructor_body",
            "block", // method and control-flow bodies
            "block_comment",
        ]),
        import: Some("import_declaration".to_string()),
    }
}

/// Kotlin's, verified against `tree-sitter-kotlin-ng` 1.1.0's real parse
/// output rather than assumed from the Java grammar: `class_body` covers
/// class/interface/object bodies alike (interface and object declarations
/// reuse `class_declaration`/`class_body`, distinguished only by keyword),
/// `enum_class_body` is the one exception with its own kind, `block` is
/// method *and* control-flow bodies alike (a `function_body` node wraps a
/// `block` at the exact same span, so folding `block` covers both without a
/// second redundant entry), and `block_comment` covers regular comments and
/// KDoc alike.
///
/// No scopes yet: sticky scroll's Kotlin vocabulary still has to be derived
/// from the grammar's own `node-types.json` the same way these were, and a
/// guess copied from Java would pin the wrong lines.
pub(super) fn kotlin_node_kinds() -> NodeKinds {
    NodeKinds {
        scopes: Vec::new(),
        foldable: names(&["class_body", "enum_class_body", "block", "block_comment"]),
        import: Some("import".to_string()),
    }
}

pub(super) fn names(kinds: &[&str]) -> Vec<String> {
    kinds.iter().map(|k| (*k).to_string()).collect()
}

pub(super) fn language(id: &str, display_name: &str, extension: &str) -> LanguageContribution {
    LanguageContribution {
        id: LanguageId::from(id),
        display_name: display_name.to_string(),
        file_extensions: vec![extension.to_string()],
        filename_patterns: Vec::new(),
        // Java and Kotlin alike.
        comments: CommentTokens::c_style(),
    }
}
