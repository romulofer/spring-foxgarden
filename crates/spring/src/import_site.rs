//! Where in a Java or Kotlin file the path of an `import` is written, for the
//! packages and types completion offers there. Told from the line: an import
//! that is not finished has no node of its own.

use fg_extension::ImportSite;
use tree_sitter::Tree;

use crate::{JAVA, KOTLIN};

/// In whose lines nothing is imported.
const TEXT: &[&str] = &["line_comment", "block_comment", "string_literal", "multiline_string_literal"];

pub fn import_site(language_id: &str, tree: &Tree, source: &str, byte: usize) -> Option<ImportSite> {
    if !matches!(language_id, JAVA | KOTLIN) {
        return None;
    }
    let line_start = source[..byte].rfind('\n').map_or(0, |at| at + 1);
    let line = source[line_start..byte].trim_start();
    let path = after_word(line, "import")?;
    let of_members = after_word(path, "static").filter(|_| language_id == JAVA);
    let path_of_members = of_members.is_some();
    let path = of_members.unwrap_or(path);
    let is_path = path.chars().all(|c| c.is_alphanumeric() || matches!(c, '_' | '.' | '`'));
    if !is_path || path.starts_with('.') || path.contains("..") || is_text(tree, byte - line.len()) {
        return None;
    }
    let (within, name) = path.rsplit_once('.').unwrap_or(("", path));
    let rest = source[byte..].lines().next().unwrap_or_default();
    let ending = if language_id == JAVA && rest.trim().is_empty() { ";" } else { "" };
    Some(ImportSite { within: within.replace('`', ""), start: byte - name.len(), of_members: path_of_members, ending })
}

/// What follows `word` at the start of `line`, when it is a word there.
fn after_word<'a>(line: &'a str, word: &str) -> Option<&'a str> {
    let rest = line.strip_prefix(word)?;
    rest.starts_with([' ', '\t']).then(|| rest.trim_start())
}

fn is_text(tree: &Tree, byte: usize) -> bool {
    let node = tree.root_node().descendant_for_byte_range(byte, byte);
    std::iter::successors(node, |node| node.parent()).any(|node| TEXT.contains(&node.kind()))
}

#[cfg(test)]
#[path = "import_site_test.rs"]
mod import_site_test;
