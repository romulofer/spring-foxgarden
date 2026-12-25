//! The names Lombok gives to what it makes.

use super::{Accessors, Field, is_declared};
use crate::library_types::name_and_arguments;
use crate::methods::MethodSignature;
use crate::type_names::type_path;

/// What a field's accessors are named after.
pub(super) struct Names {
    pub(super) name: String,
    /// `open` for a `boolean isOpen`.
    pub(super) without_is: Option<String>,
    pub(super) is_flag: bool,
    pub(super) is_fluent: bool,
}

impl Names {
    /// `None` when the field has none of the prefixes `@Accessors` names.
    pub(super) fn of(field: &Field, style: &Accessors) -> Option<Self> {
        let name = without_prefix(&field.name, style.prefixes.as_deref())?;
        let is_flag = field.java_type == "boolean";
        let without_is = name.strip_prefix("is").filter(|rest| is_flag && rest.starts_with(|c: char| !c.is_lowercase()));
        Some(Self {
            without_is: without_is.map(str::to_string),
            is_flag,
            is_fluent: style.is_fluent == Some(true),
            name,
        })
    }

    pub(super) fn after(&self, prefix: &str) -> String {
        if self.is_fluent {
            return self.name.clone();
        }
        prefix.to_string() + &capitalized(self.without_is.as_ref().unwrap_or(&self.name))
    }

    /// Whether the type declares an accessor itself, under any name Lombok
    /// could have given it.
    pub(super) fn is_declared(&self, declared: &[MethodSignature], prefixes: &[&str], arguments: usize) -> bool {
        let bases = || std::iter::once(&self.name).chain(&self.without_is);
        let names: Vec<String> = if self.is_fluent {
            bases().cloned().collect()
        } else {
            let prefixes = prefixes.iter().filter(|prefix| **prefix != "is" || self.is_flag);
            prefixes.flat_map(|prefix| bases().map(move |base| prefix.to_string() + base)).collect()
        };
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        is_declared(declared, &names, Some(arguments))
    }
}

/// `name` without the first of `prefixes` it has. One that ends in a letter
/// needs a capital after it: `m` is none of `mother`'s.
pub(super) fn without_prefix(name: &str, prefixes: Option<&[String]>) -> Option<String> {
    let Some(prefixes) = prefixes.filter(|prefixes| !prefixes.is_empty()) else {
        return Some(name.to_string());
    };
    prefixes.iter().find_map(|prefix| {
        let rest = name.strip_prefix(prefix.as_str()).filter(|rest| !rest.is_empty())?;
        if prefix.is_empty() {
            return Some(rest.to_string());
        }
        let goes_on = prefix.ends_with(char::is_alphabetic) && rest.starts_with(char::is_lowercase);
        (!goes_on).then(|| with_first(rest, |first| first.to_lowercase().collect()))
    })
}

pub(super) fn capitalized(name: &str) -> String {
    with_first(name, |first| first.to_uppercase().collect())
}

fn with_first(name: &str, change: fn(char) -> String) -> String {
    let mut rest = name.chars();
    rest.next().map(|first| change(first) + rest.as_str()).unwrap_or_default()
}

/// What a `@Singular` field of `java_type` takes for `one` of its values: a map
/// a key and a value.
pub(super) fn one_of_collection(java_type: &str, one: &str) -> Vec<(String, String)> {
    let arguments = name_and_arguments(java_type).map(|(_, arguments)| arguments).unwrap_or_default();
    let part = |at: usize, name: &str| (arguments.get(at).unwrap_or(&"Object").to_string(), name.to_string());
    if is_map(java_type) { vec![part(0, "key"), part(1, "value")] } else { vec![part(0, one)] }
}

/// What it takes for several.
pub(super) fn all_of_collection(java_type: &str) -> String {
    let holder = if is_map(java_type) { "Map" } else { "Collection" };
    let Some((_, arguments)) = name_and_arguments(java_type) else {
        return holder.to_string();
    };
    let arguments: Vec<String> = arguments.iter().map(|argument| format!("? extends {argument}")).collect();
    format!("{holder}<{}>", arguments.join(", "))
}

fn is_map(java_type: &str) -> bool {
    type_path(java_type).ends_with("Map")
}

/// The name `@Singular` gives one of `plural`, by Lombok's rules for English.
/// `None` where it asks for the name to be written.
pub(super) fn singular_of(plural: &str) -> Option<String> {
    /// The end of a word, lowercase, and what replaces it. The first that fits
    /// counts; `None` when that end tells nothing.
    const ENDS: &[(&str, Option<&str>)] = &[
        ("quizzes", Some("quiz")),
        ("matrices", Some("matrix")),
        ("indices", Some("index")),
        ("vertices", Some("vertex")),
        ("statuses", Some("status")),
        ("aliases", Some("alias")),
        ("octopodes", Some("octopus")),
        ("species", None),
        ("series", None),
        ("movies", Some("movie")),
        ("zombies", Some("zombie")),
        ("buses", Some("bus")),
        ("shoes", Some("shoe")),
        ("bases", Some("base")),
        ("moves", Some("move")),
        ("saves", Some("save")),
        ("hives", Some("hive")),
        ("children", Some("child")),
        ("minutiae", Some("minutia")),
        ("analyses", Some("analysis")),
        ("diagnoses", Some("diagnosis")),
        ("prognoses", Some("prognosis")),
        ("synopses", Some("synopsis")),
        ("theses", Some("thesis")),
        ("quies", Some("quy")),
        ("tives", Some("tive")),
        ("ies", Some("y")),
        ("oes", Some("o")),
        ("sses", Some("ss")),
        ("ches", Some("ch")),
        ("shes", Some("sh")),
        ("axes", Some("axe")),
        ("xes", Some("x")),
        ("lves", Some("lf")),
        ("rves", Some("rf")),
        ("ves", None),
        ("ss", None),
        ("us", None),
        ("is", None),
        ("s", Some("")),
    ];
    /// Ends of other words too, so these must be whole ones.
    const WORDS: &[(&str, Option<&str>)] = &[
        ("axes", None),
        ("crises", Some("crisis")),
        ("leaves", Some("leaf")),
        ("lice", Some("louse")),
        ("men", Some("man")),
        ("mice", Some("mouse")),
        ("news", None),
        ("testes", Some("testis")),
        ("women", Some("woman")),
    ];
    let lowercase = plural.to_ascii_lowercase();
    let last_word = plural.rfind(|c: char| c.is_ascii_uppercase()).unwrap_or(0);
    let of_words = WORDS.iter().find(|(word, _)| *word == &lowercase[last_word..]);
    let (end, singular) = of_words.or_else(|| ENDS.iter().find(|(end, _)| lowercase.ends_with(end)))?;
    let start = plural.len() - end.len();
    let singular = (*singular)?;
    let starts_a_word = plural[start..].starts_with(|c: char| c.is_ascii_uppercase());
    let ending = if starts_a_word { capitalized(singular) } else { singular.to_string() };
    Some(format!("{}{ending}", &plural[..start])).filter(|one| !one.is_empty())
}
