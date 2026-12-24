//! The types Kotlin has in place of the JDK's, and how its source writes a
//! type: `kotlin.collections.MutableList<kotlin.Int>` for Java's
//! `java.util.List<java.lang.Integer>`.

use crate::library_types::{THIS, UNKNOWN, name_and_arguments};
use crate::type_signature::without_packages;

/// Each of the JDK's with Kotlin's. Of a collection Kotlin has two, and one
/// that comes from Java can be changed.
const SAME: &[(&str, &str)] = &[
    ("java.lang.Object", "kotlin.Any"),
    ("java.lang.String", "kotlin.String"),
    ("java.lang.CharSequence", "kotlin.CharSequence"),
    ("java.lang.Throwable", "kotlin.Throwable"),
    ("java.lang.Cloneable", "kotlin.Cloneable"),
    ("java.lang.Number", "kotlin.Number"),
    ("java.lang.Comparable", "kotlin.Comparable"),
    ("java.lang.Enum", "kotlin.Enum"),
    ("java.lang.annotation.Annotation", "kotlin.Annotation"),
    ("java.lang.Void", "kotlin.Nothing"),
    ("java.lang.Iterable", "kotlin.collections.MutableIterable"),
    ("java.util.Iterator", "kotlin.collections.MutableIterator"),
    ("java.util.Collection", "kotlin.collections.MutableCollection"),
    ("java.util.List", "kotlin.collections.MutableList"),
    ("java.util.Set", "kotlin.collections.MutableSet"),
    ("java.util.ListIterator", "kotlin.collections.MutableListIterator"),
    ("java.util.Map", "kotlin.collections.MutableMap"),
    ("java.util.Map.Entry", "kotlin.collections.MutableMap.MutableEntry"),
];

/// Those that are a primitive in Java, by that and the class it is boxed in.
const PRIMITIVES: &[(&str, &str, &str)] = &[
    ("boolean", "java.lang.Boolean", "kotlin.Boolean"),
    ("byte", "java.lang.Byte", "kotlin.Byte"),
    ("char", "java.lang.Character", "kotlin.Char"),
    ("double", "java.lang.Double", "kotlin.Double"),
    ("float", "java.lang.Float", "kotlin.Float"),
    ("int", "java.lang.Integer", "kotlin.Int"),
    ("long", "java.lang.Long", "kotlin.Long"),
    ("short", "java.lang.Short", "kotlin.Short"),
];

/// The JDK's type that Kotlin's `name` is when it runs. A primitive has none:
/// Java's has no members.
pub(crate) fn java_name(name: &str) -> Option<&'static str> {
    let same = |name: &str| SAME.iter().find(|(_, kotlin)| *kotlin == name).map(|(java, _)| *java);
    same(name).or_else(|| match name {
        "kotlin.collections.Map.Entry" => Some("java.util.Map.Entry"),
        _ => same(&name.replacen("kotlin.collections.", "kotlin.collections.Mutable", 1)),
    })
}

/// Java's `type_name`, given its type arguments, for one named as Kotlin does.
pub(crate) fn in_java(type_name: &str) -> String {
    let (name, arguments) = type_name.split_at(type_name.find('<').unwrap_or(type_name.len()));
    java_name(name.trim_end_matches('?')).unwrap_or(name).to_string() + arguments
}

/// `written` with the JDK's type for each of Kotlin's that is named in full in
/// it, a primitive's being the class it is boxed in.
pub(crate) fn in_java_words(written: &str) -> String {
    let boxed = |name: &str| PRIMITIVES.iter().find(|(.., kotlin)| *kotlin == name).map(|(_, boxed, _)| *boxed);
    let mut translated = String::with_capacity(written.len());
    let mut rest = written;
    while let Some(c) = rest.chars().next() {
        let end = rest.find(|c: char| !(c.is_alphanumeric() || matches!(c, '_' | '.'))).unwrap_or(rest.len());
        let (word, after) = rest.split_at(end.max(c.len_utf8()));
        translated += java_name(word).or_else(|| boxed(word)).unwrap_or(word);
        rest = after;
    }
    translated
}

/// The name in full of the type that every file in Kotlin, or in Java, calls
/// `name` without an import, when it is one that the other language has too.
pub(crate) fn known_everywhere(name: &str, is_kotlin: bool) -> Option<String> {
    let packages: &[&str] = if is_kotlin { &["kotlin", "kotlin.collections"] } else { &["java.lang"] };
    let mut names = packages.iter().map(|package| format!("{package}.{name}"));
    names.find(|name| {
        let is_primitive = PRIMITIVES.iter().any(|(_, boxed, kotlin)| *boxed == name || *kotlin == name);
        is_primitive || if is_kotlin { java_name(name).is_some() } else { SAME.iter().any(|(java, _)| *java == name) }
    })
}

/// `written`, by Java or Kotlin, as Kotlin has it.
pub(crate) fn in_kotlin(written: &str) -> String {
    translated(written, &|name| {
        let same = SAME.iter().find(|(java, _)| *java == name).map(|(_, kotlin)| *kotlin);
        same.or_else(|| PRIMITIVES.iter().find(|(primitive, boxed, _)| name == *primitive || name == *boxed).map(|(.., kotlin)| *kotlin))
    })
}

/// `written`, by Java or Kotlin, as a list in a Kotlin file shows it: without
/// packages, a function's type with its arrow. Java's names may have no
/// package either.
pub(crate) fn shown_in_kotlin(written: &str) -> String {
    if matches!(written, "void" | "kotlin.Unit") {
        return String::new();
    }
    let translated = translated(written, &|name| match name {
        "Object" => Some("Any"),
        "Integer" => Some("Int"),
        "Character" => Some("Char"),
        // Whether it can be changed, Java does not say.
        _ if name.starts_with("java.util.") => None,
        "java.lang.Iterable" => None,
        _ => SAME.iter().find(|(java, _)| *java == name).map(|(_, kotlin)| *kotlin).or_else(|| {
            let primitive = PRIMITIVES.iter().find(|(primitive, boxed, _)| name == *primitive || name == *boxed);
            primitive.map(|(.., kotlin)| *kotlin)
        }),
    });
    arrows(&without_packages(&translated), 0)
}

/// `written` with each name in it as `translate` has it.
fn translated(written: &str, translate: &dyn Fn(&str) -> Option<&'static str>) -> String {
    let written = written.trim();
    if written == UNKNOWN {
        return written.to_string();
    }
    for (wildcard, kotlin) in [("? extends ", "out "), ("? super ", "in "), ("out ", "out "), ("in ", "in "), (THIS, THIS)] {
        if let Some(bound) = written.strip_prefix(wildcard) {
            return kotlin.to_string() + &translated(bound, translate);
        }
    }
    if let Some(nullable) = written.strip_suffix('?') {
        return translated(nullable, translate) + "?";
    }
    if let Some(element) = written.strip_suffix("[]") {
        return match PRIMITIVES.iter().find(|(primitive, ..)| *primitive == element) {
            Some((.., kotlin)) => format!("{kotlin}Array"),
            None => format!("kotlin.Array<{}>", translated(element, translate)),
        };
    }
    let one = |name: &str| translate(name).map_or_else(|| name.to_string(), str::to_string);
    match name_and_arguments(written) {
        Some((name, arguments)) => {
            let arguments: Vec<String> = arguments.into_iter().map(|argument| translated(argument, translate)).collect();
            format!("{}<{}>", one(name), arguments.join(", "))
        }
        None => one(written),
    }
}

/// `written` with `(T) -> R` for `Function1<T, R>`, `T.() -> R` for
/// `Function1<this T, R>`, and `*` for an argument that is not known.
fn arrows(written: &str, depth: usize) -> String {
    if written == UNKNOWN && depth > 0 {
        return "*".to_string();
    }
    for wildcard in ["out ", "in ", THIS] {
        if let Some(bound) = written.strip_prefix(wildcard) {
            let bound = arrows(bound, depth + 1);
            return if bound == "*" && wildcard != THIS { bound } else { wildcard.to_string() + &bound };
        }
    }
    let Some((name, arguments)) = name_and_arguments(written) else {
        return written.to_string();
    };
    let mut arguments: Vec<String> = arguments.into_iter().map(|argument| arrows(argument, depth + 1)).collect();
    let nullable = if written.ends_with('?') { "?" } else { "" };
    let (prefix, count) = name.strip_prefix("Suspend").map_or(("", name), |name| ("suspend ", name));
    let is_function = count.strip_prefix("Function").is_some_and(|count| count.parse() == Ok(arguments.len() - 1));
    if !is_function {
        return format!("{name}<{}>{nullable}", arguments.join(", "));
    }
    let returns = arguments.pop().unwrap_or_default();
    let receiver = arguments.first().and_then(|first| first.strip_prefix(THIS)).map(|receiver| receiver.to_string() + ".");
    let receiver = receiver.inspect(|_| drop(arguments.remove(0))).unwrap_or_default();
    let taken: Vec<&str> = arguments.iter().map(|taken| taken.strip_prefix("in ").unwrap_or(taken)).collect();
    let function = format!("{prefix}{receiver}({}) -> {}", taken.join(", "), returns.strip_prefix("out ").unwrap_or(&returns));
    if nullable.is_empty() { function } else { format!("({function})?") }
}

#[cfg(test)]
#[path = "kotlin_names_test.rs"]
mod kotlin_names_test;
