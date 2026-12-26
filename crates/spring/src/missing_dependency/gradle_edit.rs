//! Adds a dependency to a Gradle build file, in its own style.

use std::ops::Range;

use super::build::Build;
use super::libraries::{Library, Usage};
use super::line_ending;
use super::pom_edit::{insert_before_end_tag, splice_all};

/// `set` is the source set to add it to, in a multiplatform module.
pub(super) fn add_to_gradle(
    text: &str,
    library: &Library,
    artifact: &str,
    build: &Build,
    kotlin_dsl: bool,
    set: Option<&str>,
) -> Option<String> {
    let newline = line_ending(text);
    let mut coordinates = format!("{}:{artifact}", library.group);
    if let Some(version) = build.version_to_write(library) {
        coordinates.push_str(&format!(":{version}"));
    }
    let by_catalog = build.catalog_name(library, artifact).map(|(name, _)| name);
    let configurations: &[&str] = match library.usage {
        // A test source set's dependencies are for its tests.
        _ if set.is_some() => &["implementation"],
        Usage::Compile => &["implementation"],
        Usage::Test => &["testImplementation"],
        Usage::AnnotationProcessor => &["compileOnly", "annotationProcessor"],
    };
    let lines: Vec<String> = configurations
        .iter()
        .map(|configuration| {
            match &by_catalog {
                Some(name) if kotlin_dsl => format!("{configuration}({name})"),
                Some(name) => format!("{configuration} {name}"),
                None if kotlin_dsl => format!("{configuration}(\"{coordinates}\")"),
                None => format!("{configuration} '{coordinates}'"),
            }
        })
        .collect();

    // Same length as `text`, so its offsets are `text`'s too.
    let code = without_comments(text);
    if let Some(set) = set {
        return add_to_source_set(text, &code, set, &lines);
    }
    if let Some(block) = dependencies_block(&code) {
        let unit = indent_of(text, &block);
        return Some(splice_all(text, vec![insert_before_end_tag(text, block.end, &unit, &lines)]));
    }
    let body: String = lines.iter().map(|line| format!("    {line}{newline}")).collect();
    let gap = if text.is_empty() || text.ends_with('\n') { "" } else { newline };
    Some(format!("{text}{gap}{newline}dependencies {{{newline}{body}}}{newline}"))
}

/// `text` with `lines` among the dependencies of the source set `set`, in the
/// block it has already, else in one of its own.
fn add_to_source_set(text: &str, code: &str, set: &str, lines: &[String]) -> Option<String> {
    let kotlin = block(code, 0..code.len(), |head| head.ends_with("kotlin"))?;
    let unit = indent_of(text, &kotlin);
    // A line's leading tabs are its levels, whatever the file indents with.
    let nested = |lines: &[String], open: String| -> Vec<String> {
        std::iter::once(open).chain(lines.iter().map(|line| format!("\t{line}"))).chain(["}".to_string()]).collect()
    };
    let into = |at: Range<usize>, lines: &[String]| Some(splice_all(text, vec![insert_before_end_tag(text, at.end, &unit, lines)]));
    let Some(sets) = block(code, kotlin.clone(), |head| head.ends_with("sourceSets")) else {
        let of_the_set = nested(lines, format!("{set}.dependencies {{"));
        return into(kotlin, &nested(&of_the_set, "sourceSets {".to_string()));
    };
    if let Some(own) = block(code, sets.clone(), |head| head.ends_with(&format!("{set}.dependencies"))) {
        return into(own, lines);
    }
    let quoted = ['"', '\''].map(|quote| format!("{quote}{set}{quote})"));
    let is_its_own = |head: &str| {
        let declared = head.rsplit_once(" by ").is_some_and(|(name, _)| name.trim_end().ends_with(&format!("val {set}")));
        head.split_whitespace().next_back() == Some(set) || declared || quoted.iter().any(|name| head.ends_with(name.as_str()))
    };
    match block(code, sets.clone(), is_its_own) {
        Some(own) => match block(code, own.clone(), |head| head.ends_with("dependencies")) {
            Some(dependencies) => into(dependencies, lines),
            None => into(own, &nested(lines, "dependencies {".to_string())),
        },
        None => into(sets, &nested(lines, format!("{set}.dependencies {{"))),
    }
}

/// The inside of the first block right within `within` whose `{` comes after a
/// line `is_head` takes, trimmed.
fn block(code: &str, within: Range<usize>, is_head: impl Fn(&str) -> bool) -> Option<Range<usize>> {
    let mut depth = 0usize;
    let mut open = None;
    for (at, c) in marks(&code[within.clone()]) {
        let at = within.start + at;
        if c == '{' {
            if depth == 0 {
                let before = &code[within.start..at];
                let line = before.rfind(['\n', '}', ';']).map_or(0, |at| at + 1);
                open = is_head(before[line..].trim()).then_some(at + 1);
            }
            depth += 1;
        } else {
            depth = depth.checked_sub(1)?;
            if let (0, Some(open)) = (depth, open) {
                return Some(open..at);
            }
        }
    }
    None
}

/// One step of the indentation in `block`.
fn indent_of(text: &str, block: &Range<usize>) -> String {
    let first = text[block.clone()].lines().skip(1).find(|line| !line.trim().is_empty());
    let indent = first.map(|line| line[..line.len() - line.trim_start().len()].to_string());
    indent.filter(|indent| !indent.is_empty()).unwrap_or_else(|| "    ".to_string())
}

/// The inside of the script's top-level `dependencies { }`, up to its closing
/// brace; not `buildscript`'s, nor a `subprojects` one.
fn dependencies_block(code: &str) -> Option<Range<usize>> {
    let is_word = |c: char| c.is_alphanumeric() || c == '_';
    block(code, 0..code.len(), |head| head.strip_suffix("dependencies").is_some_and(|before| !before.ends_with(is_word)))
}

/// The braces of `code`, not those in strings.
fn marks(code: &str) -> impl Iterator<Item = (usize, char)> + '_ {
    let mut quote = None;
    let mut escaped = false;
    code.char_indices().filter(move |(_, c)| {
        if let Some(end) = quote {
            match c {
                _ if escaped => escaped = false,
                '\\' => escaped = true,
                _ if *c == end => quote = None,
                _ => {}
            }
            return false;
        }
        if ['"', '\''].contains(c) {
            quote = Some(*c);
        }
        ['{', '}'].contains(c)
    })
}

/// `text` with each comment's bytes replaced by spaces, line breaks kept.
pub(crate) fn without_comments(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.char_indices().peekable();
    let mut quote = None;
    let blank = |out: &mut String, c: char| match c {
        '\n' | '\r' => out.push(c),
        _ => out.extend(std::iter::repeat_n(' ', c.len_utf8())),
    };
    while let Some((_, c)) = chars.next() {
        if let Some(end) = quote {
            out.push(c);
            if c == '\\' {
                if let Some((_, escaped)) = chars.next() {
                    out.push(escaped);
                }
            } else if c == end {
                quote = None;
            }
            continue;
        }
        let next = chars.peek().map(|(_, next)| *next);
        match (c, next) {
            ('/', Some('/')) => {
                blank(&mut out, c);
                while let Some((_, c)) = chars.next_if(|(_, c)| *c != '\n') {
                    blank(&mut out, c);
                }
            }
            ('/', Some('*')) => {
                blank(&mut out, c);
                let mut previous = ' ';
                // The `*` that opens the comment does not also close it.
                if let Some((_, star)) = chars.next() {
                    blank(&mut out, star);
                }
                for (_, c) in chars.by_ref() {
                    blank(&mut out, c);
                    if previous == '*' && c == '/' {
                        break;
                    }
                    previous = c;
                }
            }
            _ => {
                if c == '"' || c == '\'' {
                    quote = Some(c);
                }
                out.push(c);
            }
        }
    }
    out
}
