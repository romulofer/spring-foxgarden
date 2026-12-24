//! The functions a file calls by their names alone without declaring them:
//! `mock(Order.class)` after `import static org.mockito.Mockito.*`, and
//! Kotlin's `listOf(order)`. To the library they are the members of one type,
//! named after the types the file imports the members of.

use crate::KOTLIN;
use crate::type_names::starts_with_a_capital;

const PREFIX: &str = "static ";

/// The name of that type for a file with `imports`. `None` when there is
/// nothing to look through.
pub(crate) fn type_of_imported_functions(imports: &[String], language_id: &str) -> Option<String> {
    let types: Vec<&str> = imports.iter().filter_map(|path| path.strip_suffix(".*")).filter(|path| is_type(path)).collect();
    (!types.is_empty() || language_id == KOTLIN).then(|| PREFIX.to_string() + &types.join("|"))
}

/// The types whose members `type_name` stands for, when it is such a name.
pub(crate) fn imported_from(type_name: &str) -> Option<impl Iterator<Item = &str>> {
    Some(type_name.strip_prefix(PREFIX)?.split('|').filter(|name| !name.is_empty()))
}

/// The type that the import of its member `name` names.
pub(crate) fn type_imported_for<'a>(name: &str, imports: &'a [String]) -> Option<&'a str> {
    let types = imports.iter().filter_map(|path| path.rsplit_once('.').filter(|(_, member)| *member == name));
    types.map(|(type_, _)| type_).find(|type_| is_type(type_))
}

fn is_type(path: &str) -> bool {
    path.rsplit('.').next().is_some_and(starts_with_a_capital)
}

#[cfg(test)]
#[path = "imported_functions_test.rs"]
mod imported_functions_test;
