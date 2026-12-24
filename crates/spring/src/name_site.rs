//! Where in a Java or Kotlin file a name declared in another one may be
//! written, for the names completion offers with their import.

use std::path::Path;

use fg_extension::NameSite;
use tree_sitter::Tree;

use crate::declared_types::declared_types;
use crate::imports::{imported_paths, known_packages, package_of};
use crate::{JAVA, KOTLIN};

/// Whose text names nothing.
const NOT_CODE: &[&str] = &[
    "line_comment", "block_comment", "character_literal", "string_literal", "multiline_string_literal", "import",
    "import_declaration", "package_header", "package_declaration",
];

/// After these a Java file names what it declares.
pub(crate) const JAVA_DECLARING: &[&str] = &["class", "interface", "enum", "record", "package", "import"];
pub(crate) const KOTLIN_DECLARING: &[&str] = &["class", "interface", "object", "typealias", "val", "var", "package", "import"];

/// The words of Java that a type or a value may follow. After any other word
/// comes the name of what has that type.
pub(crate) const JAVA_KEYWORDS: &[&str] = &[
    "abstract", "assert", "case", "default", "do", "else", "extends", "final", "implements", "instanceof", "native", "new",
    "non-sealed", "permits", "private", "protected", "public", "return", "sealed", "static", "strictfp", "super",
    "synchronized", "throw", "throws", "transient", "volatile", "when", "yield",
];

pub fn name_site(language_id: &str, tree: &Tree, source: &str, byte: usize) -> Option<NameSite> {
    if !matches!(language_id, JAVA | KOTLIN) || !is_code(tree, byte) {
        return None;
    }
    let before = source[..byte].trim_end();
    let gap = &source[before.len()..byte];
    // An unfinished statement is no node of its kind yet.
    let line = source[source[..byte].rfind('\n').map_or(0, |at| at + 1)..byte].trim_start();
    let is_member = before.ends_with('.') && !before.ends_with("..") || before.ends_with("::");
    if is_member || line.starts_with("import ") || line.starts_with("package ") {
        return None;
    }
    let types_only = match language_id {
        JAVA => names_a_java_type(before, gap)?,
        _ => names_a_kotlin_type(tree, before, gap, byte)?,
    };

    let root = tree.root_node();
    let own = declared_types(language_id, Path::new(""), source).into_iter().map(|own| own.qualified_name);
    let mut known = imported_paths(root, source, language_id);
    known.extend(own);
    known.extend(known_packages(language_id).iter().map(|package| format!("{package}.*")));
    Some(NameSite { package: package_of(root, source).unwrap_or_default().to_string(), known, types_only })
}

pub(crate) fn is_code(tree: &Tree, byte: usize) -> bool {
    let mut node = tree.root_node().descendant_for_byte_range(byte, byte);
    while let Some(at) = node {
        if matches!(at.kind(), "interpolation" | "string_interpolation") {
            return true;
        }
        if NOT_CODE.contains(&at.kind()) {
            return false;
        }
        node = at.parent();
    }
    true
}

/// Whether only a type fits after `before` and the blanks `gap`, `None` where a
/// new name does.
fn names_a_java_type(before: &str, gap: &str) -> Option<bool> {
    let word = last_word(before);
    // What is on the line above is an annotation or was left unfinished.
    let declares = if word.is_empty() {
        // `List<Order> orders` and `Order[] orders`, not `a > b`.
        let is_type = before.ends_with(']') || (before.ends_with('>') && !before.ends_with([' ', '-']) && !before.ends_with("->"));
        is_type && !before.ends_with(" >")
    } else {
        let is_annotation = before[..before.len() - word.len()].ends_with('@');
        JAVA_DECLARING.contains(&word) || !(is_annotation || word.starts_with(|c: char| c.is_ascii_digit()) || JAVA_KEYWORDS.contains(&word))
    };
    // Java has no functions to offer.
    (!declares || gap.is_empty() || gap.contains('\n')).then_some(true)
}

fn names_a_kotlin_type(tree: &Tree, before: &str, gap: &str, byte: usize) -> Option<bool> {
    let word = last_word(before);
    if KOTLIN_DECLARING.contains(&word) || is_kotlin_parameter(tree, before, byte) {
        return None;
    }
    // `a < b` has a blank before it, `List<Order>` has none.
    let in_type_arguments = before.ends_with('<') && !before.ends_with(" <") && gap.is_empty();
    let after_word = matches!(word, "is" | "as" | "fun") || before.ends_with(" as?");
    Some(before.ends_with([':', '@']) || in_type_arguments || after_word)
}

/// Whether what starts at `byte`, after `before`, is a parameter being declared.
pub(crate) fn is_kotlin_parameter(tree: &Tree, before: &str, byte: usize) -> bool {
    if !before.ends_with(['(', ',']) {
        return false;
    }
    let mut node = tree.root_node().descendant_for_byte_range(byte, byte);
    while let Some(at) = node {
        match at.kind() {
            "function_value_parameters" | "class_parameters" => return true,
            // A default value.
            "value_arguments" | "function_body" | "class_body" => return false,
            _ => node = at.parent(),
        }
    }
    false
}

pub(crate) fn last_word(before: &str) -> &str {
    &before[before.trim_end_matches(|c: char| c.is_alphanumeric() || c == '_').len()..]
}

#[cfg(test)]
#[path = "name_site_test.rs"]
mod name_site_test;
