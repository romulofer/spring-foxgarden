//! Adds a dependency to a Gradle build file, in its own style.

use std::ops::Range;

use super::build::Build;
use super::libraries::{Library, Usage};
use super::line_ending;
use super::pom_edit::{insert_before_end_tag, splice_all};

pub(super) fn add_to_gradle(text: &str, library: &Library, artifact: &str, build: &Build, kotlin_dsl: bool) -> Option<String> {
    let newline = line_ending(text);
    let mut coordinates = format!("{}:{artifact}", library.group);
    if let Some(version) = build.version_to_write(library) {
        coordinates.push_str(&format!(":{version}"));
    }
    let configurations: &[&str] = match library.usage {
        Usage::Compile => &["implementation"],
        Usage::Test => &["testImplementation"],
        Usage::AnnotationProcessor => &["compileOnly", "annotationProcessor"],
    };
    let lines: Vec<String> = configurations
        .iter()
        .map(|configuration| {
            if kotlin_dsl {
                format!("{configuration}(\"{coordinates}\")")
            } else {
                format!("{configuration} '{coordinates}'")
            }
        })
        .collect();

    // Same length as `text`, so its offsets are `text`'s too.
    let code = without_comments(text);
    if let Some(block) = dependencies_block(&code) {
        let unit = text[block.clone()]
            .lines()
            .skip(1)
            .find(|line| !line.trim().is_empty())
            .map(|line| line[..line.len() - line.trim_start().len()].to_string())
            .filter(|indent| !indent.is_empty())
            .unwrap_or_else(|| "    ".to_string());
        return Some(splice_all(text, vec![insert_before_end_tag(text, block.end, &unit, &lines)]));
    }
    let body: String = lines.iter().map(|line| format!("    {line}{newline}")).collect();
    let gap = if text.is_empty() || text.ends_with('\n') { "" } else { newline };
    Some(format!("{text}{gap}{newline}dependencies {{{newline}{body}}}{newline}"))
}

/// The inside of the script's top-level `dependencies { }`, up to its closing
/// brace; not `buildscript`'s, nor a `subprojects` one.
fn dependencies_block(code: &str) -> Option<Range<usize>> {
    let mut depth = 0usize;
    let mut open = None;
    let mut quote = None;
    let mut escaped = false;
    for (at, c) in code.char_indices() {
        if let Some(end) = quote {
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == end {
                quote = None;
            }
            continue;
        }
        match c {
            '"' | '\'' => quote = Some(c),
            '{' => {
                let before = code[..at].trim_end();
                let word = before.rfind(|c: char| !c.is_alphanumeric() && c != '_').map_or(0, |at| at + 1);
                if depth == 0 && &before[word..] == "dependencies" {
                    open = Some(at + 1);
                }
                depth += 1;
            }
            '}' => {
                depth = depth.checked_sub(1)?;
                if depth == 0
                    && let Some(open) = open
                {
                    return Some(open..at);
                }
            }
            _ => {}
        }
    }
    None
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
