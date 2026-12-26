//! The types a Java or Kotlin file declares outside of any other, and the static
//! methods of Java's, read off its lines: every file of a project is asked, and
//! parsing them all takes seconds.

use std::path::Path;

use fg_extension::{FreeMember, MemberKind, TakenLambda, TypeMember, Visibility};
use memchr::{memchr2_iter, memmem};

use crate::free_members::may_have_functions;
use crate::java_sources::method_at;
use crate::{JAVA, KOTLIN, facade};

/// The words that come right before a type's name.
const JAVA_KEYWORDS: &[&str] = &["class", "interface", "enum", "record", "@interface"];
const KOTLIN_KEYWORDS: &[&str] = &["class", "interface", "object", "typealias"];

/// A type declared outside of any other is taken to start in the first column,
/// and one declared in another where that one's first member does, as every
/// formatter has it, so this can miss one written otherwise.
pub fn declared_types(language_id: &str, path: &Path, source: &str) -> Vec<FreeMember> {
    let keywords = match language_id {
        JAVA => JAVA_KEYWORDS,
        KOTLIN => KOTLIN_KEYWORDS,
        _ => return Vec::new(),
    };
    // A script's are its own.
    let is_script = path.extension().is_some_and(|extension| extension == "kts");
    let mut package = "";
    let mut types: Vec<FreeMember> = Vec::new();
    let mut statics: Vec<FreeMember> = Vec::new();
    let mut around: Vec<Outer> = Vec::new();
    for line in lines_of_code(source) {
        let indent = line.len() - line.trim_start().len();
        // A header goes on with the likes of `) : Base() {`.
        if indent == line.len() || (indent == 0 && line.starts_with(['}', ')', '{'])) {
            continue;
        }
        while around.last().is_some_and(|outer| outer.indent >= indent) {
            around.pop();
        }
        if indent > 0 {
            let Some(outer) = around.last_mut() else { continue };
            outer.members_at = outer.members_at.min(indent);
            // Before it is looked at word by word.
            if outer.members_at < indent {
                continue;
            }
            if language_id == JAVA && contains(line, "static ") {
                let from = line.as_ptr() as usize - source.as_ptr() as usize;
                add_static_method(&source[from..], outer, &mut statics);
            }
            if !keywords.iter().any(|keyword| contains(line, keyword)) {
                continue;
            }
        }
        let line = line.trim_start();
        if let Some(name) = line.strip_prefix("package ").filter(|_| indent == 0) {
            package = name.split([';', '/']).next().unwrap_or_default().trim();
            continue;
        }
        let Some((modifiers, name)) = declared_name(line, keywords) else { continue };
        let has = |modifier: &str| modifiers.split_whitespace().any(|word| word == modifier);
        let visibility = match language_id {
            _ if is_script || has("private") => Visibility::File,
            _ if indent > 0 && has("protected") => Visibility::File,
            JAVA if !has("public") && !around.last().is_some_and(|outer| outer.is_interface) => Visibility::Package,
            _ => Visibility::Everywhere,
        };
        // It is seen where what it is in is.
        let visibility = match around.last().map(|outer| outer.visibility) {
            Some(Visibility::File) => Visibility::File,
            Some(Visibility::Package) if visibility != Visibility::File => Visibility::Package,
            _ => visibility,
        };
        let within = around.last().map_or(package, |outer| &outer.qualified_name);
        let qualified_name = if within.is_empty() { name.to_string() } else { format!("{within}.{name}") };
        let is_interface = is_after(modifiers, "interface") || is_after(modifiers, "@interface");
        around.push(Outer { qualified_name: qualified_name.clone(), visibility, is_interface, indent, members_at: usize::MAX });
        let mut type_ = type_named(qualified_name, visibility);
        let is_function = match language_id {
            JAVA => is_after(modifiers, "interface"),
            _ => is_after(modifiers, "typealias") || modifiers.trim_end().ends_with("fun interface"),
        };
        type_.member.lambda = is_function.then(TakenLambda::default);
        types.push(type_);
    }
    if language_id == KOTLIN && !is_script && may_have_functions(source) {
        let name = facade::name_of(path, source);
        let qualified_name = if package.is_empty() { name } else { format!("{package}.{name}") };
        types.push(type_named(qualified_name, Visibility::OtherLanguages));
    }
    types.extend(statics);
    types
}

/// Adds the static method that `source` starts with, one of `outer`, to
/// `statics` if other files can call it.
fn add_static_method(source: &str, outer: &Outer, statics: &mut Vec<FreeMember>) {
    let header = source.split(['(', '{', ';', '=']).next().unwrap_or_default();
    let has = |modifier: &str| header.split_whitespace().any(|word| word == modifier);
    let is_seen = has("static") && !has("private") && !has("protected") && outer.visibility != Visibility::File;
    if !is_seen {
        return;
    }
    let Some((declared, gives)) = method_at(source) else { return };
    if declared.name == "main" {
        return;
    }
    let is_public = outer.visibility == Visibility::Everywhere && (outer.is_interface || has("public"));
    let qualified_name = format!("{}.{}", outer.qualified_name, declared.name);
    let method = FreeMember {
        member: TypeMember {
            name: declared.name.to_string(),
            kind: MemberKind::Method,
            type_text: gives,
            params: declared.parameters.into_iter().map(|(type_, name)| (type_, name.to_string())).collect(),
            read_only: false,
            is_common: true,
            lambda: None,
        },
        holder: Some(outer.qualified_name.clone()),
        ..type_named(qualified_name, if is_public { Visibility::Everywhere } else { Visibility::Package })
    };
    // Of several, one that is called with something.
    match statics.iter_mut().find(|known| known.qualified_name == method.qualified_name) {
        Some(known) if known.member.params.is_empty() => *known = method,
        Some(_) => {}
        None => statics.push(method),
    }
}

/// A type whose body is being gone through.
struct Outer {
    qualified_name: String,
    visibility: Visibility,
    is_interface: bool,
    /// How far its declaration is indented.
    indent: usize,
    /// How far its members are, once there was one.
    members_at: usize,
}

fn is_after(modifiers: &str, keyword: &str) -> bool {
    modifiers.split_whitespace().next_back() == Some(keyword)
}

/// The type `qualified_name` as other files know it.
pub(crate) fn type_named(qualified_name: String, visibility: Visibility) -> FreeMember {
    let (_, name) = fg_extension::split_name(&qualified_name);
    let member = TypeMember {
        name: name.to_string(),
        kind: MemberKind::Type,
        type_text: String::new(),
        params: Vec::new(),
        read_only: true,
        is_common: false,
        lambda: None,
    };
    FreeMember { member, extends: Vec::new(), receiver: String::new(), type_parameters: Vec::new(), qualified_name, visibility, holder: None }
}

/// What comes before the name of the type `line` declares, and that name.
fn declared_name<'a>(line: &'a str, keywords: &[&str]) -> Option<(&'a str, &'a str)> {
    let mut rest = line;
    loop {
        rest = rest.trim_start();
        let word = &rest[..rest.find(char::is_whitespace)?];
        let after = rest[word.len()..].trim_start();
        if keywords.contains(&word) {
            let end = after.find(|c: char| !(c.is_alphanumeric() || c == '_')).unwrap_or(after.len());
            let name = Some(&after[..end]).filter(|name| name.starts_with(|c: char| c.is_alphabetic() || c == '_'))?;
            return Some((line[..line.len() - after.len()].trim_end(), name));
        }
        // Kotlin's `fun interface` alone goes on after it.
        let is_function = word == "fun" && !after.starts_with("interface ");
        if is_function || matches!(word, "import" | "val" | "var" | "=") || word.starts_with(['/', '}']) {
            return None;
        }
        rest = after;
    }
}

/// `line.contains(word)`, which prepares a search each time: longer than one of a
/// short line takes, and a file has thousands.
fn contains(line: &str, word: &str) -> bool {
    memmem::find(line.as_bytes(), word.as_bytes()).is_some()
}

/// What ends the first comment or string of several lines that starts in `line`,
/// and how far `line` goes up to its text. None starts in what a `//` leaves out.
fn opening(line: &str) -> Option<(&'static str, usize)> {
    let bytes = line.as_bytes();
    for at in memchr2_iter(b'/', b'"', bytes) {
        match &bytes[at..] {
            [b'/', b'/', ..] => return None,
            [b'/', b'*', ..] => return Some(("*/", at + 2)),
            [b'"', b'"', b'"', ..] => return Some(("\"\"\"", at + 3)),
            _ => {}
        }
    }
    None
}

/// The lines of `source` that start neither in a comment nor in a string of
/// several lines.
fn lines_of_code(source: &str) -> impl Iterator<Item = &str> {
    let mut inside: Option<&str> = None;
    source.lines().filter(move |line| {
        let starts_outside = inside.is_none();
        let mut rest = *line;
        loop {
            let (end, length) = match inside {
                Some(end) => match rest.find(end) {
                    Some(at) => (None, at + end.len()),
                    None => break,
                },
                None => match opening(rest) {
                    Some((end, length)) => (Some(end), length),
                    None => break,
                },
            };
            inside = end;
            rest = &rest[length..];
        }
        starts_outside
    })
}

#[cfg(test)]
#[path = "declared_types_test.rs"]
mod declared_types_test;
