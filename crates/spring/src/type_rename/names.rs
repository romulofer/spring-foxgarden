//! The names of variables made from a type's: `orders`, `newOrder` and
//! `DEFAULT_ORDER` for an `Order`.

use crate::declared_names::{plural_of, words_of};

/// `Order` as a variable has it, `order`; `URLParser` is `urlParser`.
pub(super) fn uncapitalized(type_name: &str) -> String {
    if !type_name.starts_with(char::is_uppercase) {
        return type_name.to_string();
    }
    let words = words_of(type_name);
    let first = words.first().copied().unwrap_or(type_name);
    format!("{}{}", first.to_lowercase(), &type_name[first.len()..])
}

/// Whether nobody would write the type's name as an ordinary word.
pub(super) fn is_of_several_words(type_name: &str) -> bool {
    words_of(type_name).len() > 1
}

/// The names of a variable that says nothing but what it is.
pub(super) fn plain_names(type_name: &str) -> [String; 2] {
    let name = uncapitalized(type_name);
    [plural_of(&name), name]
}

/// What `variable` becomes when the type `old` in its name is called `new`.
/// `None` where it has none.
pub(super) fn renamed(variable: &str, old: &str, new: &str) -> Option<String> {
    let screaming = |name: &str| words_of(name).join("_").to_uppercase();
    if variable.contains(char::is_uppercase) && !variable.contains(char::is_lowercase) {
        let (old, new) = (screaming(old), screaming(new));
        let is_part = |before: &str, after: &str| (before.is_empty() || before.ends_with('_')) && (after.is_empty() || after.starts_with('_'));
        return [(plural_upper(&old), plural_upper(&new)), (old, new)].iter().find_map(|(old, new)| replaced(variable, old, new, is_part));
    }
    let (first, renamed) = (plain_names(old), plain_names(new));
    let is_start = |before: &str, after: &str| before.is_empty() && !after.starts_with(char::is_lowercase);
    let at_start = first.iter().zip(&renamed).find_map(|(old, new)| replaced(variable, old, new, is_start));
    let is_word = |before: &str, after: &str| before.ends_with(|c: char| !c.is_uppercase()) && !after.starts_with(char::is_lowercase);
    at_start.or_else(|| [(plural_of(old), plural_of(new)), (old.to_string(), new.to_string())].iter().find_map(|(old, new)| replaced(variable, old, new, is_word)))
}

fn plural_upper(name: &str) -> String {
    plural_of(&name.to_lowercase()).to_uppercase()
}

fn replaced(variable: &str, old: &str, new: &str, fits: impl Fn(&str, &str) -> bool) -> Option<String> {
    variable.match_indices(old).find_map(|(at, _)| {
        let (before, after) = (&variable[..at], &variable[at + old.len()..]);
        fits(before, after).then(|| format!("{before}{new}{after}"))
    })
}
