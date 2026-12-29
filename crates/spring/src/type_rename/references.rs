//! Where a file refers to a type.

use std::ops::Range;

use fg_extension::SaveEdit;
use tree_sitter::Node;

use super::names::uncapitalized;
use super::replaced;
use super::source::{Source, around, declared_name, enclosing_type, first_name, whole_words};
use super::variables::imported_uses;

/// A type and its new name.
pub(super) struct Target {
    package: String,
    pub old: String,
    pub new: String,
    /// The packages with another type of the old name.
    others: Vec<String>,
}

impl Target {
    pub fn new(package: &str, old: &str, new: &str, sources: &[Source]) -> Self {
        let others = sources.iter().filter(|source| source.package != package && source.declares(&source.package, old));
        Self { package: package.to_string(), old: old.to_string(), new: new.to_string(), others: others.map(|source| source.package.clone()).collect() }
    }

    /// `name` with the package.
    pub fn qualified(&self, name: &str) -> String {
        if self.package.is_empty() { name.to_string() } else { format!("{}.{name}", self.package) }
    }

    /// Whether the name alone means it in `source`.
    pub fn is_seen_in(&self, source: &Source) -> bool {
        if source.declares(&self.package, &self.old) {
            return true;
        }
        if source.is_alias(&self.old) || source.declares_inside(&self.old) {
            return false;
        }
        if let Some(path) = source.import_of(&self.old) {
            return path == self.qualified(&self.old);
        }
        source.package == self.package || (!self.others.contains(&source.package) && source.whole_imports().any(|package| package == self.package))
    }
}

/// The names in `source` that stand for `target`.
pub(super) fn of(source: &Source, target: &Target) -> Vec<Range<usize>> {
    let mut found = Vec::new();
    if !source.text.contains(&target.old) {
        return found;
    }
    let is_seen = target.is_seen_in(source);
    source.each_name(|node, name| {
        if name != target.old || !may_be_a_type(source, node) {
            return;
        }
        let is_it = if source.is_member(node) {
            source.qualifier(node).is_some_and(|package| package == target.package)
        } else {
            is_seen
        };
        if is_it {
            found.push(node.byte_range());
        }
    });
    found
}

/// Whether `node`, by its place, can name a type declared outside of others.
pub(super) fn may_be_a_type(source: &Source, node: Node) -> bool {
    let Some(parent) = node.parent() else { return false };
    let is_named = parent.child_by_field_name("name") == Some(node);
    let is_first = parent.named_child(0) == Some(node);
    match parent.kind() {
        kind if super::source::TYPE_DECLARATIONS.contains(&kind) => {
            declared_name(parent) != Some(node) || source.text_of(node) == outermost_name(source, parent)
        }
        // They have the name of the type they are in.
        "constructor_declaration" | "compact_constructor_declaration" => {
            !is_named || enclosing_type(parent).is_some_and(|around| source.text_of(node) == outermost_name(source, around))
        }
        "variable_declarator" | "formal_parameter" | "method_declaration" | "method_invocation" | "enum_constant" | "catch_formal_parameter"
        | "resource" | "enhanced_for_statement" | "instanceof_expression" | "function_declaration" | "annotation_type_element_declaration" => !is_named,
        // The first name is what is declared, one behind it a value.
        "class_parameter" | "variable_declaration" | "parameter" => first_name(parent) != Some(node),
        "catch_block" | "enum_entry" | "type_parameter" | "lambda_expression" | "inferred_parameters" | "import" | "labeled_statement"
        | "break_statement" | "continue_statement" => false,
        "type_pattern" | "record_pattern_component" => is_first,
        "element_value_pair" => parent.child_by_field_name("key") != Some(node),
        "value_argument" => !is_argument_name(source.text, node),
        "switch_label" | "package_declaration" | "package_header" => false,
        "scoped_identifier" | "qualified_identifier" => {
            !around(parent).any(|node| matches!(node.kind(), "package_declaration" | "package_header"))
        }
        _ => true,
    }
}

/// Whether `node` is the `id` of Kotlin's `Order(id = 1)`.
pub(super) fn is_argument_name(text: &str, node: Node) -> bool {
    let after = text[node.end_byte()..].trim_start();
    node.parent().is_some_and(|parent| parent.kind() == "value_argument") && after.starts_with('=') && !after.starts_with("==")
}

/// The name `declaration` has if it is in no other type, else nothing's.
fn outermost_name<'a>(source: &Source<'a>, declaration: Node) -> &'a str {
    if enclosing_type(declaration).is_some() {
        return "";
    }
    declared_name(declaration).map_or("", |name| source.text_of(name))
}

/// The `order` of each `QOrder.order`, where `metamodel` has the `QOrder`s, and
/// those of a file that imports it.
pub(super) fn metamodel_fields(source: &Source, metamodel: &[Range<usize>], old: &str, new: &str) -> Vec<SaveEdit> {
    let field = uncapitalized(old);
    let is_field = |range: &Range<usize>| {
        let rest = source.text[range.end..].strip_prefix('.').unwrap_or_default();
        whole_words(rest, &field).next().is_some_and(|found| found.start == 0)
    };
    let mut found: Vec<Range<usize>> = metamodel.iter().filter(|range| is_field(range)).map(|range| range.end + 1..range.end + 1 + field.len()).collect();
    if found.iter().any(|range| source.is_in_import(range.start)) {
        found.extend(imported_uses(source, &field));
    }
    found.into_iter().map(|range| replaced(range, &uncapitalized(new))).collect()
}
