//! Where in a Java or Kotlin file a name declared in another one may be
//! written, for the names completion offers with their import.

use std::path::Path;

use fg_extension::NameSite;
use tree_sitter::{Node, Tree};

use crate::declared_types::declared_types;
use crate::imports::{imported_paths, known_packages, package_of};
use crate::{JAVA, KOTLIN};

/// Whose text names nothing.
const NOT_CODE: &[&str] = &[
    "line_comment", "block_comment", "character_literal", "string_literal", "multiline_string_literal", "import",
    "import_declaration", "package_header", "package_declaration",
];

/// What values are written in, rather than declarations.
const JAVA_BODIES: &[&str] = &["block", "constructor_body", "lambda_expression", "argument_list", "variable_declarator", "switch_block"];
const KOTLIN_BODIES: &[&str] = &[
    "function_body", "lambda_literal", "value_arguments", "property_declaration", "getter", "setter", "anonymous_initializer", "block",
];

/// The bodies of types, in either language.
const TYPE_BODIES: &[&str] = &["class_body", "interface_body", "enum_body", "enum_class_body", "annotation_type_body"];

/// The keywords of Java that a type follows, and no value.
const JAVA_BEFORE_A_TYPE: &[&str] = &[
    "abstract", "extends", "final", "implements", "instanceof", "native", "new", "permits", "private", "protected", "public",
    "sealed", "static", "strictfp", "throws", "transient", "volatile",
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
    let types_only = names_a_type(language_id, tree, source, byte)?;

    let root = tree.root_node();
    let own = declared_types(language_id, Path::new(""), source).into_iter().map(|own| own.qualified_name);
    let imported = imported_paths(root, source, language_id).into_iter();
    // Of one under another name, that name is what is taken.
    let mut known: Vec<String> = imported.map(|path| path.split_once(" as ").map(|(_, name)| name.trim().to_string()).unwrap_or(path)).collect();
    known.extend(own);
    known.extend(known_packages(language_id).iter().map(|package| format!("{package}.*")));
    Some(NameSite { package: package_of(root, source).unwrap_or_default().to_string(), known, types_only })
}

/// Whether the word that starts at `byte` can only be the name of a type or, in
/// Java, may be one: nothing else is imported there. `None` where it names
/// nothing declared elsewhere.
fn names_a_type(language_id: &str, tree: &Tree, source: &str, byte: usize) -> Option<bool> {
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
    match language_id {
        JAVA => names_a_java_type(before, gap),
        _ => names_a_kotlin_type(tree, before, gap, byte),
    }
}

/// Whether the word that starts at `byte` may name a value or a function.
pub(crate) fn may_name_a_value(language_id: &str, tree: &Tree, source: &str, byte: usize) -> bool {
    let Some(types_only) = names_a_type(language_id, tree, source, byte) else { return false };
    let before = source[..byte].trim_end();
    let in_type_arguments = before.ends_with('<') && !before.ends_with(" <");
    let fits = match language_id {
        JAVA => !before.ends_with('@') && !in_type_arguments && !JAVA_BEFORE_A_TYPE.contains(&last_word(before)),
        _ => !types_only,
    };
    let bodies = if language_id == JAVA { JAVA_BODIES } else { KOTLIN_BODIES };
    let node = tree.root_node().descendant_for_byte_range(byte, byte);
    // What a variable is called, not what it is set to.
    let is_declared = |name: Node| {
        let declarator = name.parent().filter(|parent| parent.kind() == "variable_declarator");
        declarator.and_then(|declarator| declarator.child_by_field_name("name")) == Some(name)
    };
    let around = std::iter::successors(node.filter(|node| !is_declared(*node)), |node| node.parent());
    let nearest = around.map(|node| node.kind()).find(|kind| bodies.contains(kind) || TYPE_BODIES.contains(kind));
    fits && nearest.is_some_and(|kind| bodies.contains(&kind))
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
