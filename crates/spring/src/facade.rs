//! The class that Java has for what a Kotlin file declares outside of any type:
//! `OrdersKt.toDto(order)`, for the `fun Order.toDto()` of `Orders.kt`.

use std::path::Path;

use tree_sitter::{Node, Tree};

use crate::kotlin_members::modifier_texts;
use crate::type_names::KOTLIN_TYPES;

/// The name of that class for the file at `path`.
pub(crate) fn name_of(path: &Path, source: &str) -> String {
    if let Some(name) = written_name(source) {
        return name.to_string();
    }
    let stem = path.file_stem().and_then(|stem| stem.to_str()).unwrap_or_default();
    let mut letters = stem.chars().map(|c| if c.is_alphanumeric() { c } else { '_' });
    let first = letters.next().into_iter().flat_map(char::to_uppercase);
    first.chain(letters).chain("Kt".chars()).collect()
}

/// The name in `@file:JvmName("Orders")`.
fn written_name(source: &str) -> Option<&str> {
    let is_head = |line: &&str| !line.starts_with("package ") && !line.starts_with("import ");
    source.lines().take_while(is_head).filter(|line| line.starts_with("@file:")).find_map(name_in)
}

/// The name that an annotation in `written` gives.
fn name_in(written: &str) -> Option<&str> {
    let (_, after) = written.split_once("JvmName")?;
    after.trim_start().strip_prefix('(')?.split('"').nth(1)
}

/// Whether `type_name` is that class of the file `source`, as far as the file
/// tells: its path is not known here.
pub(crate) fn is_of(tree: &Tree, source: &str, type_name: &str) -> bool {
    let is_name = match written_name(source) {
        Some(name) => name == type_name,
        None => type_name.ends_with("Kt"),
    };
    is_name && KOTLIN_TYPES.find(tree, source, type_name).is_none()
}

/// What Java calls `declaration` by, or its getter or setter for an
/// `accessor` of `get` or `set`, where that is written: `@JvmName("other")`.
pub(crate) fn jvm_name<'s>(declaration: Node, source: &'s str, accessor: Option<&str>) -> Option<&'s str> {
    let start = accessor.map_or("@JvmName".to_string(), |accessor| format!("@{accessor}:JvmName"));
    modifier_texts(declaration, source).into_iter().filter(|modifier| modifier.starts_with(&start)).find_map(name_in)
}

#[cfg(test)]
#[path = "facade_test.rs"]
mod facade_test;
