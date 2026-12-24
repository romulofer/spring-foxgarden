//! What is written before a `.`, link by link: `foo`, `bar` and `baz(1)` of
//! `foo.bar.baz(1).`. An index is a call of `get`, as it is in Kotlin.
//!
//! Read backwards from the text rather than off the tree: a `.` still being
//! typed often leaves the tree around it broken. The tree only tells which
//! characters are in a comment or a string.

use std::ops::Range;

use tree_sitter::{Node, Tree};

/// One link of a chain.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Link<'a> {
    /// Empty for an expression in parentheses or a string.
    pub name: &'a str,
    /// Where the name starts, or an index's `[`.
    pub start: usize,
    /// How many arguments follow the name; `None` when it is not called.
    pub arguments: Option<usize>,
    /// Where each of them is.
    pub given: Vec<Range<usize>>,
}

/// Brackets and what is between them.
struct Bracket {
    open: usize,
    given: Vec<Range<usize>>,
}

/// The links of the chain that ends at `end`, first to last. `None` when one
/// of them is something else, such as a literal.
pub(crate) fn chain_before<'a>(tree: &Tree, source: &'a str, end: usize) -> Option<Vec<Link<'a>>> {
    let text = Text { tree, source };
    let mut links = Vec::new();
    let mut end = Some(end);
    while let Some(link_end) = end {
        let link = text.link(link_end)?;
        // `items` comes right before the `[` of `items[0]`.
        end = if source[link.start..].starts_with('[') { Some(link.start) } else { text.dot_before(link.start) };
        links.push(link);
    }
    links.reverse();
    Some(links)
}

/// The links of what is called by the parenthesis at `open`, the last of them
/// its name: `foo` and `bar` of `foo.<Order>bar(`.
pub(crate) fn callee_before<'a>(tree: &Tree, source: &'a str, open: usize) -> Option<Vec<Link<'a>>> {
    let end = Text { tree, source }.skip_blanks(open);
    let links = chain_before(tree, source, before_type_arguments(&source[..end]))?;
    let first = links.first()?.start;
    let owner = &source[..before_type_arguments(&source[..first])];
    let Some(owner) = owner.strip_suffix('.').filter(|_| owner.len() < first) else {
        return Some(links);
    };
    let mut whole = chain_before(tree, source, owner.len())?;
    whole.extend(links);
    Some(whole)
}

/// Whether the word `new` comes right before `start`.
pub(crate) fn is_after_new(source: &str, start: usize) -> bool {
    let before = source[..start].trim_end();
    before.len() < start
        && before
            .strip_suffix("new")
            .is_some_and(|before| !before.ends_with(is_identifier_char))
}

pub(crate) fn is_identifier_char(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '$')
}

struct Text<'t, 'a> {
    tree: &'t Tree,
    source: &'a str,
}

impl<'a> Text<'_, 'a> {
    /// The link that ends at `end`, blanks and Kotlin's `?` or `!!` aside.
    fn link(&self, end: usize) -> Option<Link<'a>> {
        let end = self.skip_blanks(end);
        let written = self.source[..end].trim_end_matches(['?', '!']);
        if let Some(index) = self.open_bracket(written.len(), '[', ']') {
            let arguments = Some(index.given.len()).filter(|count| *count > 0)?;
            return Some(Link { name: "get", start: index.open, arguments: Some(arguments), given: index.given });
        }
        if written.ends_with('"') {
            // The quote is a node of its own, in the string's.
            let mut node = self.node_before(written.len())?;
            while let Some(parent) = node.parent().filter(|parent| parent.kind().contains("string")) {
                node = parent;
            }
            let is_string = node.kind().contains("string") && node.end_byte() == written.len();
            return is_string.then_some(Link { name: "", start: node.start_byte(), arguments: None, given: Vec::new() });
        }
        // Kotlin's lambda after the parentheses, or without them.
        let lambda = self.open_bracket(written.len(), '{', '}').map(|lambda| lambda.open..written.len());
        let call_end = lambda.as_ref().map_or(written.len(), |lambda| self.skip_blanks(lambda.start));
        let is_group_possible = lambda.is_none();
        let (name_end, given) = match self.open_bracket(call_end, '(', ')') {
            Some(call) => (call.open, Some(call.given.into_iter().chain(lambda).collect::<Vec<_>>())),
            None => (call_end, lambda.map(|lambda| vec![lambda])),
        };
        let arguments = given.as_ref().map(Vec::len);
        let name_end = if arguments.is_some() { before_type_arguments(&self.source[..name_end]) } else { name_end };
        let start = self.source[..name_end].trim_end_matches(is_identifier_char).len();
        let name = &self.source[start..name_end];
        let is_name = !name.is_empty() && !name.starts_with(|c: char| c.is_ascii_digit());
        // The start of a string or a comment's last word is not a name.
        let is_code = self.text_node_at(start).is_none();
        let is_group = name.is_empty() && arguments.is_some() && is_group_possible;
        ((is_name || is_group) && is_code).then(|| Link { name, start, arguments, given: given.unwrap_or_default() })
    }

    /// Where the `.` that joins the link at `start` to one before it is.
    fn dot_before(&self, start: usize) -> Option<usize> {
        let before = self.source[..self.skip_blanks(start)].strip_suffix('.')?;
        // `1..count` is a range.
        (!before.ends_with('.')).then_some(before.len())
    }

    /// `end` moved before the blanks and comments that end there.
    fn skip_blanks(&self, end: usize) -> usize {
        let mut end = end;
        loop {
            end = self.source[..end].trim_end().len();
            match self.node_before(end) {
                Some(node) if is_comment(node.kind()) && node.start_byte() < end => end = node.start_byte(),
                _ => return end,
            }
        }
    }

    /// The arguments between an `open` and the `close` that ends at `end`.
    fn open_bracket(&self, end: usize, open: char, close: char) -> Option<Bracket> {
        if !self.source[..end].ends_with(close) || self.text_node_at(end - 1).is_some() {
            return None;
        }
        let (mut depth, mut at) = (0usize, end);
        // The last one first.
        let (mut given, mut given_end) = (Vec::new(), end - close.len_utf8());
        while let Some(c) = self.source[..at].chars().next_back() {
            let start = at - c.len_utf8();
            if matches!(c, '(' | ')' | '[' | ']' | '{' | '}' | ',')
                && let Some(text) = self.text_node_at(start)
            {
                at = text.start_byte();
                continue;
            }
            match c {
                ')' | ']' | '}' => depth += 1,
                '(' | '[' | '{' => depth -= 1,
                ',' if depth == 1 => {
                    given.push(self.trimmed(at..given_end));
                    given_end = start;
                }
                _ => {}
            }
            if depth == 0 {
                let first = self.trimmed(at..given_end);
                if !(given.is_empty() && first.is_empty()) {
                    given.push(first);
                }
                given.reverse();
                return (c == open).then_some(Bracket { open: start, given });
            }
            at = start;
        }
        None
    }

    /// `range` without the blanks around it.
    fn trimmed(&self, range: Range<usize>) -> Range<usize> {
        let written = &self.source[range.clone()];
        let start = range.start + written.len() - written.trim_start().len();
        start..start + written.trim().len()
    }

    /// The whole string or comment the character at `byte` is in.
    fn text_node_at(&self, byte: usize) -> Option<Node<'_>> {
        let mut node = self.tree.root_node().descendant_for_byte_range(byte, byte + 1)?;
        if !is_text_node(node.kind()) {
            return None;
        }
        while let Some(parent) = node.parent().filter(|parent| is_text_node(parent.kind())) {
            node = parent;
        }
        Some(node)
    }

    fn node_before(&self, end: usize) -> Option<Node<'_>> {
        let start = end - self.source[..end].chars().next_back()?.len_utf8();
        self.tree.root_node().descendant_for_byte_range(start, end)
    }
}

fn is_comment(kind: &str) -> bool {
    kind.contains("comment")
}

fn is_text_node(kind: &str) -> bool {
    is_comment(kind) || kind.contains("string") || kind.contains("character") || kind.contains("escape")
}

/// The end of the name before a call's type arguments: of `Box` in
/// `new Box<Foo>(`. The whole of `before` when it has none.
fn before_type_arguments(before: &str) -> usize {
    if !before.ends_with('>') || before.ends_with("->") {
        return before.len();
    }
    let mut depth = 0usize;
    for (start, c) in before.char_indices().rev() {
        match c {
            '>' => depth += 1,
            '<' if depth == 1 => return start,
            '<' => depth -= 1,
            c if is_identifier_char(c) || c.is_whitespace() || matches!(c, '.' | ',' | '?' | '&' | '[' | ']' | '*') => {}
            _ => break,
        }
    }
    before.len()
}

#[cfg(test)]
#[path = "receiver_chain_test.rs"]
mod receiver_chain_test;
