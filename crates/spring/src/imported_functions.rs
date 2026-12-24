//! The functions a file calls by their names alone without declaring them:
//! `mock(Order.class)` after `import static org.mockito.Mockito.*`, and
//! Kotlin's `listOf(order)` or `runBlocking { }`. To the library they are the
//! members of one type, named after the types the file imports the members of
//! and, in Kotlin, the functions it imports.

use crate::KOTLIN;
use fg_extension::split_name;

use crate::type_names::starts_with_a_capital;

const PREFIX: &str = "static ";

/// The name of that type for a file with `imports`. `None` when there is
/// nothing to look through.
pub(crate) fn type_of_imported_functions(imports: &[String], language_id: &str) -> Option<String> {
    let mut names: Vec<&str> = imports.iter().filter_map(|path| path.strip_suffix(".*")).filter(|path| is_type(path)).collect();
    if language_id == KOTLIN {
        // `shop.open` and `shop.*`: no type is called like that.
        names.extend(imports.iter().map(String::as_str).filter(|path| !path.contains(' ') && is_functions(path)));
    }
    (!names.is_empty() || language_id == KOTLIN).then(|| PREFIX.to_string() + &names.join("|"))
}

/// The types whose members `type_name` stands for, when it is such a name.
pub(crate) fn imported_from(type_name: &str) -> Option<impl Iterator<Item = &str>> {
    Some(names_in(type_name)?.filter(|name| !is_functions(name)))
}

/// Whether a file that `type_name` is of, when it is such a name, imports the
/// function `name` of `package`.
pub(crate) fn imports_function(type_name: &str, package: &str, name: &str) -> bool {
    names_in(type_name).is_some_and(|mut names| {
        names.any(|known| split_name(known) == (package, name) || split_name(known) == (package, "*"))
    })
}

fn names_in(type_name: &str) -> Option<impl Iterator<Item = &str>> {
    Some(type_name.strip_prefix(PREFIX)?.split('|').filter(|name| !name.is_empty()))
}

fn is_functions(path: &str) -> bool {
    path.contains('.') && !path.split('.').any(starts_with_a_capital)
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
