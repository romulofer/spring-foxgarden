//! What the JDK calls the parameters of its methods. Its class files do not
//! say, so they are read from its sources, where it has them (`lib/src.zip`).
//! A file is gone through once, word by word: parsing one like `String.java`
//! takes longer than a letter may.

use std::collections::HashMap;

use crate::class_file::{ClassFile, SYNTHETIC};
use crate::type_signature::method_type;

/// What a source declares: a method's parameters.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Declared<'a> {
    /// That of its type for a constructor.
    pub name: &'a str,
    /// The type of each, without its package and type arguments, and its name.
    pub parameters: Vec<(String, &'a str)>,
}

/// `class` with the names of its methods' parameters, as `source` has them, the
/// file that declares it or the type around it.
pub(crate) fn with_names(class: &ClassFile, source: &str) -> ClassFile {
    let path = class.name.rsplit('/').next().unwrap_or_default();
    let declared = declared_in(source, path);
    let own_name = path.rsplit('$').next().unwrap_or_default();
    let mut by_name: HashMap<&str, Vec<&Declared>> = HashMap::new();
    declared.iter().for_each(|declared| by_name.entry(declared.name).or_default().push(declared));

    let mut class = class.clone();
    for method in class.methods.iter_mut().filter(|method| method.access & SYNTHETIC == 0 && method.parameters.is_empty()) {
        let name = if method.name == "<init>" { own_name } else { &method.name };
        let Some(alike) = by_name.get(name) else { continue };
        let Some(type_) = method_type(&method.signature, &Vec::new()) else { continue };
        let types: Vec<String> = type_.arguments.iter().map(|written| plain(written)).collect();
        let is_it = |declared: &&&Declared| declared.parameters.iter().map(|(type_, _)| type_).eq(&types);
        if let Some(declared) = alike.iter().find(is_it) {
            method.parameters = declared.parameters.iter().map(|(_, name)| name.to_string()).collect();
        }
    }
    class
}

/// `written` without packages and type arguments: `Entry[]` for
/// `java.util.Map.Entry<K, V>...`.
fn plain(written: &str) -> String {
    let (mut plain, mut depth) = (String::new(), 0);
    for c in written.chars() {
        match c {
            '<' => depth += 1,
            '>' => depth -= 1,
            '.' if depth == 0 && !plain.ends_with('.') => plain.clear(),
            _ if depth == 0 && !c.is_whitespace() => plain.push(c),
            _ => {}
        }
    }
    plain
}

/// The methods and constructors of the type at `path`, `Map$Entry`.
fn declared_in<'a>(source: &'a str, path: &str) -> Vec<Declared<'a>> {
    let mut tokens = Tokens { rest: source }.peekable();
    let mut found = Vec::new();
    let mut around: Vec<&str> = Vec::new();
    // The words of the member gone through, without annotations.
    let mut member: Vec<&str> = Vec::new();
    while let Some(token) = tokens.next() {
        match token {
            "@" if tokens.peek() != Some(&"interface") => skip_annotation(&mut tokens),
            "{" => {
                let is_keyword = |word: &&str| matches!(*word, "class" | "interface" | "enum" | "record");
                let declared = member.iter().position(is_keyword).and_then(|at| member.get(at + 1));
                match declared {
                    Some(name) => around.push(name),
                    None => {
                        add(&member, &around, path, &mut found);
                        skip_brackets(&mut tokens);
                    }
                }
                member.clear();
            }
            "}" => {
                around.pop();
                member.clear();
            }
            ";" => {
                add(&member, &around, path, &mut found);
                member.clear();
            }
            "=" => {
                // A field's value.
                while let Some(token) = tokens.next().filter(|token| *token != ";") {
                    if matches!(token, "(" | "[" | "{") {
                        skip_brackets(&mut tokens);
                    }
                }
                member.clear();
            }
            _ => member.push(token),
        }
    }
    found
}

/// The method declared at the start of `source`, and the type it gives as it is
/// written there. `None` for anything else, a constructor among them.
pub(crate) fn method_at(source: &str) -> Option<(Declared<'_>, String)> {
    let mut tokens = Tokens { rest: source }.peekable();
    let mut member: Vec<&str> = Vec::new();
    loop {
        match tokens.next()? {
            "@" => skip_annotation(&mut tokens),
            "{" | ";" => break,
            "=" | "}" => return None,
            token => member.push(token),
        }
    }
    let declared = declared_by(&member)?;
    let before = &member[..member.iter().position(|token| *token == "(")? - 1];
    let start = before.iter().position(|token| !MODIFIERS.contains(token))?;
    let mut gives = &before[start..];
    if gives[0] == "<" {
        // Its type parameters.
        let mut depth = 0;
        let end = gives.iter().position(|token| {
            depth += i32::from(*token == "<") - i32::from(*token == ">");
            depth == 0
        })?;
        gives = &gives[end + 1..];
    }
    let mut written = String::new();
    for token in gives {
        let is_word = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '?');
        if written.ends_with(',') || (is_word(written.chars().next_back()) && is_word(token.chars().next())) {
            written.push(' ');
        }
        written += token;
    }
    (!written.is_empty()).then_some((declared, written))
}

const MODIFIERS: &[&str] = &["public", "protected", "private", "static", "final", "synchronized", "native", "strictfp", "abstract", "default"];

/// Goes on after the annotation whose `@` was just gone past.
fn skip_annotation<'a>(tokens: &mut std::iter::Peekable<Tokens<'a>>) {
    tokens.next();
    while tokens.next_if_eq(&".").is_some() {
        tokens.next();
    }
    if tokens.next_if_eq(&"(").is_some() {
        skip_brackets(tokens);
    }
}

/// Goes on after the bracket that ends the one just gone past.
fn skip_brackets<'a>(tokens: &mut impl Iterator<Item = &'a str>) {
    let mut depth = 1;
    while depth > 0 {
        match tokens.next() {
            Some("(" | "[" | "{") => depth += 1,
            Some(")" | "]" | "}") => depth -= 1,
            Some(_) => {}
            None => return,
        }
    }
}

/// Adds the method that the words of `member` declare to `found`, if it is one
/// of the type at `path`.
fn add<'a>(member: &[&'a str], around: &[&str], path: &str, found: &mut Vec<Declared<'a>>) {
    if path.split('$').eq(around.iter().copied()) {
        found.extend(declared_by(member));
    }
}

/// The method or constructor that the words of `member` declare.
fn declared_by<'a>(member: &[&'a str]) -> Option<Declared<'a>> {
    let open = member.iter().position(|token| *token == "(").filter(|open| *open > 0)?;
    let close = member.iter().rposition(|token| *token == ")").filter(|close| *close > open)?;
    let mut parameters = Vec::new();
    let mut depth = 0;
    let is_between = |token: &&str| {
        depth += i32::from(*token == "<") - i32::from(*token == ">");
        *token == "," && depth == 0
    };
    for written in member[open + 1..close].split(is_between).filter(|written| !written.is_empty()) {
        // `char value[]`
        let end = written.iter().rposition(|token| !matches!(*token, "[" | "]")).unwrap_or_default();
        let (type_, name) = (&written[..end], written[end]);
        let type_: String = type_.iter().chain(&written[end + 1..]).filter(|token| **token != "final").copied().collect();
        parameters.push((plain(&type_.replace("...", "[]")), name));
    }
    Some(Declared { name: member[open - 1], parameters })
}

/// The words and signs of a source, without comments and what is in quotes.
struct Tokens<'a> {
    rest: &'a str,
}

impl<'a> Iterator for Tokens<'a> {
    type Item = &'a str;

    fn next(&mut self) -> Option<&'a str> {
        loop {
            self.rest = self.rest.trim_start();
            let first = self.rest.chars().next()?;
            let after = |end: &str, from: usize| self.rest.get(from..)?.find(end).map(|at| from + at + end.len());
            let length = match first {
                '/' if self.rest.starts_with("/*") => after("*/", 2).unwrap_or(self.rest.len()),
                '/' if self.rest.starts_with("//") => after("\n", 2).unwrap_or(self.rest.len()),
                '"' if self.rest.starts_with("\"\"\"") => after("\"\"\"", 3).unwrap_or(self.rest.len()),
                '"' | '\'' => self.length_of_quoted(first),
                _ => 0,
            };
            if length > 0 {
                self.rest = &self.rest[length..];
                continue;
            }
            let is_part = |c: char| c.is_alphanumeric() || matches!(c, '_' | '$');
            let length = match self.rest.find(|c| !is_part(c)) {
                Some(0) if self.rest.starts_with("...") => 3,
                Some(0) => first.len_utf8(),
                Some(end) => end,
                None => self.rest.len(),
            };
            let (token, rest) = self.rest.split_at(length);
            self.rest = rest;
            return Some(token);
        }
    }
}

impl Tokens<'_> {
    fn length_of_quoted(&self, quote: char) -> usize {
        let mut characters = self.rest.char_indices().skip(1);
        while let Some((at, c)) = characters.next() {
            match c {
                '\\' => drop(characters.next()),
                '\n' => return at,
                _ if c == quote => return at + 1,
                _ => {}
            }
        }
        self.rest.len()
    }
}

#[cfg(test)]
#[path = "java_sources_test.rs"]
mod java_sources_test;
