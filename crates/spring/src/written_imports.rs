//! The `import`s of a Java or Kotlin file, for those that name nothing, or what
//! they cannot import, to be marked.

use fg_extension::{ImportKind, SaveEdit, WrittenImport};
use tree_sitter::{Node, Tree};

use crate::{JAVA, KOTLIN};

const STATIC: &str = "static ";

pub fn written_imports(language_id: &str, tree: &Tree, source: &str) -> Vec<WrittenImport> {
    let kind = match language_id {
        JAVA => "import_declaration",
        KOTLIN => "import",
        _ => return Vec::new(),
    };
    let root = tree.root_node();
    let mut cursor = root.walk();
    let imports = root.children(&mut cursor).filter(|node| node.kind() == kind && !node.has_error());
    imports.filter_map(|import| written_import(language_id, import, source)).collect()
}

fn written_import(language_id: &str, import: Node, source: &str) -> Option<WrittenImport> {
    let mut cursor = import.walk();
    let parts: Vec<Node> = import.children(&mut cursor).collect();
    let named = parts.iter().find(|part| matches!(part.kind(), "scoped_identifier" | "identifier" | "qualified_identifier"))?;
    let path = source[named.byte_range()].replace('`', "");
    // A comment or a line break in it.
    if path.contains(|c: char| c.is_whitespace() || c == '/') {
        return None;
    }
    let is_static = parts.iter().find(|part| part.kind() == "static");
    let (kind, switch) = match (language_id, is_static) {
        (JAVA, Some(word)) => (ImportKind::StaticMember, Some(SaveEdit { start: word.start_byte(), end: named.start_byte(), text: String::new() })),
        (JAVA, None) => (ImportKind::Type, Some(SaveEdit::insert(named.start_byte(), STATIC))),
        _ => (ImportKind::Any, None),
    };
    let is_whole = parts.iter().any(|part| matches!(part.kind(), "asterisk" | "*"));
    Some(WrittenImport { path, range: named.byte_range(), is_whole, kind, switch })
}

#[cfg(test)]
#[path = "written_imports_test.rs"]
mod written_imports_test;
