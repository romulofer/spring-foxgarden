//! The calls in a Gradle script, Kotlin's or Groovy's, each with the blocks it
//! is in. Read from the text: comments and strings are passed over, and nothing
//! is run.

/// A call, or what a property is delegated to (`by tasks.registering`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Call<'a> {
    /// 0-based.
    pub(crate) line: usize,
    /// As it is written, `tasks.register`.
    pub(crate) name: &'a str,
    /// Its first argument where that is a string, or the name after Groovy's
    /// `task`.
    pub(crate) argument: Option<&'a str>,
    /// The property that is delegated to it.
    pub(crate) property: Option<&'a str>,
    /// The names of the blocks around it, the outermost first.
    pub(crate) within: Vec<&'a str>,
}

impl Call<'_> {
    /// The function's own name, without what it is called on.
    pub(crate) fn function(&self) -> &str {
        self.name.rsplit('.').next().unwrap_or(self.name)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Token<'a> {
    /// A name, with those it is reached through: `tasks.register`.
    Word(&'a str),
    /// What a string holds.
    Text(&'a str),
    Mark(char),
}

/// Blocks whose content belongs to the block around them.
const TRANSPARENT: [&str; 7] = ["if", "else", "apply", "also", "let", "run", "with"];

/// Every call in `script`, in order.
pub(crate) fn calls(script: &str) -> Vec<Call<'_>> {
    let tokens = tokens(script);
    let mut found = Vec::new();
    // The function each open brace, and each open parenthesis, belongs to.
    let mut blocks: Vec<Option<&str>> = Vec::new();
    let mut arguments: Vec<Option<&str>> = Vec::new();
    // What a `{` or a `(` that comes next belongs to.
    let mut callee = None;
    let mut property = None;
    let mut at = 0;
    while let Some(&(line, token)) = tokens.get(at) {
        let next = |index: usize| tokens.get(index).map(|&(_, token)| token);
        at += 1;
        match token {
            Token::Word("by") => {
                property = at.checked_sub(2).and_then(|before| match tokens[before].1 {
                    Token::Word(name) => Some(name),
                    _ => None,
                });
            }
            Token::Word(name) => {
                let after = past_type_arguments(&tokens, at);
                let opens = matches!(next(after), Some(Token::Mark('(' | '{')));
                let argument = match (next(after), next(after + 1)) {
                    (Some(Token::Mark('(')), Some(Token::Text(text))) => Some(text),
                    (Some(Token::Word(task)), _) if name == "task" => Some(task),
                    _ => None,
                };
                let property = property.take();
                if opens || property.is_some() || (name == "task" && argument.is_some()) {
                    let within = blocks.iter().flatten().copied().filter(|block| !TRANSPARENT.contains(block)).collect();
                    found.push(Call { line, name, argument, property, within });
                }
                callee = opens.then_some(name);
                if opens {
                    at = after;
                }
            }
            Token::Mark('(') => arguments.push(callee.take()),
            Token::Mark(')') => callee = arguments.pop().flatten(),
            Token::Mark('{') => blocks.push(callee.take()),
            Token::Mark('}') => {
                blocks.pop();
                callee = None;
            }
            Token::Text(_) | Token::Mark(_) => callee = None,
        }
    }
    found
}

/// The index after the type arguments that begin at `at`, `<Copy>`, or `at`
/// itself where there are none.
fn past_type_arguments(tokens: &[(usize, Token)], at: usize) -> usize {
    let mut depth = 0usize;
    for (index, (_, token)) in tokens.iter().enumerate().skip(at) {
        match token {
            Token::Mark('<') => depth += 1,
            Token::Mark('>') if depth == 1 => return index + 1,
            Token::Mark('>') if depth > 1 => depth -= 1,
            Token::Word(_) | Token::Mark(',' | '*' | '?') if depth > 0 => {}
            _ => return at,
        }
    }
    at
}

/// The words, strings and marks of `script`, each with its line.
fn tokens(script: &str) -> Vec<(usize, Token<'_>)> {
    let is_word = |c: char| c.is_alphanumeric() || c == '_';
    let mut found = Vec::new();
    let mut line = 0;
    let mut at = 0;
    while let Some(first) = script[at..].chars().next() {
        let rest = &script[at..];
        let length = if rest.starts_with("//") {
            rest.find('\n').unwrap_or(rest.len())
        } else if rest.starts_with("/*") {
            rest.find("*/").map_or(rest.len(), |end| end + 2)
        } else if first == '"' || first == '\'' {
            let (text, length) = string(rest);
            found.push((line, Token::Text(text)));
            length
        } else if first == '`' {
            let end = rest[1..].find('`').map_or(rest.len(), |end| end + 1);
            found.push((line, Token::Word(&rest[1..end])));
            (end + 1).min(rest.len())
        } else if is_word(first) {
            let mut end = rest.find(|c| !is_word(c)).unwrap_or(rest.len());
            while let Some(more) = rest[end..].strip_prefix('.').filter(|more| more.starts_with(is_word)) {
                end += 1 + more.find(|c| !is_word(c)).unwrap_or(more.len());
            }
            found.push((line, Token::Word(&rest[..end])));
            end
        } else {
            if !first.is_whitespace() {
                found.push((line, Token::Mark(first)));
            }
            first.len_utf8()
        };
        line += rest[..length].matches('\n').count();
        at += length;
    }
    found
}

/// What the string that `text` begins with holds, and how long it is with its
/// quotes. Strings in its templates (`"${name("a")}"`) are part of it.
fn string(text: &str) -> (&str, usize) {
    let quote = &text[..1];
    let triple = quote.repeat(3);
    let quotes = if text.starts_with(&triple) { triple.as_str() } else { quote };
    let mut at = quotes.len();
    let mut braces = 0usize;
    while let Some(c) = text[at..].chars().next() {
        let rest = &text[at..];
        if braces == 0 && rest.starts_with(quotes) {
            return (&text[quotes.len()..at], at + quotes.len());
        }
        at += match c {
            '\\' if quotes.len() == 1 => 1 + rest[1..].chars().next().map_or(0, char::len_utf8),
            // One that is not closed on its line ends there.
            '\n' if quotes.len() == 1 => return (&text[quotes.len()..at], at),
            '$' if rest.starts_with("${") => {
                braces += 1;
                2
            }
            '{' if braces > 0 => {
                braces += 1;
                1
            }
            '}' if braces > 0 => {
                braces -= 1;
                1
            }
            '"' if braces > 0 => string(rest).1,
            _ => c.len_utf8(),
        };
    }
    (&text[quotes.len().min(text.len())..], text.len())
}

#[cfg(test)]
#[path = "script_test.rs"]
mod script_test;
