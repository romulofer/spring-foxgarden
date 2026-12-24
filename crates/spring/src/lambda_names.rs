//! What a call that takes a function last goes in with: `fold() { sum, order -> }`,
//! the parameters named as their function's type names them, else by their types.

use fg_extension::TakenLambda;

use crate::declared_names::names_for;
use crate::function_types::named_values_of_function;
use crate::library_types::without_wildcard;
use crate::snippets::keywords;
use crate::{JAVA, KOTLIN};

/// Those whose values are named after nothing but their first letter.
const PLAIN: &[&str] = &[
    "Any", "Boolean", "Byte", "Char", "CharSequence", "Double", "Float", "Int", "Long", "Number", "Short", "String",
];

/// The function given to a parameter of the type `written`, as Kotlin writes it.
/// `None` when the type stands for none that the source tells of.
pub(crate) fn lambda_of(written: &str, after_others: bool) -> Option<TakenLambda> {
    let values = named_values_of_function(written)?;
    let (names, types): (Vec<&str>, Vec<&str>) = values.iter().map(|(name, type_)| (*name, type_.as_str())).unzip();
    Some(TakenLambda { names: names_of_values(&names, &types), after_others })
}

/// The names of the parameters of a function that is given values of `types`,
/// Kotlin's, where `written`, one for each, has none (`""`). One parameter needs
/// no name: it is `it`.
pub(crate) fn names_of_values(written: &[&str], types: &[&str]) -> Vec<String> {
    if types.len() < 2 {
        return Vec::new();
    }
    let written = |at: usize| written.get(at).copied().filter(|name| !name.is_empty());
    let mut names: Vec<String> = Vec::new();
    let by_type: Vec<String> = types.iter().map(|type_| name_by_type(type_)).collect();
    for (at, by_type_here) in by_type.iter().enumerate() {
        if let Some(name) = written(at) {
            names.push(name.to_string());
            continue;
        }
        let is_like_it = |other: &usize| written(*other).unwrap_or(&by_type[*other]) == by_type_here;
        let alike = (0..types.len()).filter(is_like_it).count();
        let before = (0..at).filter(is_like_it).count();
        names.push(if alike > 1 { format!("{by_type_here}{}", before + 1) } else { by_type_here.clone() });
    }
    names
}

/// `order` for an `Order?`, `orders` for a `List<Order>`, `i` for an `Int`.
fn name_by_type(written: &str) -> String {
    let type_ = without_wildcard(written).trim().trim_end_matches('?');
    let is_parameter = !type_.is_empty() && type_.chars().all(|c| c.is_uppercase() || c.is_numeric());
    if is_parameter || PLAIN.contains(&type_) {
        return type_.chars().take(1).flat_map(char::to_lowercase).collect();
    }
    let reserved = [keywords(KOTLIN), keywords(JAVA)].concat();
    let names = names_for(type_).unwrap_or_default();
    names.into_iter().find(|name| !reserved.contains(name)).unwrap_or_else(|| "value".to_string())
}

#[cfg(test)]
#[path = "lambda_names_test.rs"]
pub(crate) mod lambda_names_test;
