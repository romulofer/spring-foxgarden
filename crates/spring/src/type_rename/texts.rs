//! Where a type is named outside of the code: in comments, in strings, and in
//! the files that configure the project.

use std::ops::Range;

use fg_extension::{SaveEdit, Walk, walk_tree};
use tree_sitter::Node;

use super::names::is_of_several_words;
use super::references::Target;
use super::source::{Source, annotation_name, annotations, around, called_name, is_name_part, whole_words};
use super::{replaced, source};
use crate::beans::{STEREOTYPES, bean_name};

/// What comes before a type in the comment of a declaration.
const LINKING: &[&str] = &["@link", "@linkplain", "@see", "@throws", "@exception"];
/// What comes before an entity in a query.
const BEFORE_AN_ENTITY: &[&str] = &["from", "join", "update", "into", "as"];
/// The annotations with the names of beans.
const NAMING_BEANS: &[&str] = &["Qualifier", "Named", "Resource", "DependsOn"];

/// Those in the comments and strings of `source`; the first of `targets` is the
/// type, the others are made of it.
pub(super) fn in_source(source: &Source, targets: &[Target], declaring: &[&Source]) -> Vec<SaveEdit> {
    let target = &targets[0];
    let is_seen = target.is_seen_in(source);
    let is_entity = declaring.iter().any(|source| annotated(source, &target.old, |name| name == "Entity"));
    let is_bean = declaring.iter().any(|source| annotated(source, &target.old, |name| STEREOTYPES.contains(&name)));
    let bean = is_bean.then(|| (bean_name(&target.old), bean_name(&target.new)));
    let mut edits = Vec::new();
    walk_tree(source.tree.root_node(), |node, _| {
        let text = source.text_of(node);
        let from = node.start_byte();
        let mut add = |found: Vec<SaveEdit>| edits.extend(found.into_iter().map(|edit| SaveEdit { start: from + edit.start, end: from + edit.end, ..edit }));
        match node.kind() {
            "line_comment" | "block_comment" => {
                add(qualified_names(text, targets));
                if is_seen {
                    add(in_comment(text, &target.old).map(|range| replaced(range, &target.new)).collect());
                }
            }
            "string_fragment" | "multiline_string_fragment" | "string_content" => {
                add(qualified_names(text, targets));
                if is_entity && is_query(node, source) {
                    add(entities(text, &target.old).map(|range| replaced(range, &target.new)).collect());
                }
                if let Some((old, new)) = &bean {
                    add(beans(node, source, old).into_iter().map(|range| replaced(range, new)).collect());
                }
            }
            _ => {}
        }
        Walk::Descend
    });
    edits
}

/// Where `text` names one of `targets` with its package.
pub(super) fn qualified_names(text: &str, targets: &[Target]) -> Vec<SaveEdit> {
    let of_target = |target: &Target| {
        let name = target.qualified(&target.old);
        // Alone, a name of the default package may be anything.
        let is_known = name.contains('.');
        let found = text.match_indices(&name).filter(|(start, _)| {
            let (before, after) = (&text[..*start], &text[start + name.len()..]);
            is_known && !before.ends_with(|c| is_name_part(c) || c == '.') && !after.starts_with(|c: char| c.is_alphanumeric() || c == '_')
        });
        let ends = found.map(|(start, _)| start + name.len());
        ends.map(|end| replaced(end - target.old.len()..end, &target.new)).collect::<Vec<_>>()
    };
    targets.iter().flat_map(of_target).collect()
}

/// The `name`s of a comment that mean the type. An ordinary word does so only
/// where it is a link.
fn in_comment<'t>(text: &'t str, name: &'t str) -> impl Iterator<Item = Range<usize>> + 't {
    let is_sure = is_of_several_words(name);
    whole_words(text, name).filter(move |range| {
        let before = &text[..range.start];
        let is_link = before.ends_with('[') || before.split_whitespace().next_back().is_some_and(|word| LINKING.contains(&word.trim_start_matches('{')));
        !before.ends_with('.') && (is_sure || is_link)
    })
}

/// Whether the string is one of JPQL.
fn is_query(string: Node, source: &Source) -> bool {
    let Some(holder) = holder(string) else { return false };
    let text = source.text_of(holder);
    match called_name(holder, source.text) {
        Some(called) => called == "createQuery",
        None => {
            let is_native = text.split("nativeQuery").nth(1).is_some_and(|rest| rest.trim_start_matches([' ', '=']).starts_with("true"));
            matches!(annotation_name(text), "Query" | "NamedQuery" | "NamedQueries") && !is_native
        }
    }
}

fn entities<'t>(query: &'t str, name: &'t str) -> impl Iterator<Item = Range<usize>> + 't {
    whole_words(query, name).filter(|range| {
        let before = query[..range.start].trim_end();
        let word = before.rsplit(|c: char| !is_name_part(c)).next().unwrap_or_default().to_lowercase();
        before.ends_with(',') || (before.len() < range.start && BEFORE_AN_ENTITY.contains(&word.as_str()))
    })
}

/// Where the string names the bean `name`.
fn beans(string: Node, source: &Source, name: &str) -> Vec<Range<usize>> {
    let text = source.text_of(string);
    let Some(holder) = holder(string) else { return Vec::new() };
    let called = called_name(holder, source.text);
    let is_name = called.map_or_else(|| NAMING_BEANS.contains(&annotation_name(source.text_of(holder))), |called| called == "getBean");
    if text == name {
        return is_name.then_some(0..text.len()).into_iter().collect();
    }
    // `@orders.canRead(#id)`, as in `@PreAuthorize`.
    let in_expression = |range: &Range<usize>| text[..range.start].ends_with('@') && text[range.end..].starts_with('.');
    if called.is_none() { whole_words(text, name).filter(in_expression).collect() } else { Vec::new() }
}

/// The annotation or the call that `string` is given to.
fn holder(string: Node<'_>) -> Option<Node<'_>> {
    around(string).find(|node| matches!(node.kind(), "annotation" | "method_invocation" | "call_expression"))
}

/// Whether the type `name` that `source` declares has an annotation that
/// `is_wanted` and that gives it no name of its own.
fn annotated(source: &Source, name: &str, is_wanted: impl Fn(&str) -> bool) -> bool {
    let mut found = false;
    walk_tree(source.tree.root_node(), |node, _| {
        let is_it = source::TYPE_DECLARATIONS.contains(&node.kind()) && source::declared_name(node).is_some_and(|declared| source.text_of(declared) == name);
        found |= is_it && annotations(node).into_iter().map(|annotation| source.text_of(annotation)).any(|text| is_wanted(annotation_name(text)) && !text.contains('"'));
        if found { Walk::Stop } else { Walk::Descend }
    });
    found
}
