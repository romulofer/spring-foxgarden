//! Making a name resolve in a Java or Kotlin file: which `import`s the file
//! already has, and where a new one belongs, alphabetically.
//!
//! Spring-annotation auto-import is the consumer: accepting `@Component`
//! has to add `import org.springframework.stereotype.Component` unless it is
//! already there. The editor splices whatever edit `import_edit` returns and
//! knows nothing about statements, terminators or `package` lines.

use std::ops::Range;

use fg_extension::ImportEdit;
use tree_sitter::{Node, Tree};

use crate::kotlin_library;
use crate::{JAVA, KOTLIN};

/// The node kind of one import statement in `language_id`'s grammar. Both
/// are always direct children of the root node, never nested.
fn import_kind(language_id: &str) -> Option<&'static str> {
    match language_id {
        JAVA => Some("import_declaration"),
        KOTLIN => Some("import"),
        _ => None,
    }
}

/// One `import` statement already in the file, in document order.
#[derive(Debug, Clone, PartialEq, Eq)]
struct ExistingImport {
    /// The imported path, with any Java `static` prefix and the language's
    /// own statement terminator (`;` for Java, none for Kotlin) stripped —
    /// e.g. `"org.springframework.stereotype.Component"`, not `"import
    /// org.springframework.stereotype.Component;"`. An aliased Kotlin import
    /// (`import x.Y as Z`) is kept as-is, `"x.Y as Z"` — rare enough for
    /// Spring annotations that it is not special-cased.
    path: String,
    /// Java's `import static`.
    is_static: bool,
    /// The whole statement's byte range (including Java's trailing `;`, not
    /// including a trailing newline).
    byte_range: Range<usize>,
}

/// Every `import` statement directly in `root`, a file's whole tree, in document order.
/// Empty for a language with no import vocabulary or a file with none.
fn existing_imports(root: Node, source: &str, language_id: &str) -> Vec<ExistingImport> {
    let Some(kind) = import_kind(language_id) else {
        return Vec::new();
    };

    let mut cursor = root.walk();
    root.children(&mut cursor)
        .filter(|child| child.kind() == kind)
        .map(|child| {
            let text = &source[child.byte_range()];
            let after_import = strip_keyword(text, "import");
            ExistingImport {
                path: import_path_text(text).to_string(),
                is_static: strip_keyword(after_import, "static") != after_import,
                byte_range: child.byte_range(),
            }
        })
        .collect()
}

/// The dotted path of every import in the file, `.*` included.
pub(crate) fn imported_paths(root: Node, source: &str, language_id: &str) -> Vec<String> {
    existing_imports(root, source, language_id)
        .into_iter()
        .map(|import| import.path)
        .collect()
}

/// What the file imports under another name, each path with that name.
pub(crate) fn import_aliases(root: Node, source: &str, language_id: &str) -> Vec<(String, String)> {
    let paths = imported_paths(root, source, language_id).into_iter();
    paths.filter_map(|path| path.split_once(" as ").map(|(path, name)| (path.trim().to_string(), name.trim().to_string()))).collect()
}

/// Strips `import`/`import static`'s own keyword(s) and any trailing
/// `;`/whitespace from a raw statement's text, leaving just the dotted path.
fn import_path_text(text: &str) -> &str {
    let text = strip_keyword(text, "import");
    let text = strip_keyword(text, "static");
    text.trim_end_matches(';').trim()
}

/// `text` without a leading `keyword`, only when it is the whole word — a
/// package that merely starts with the same letters (`staticfiles`,
/// `statistics`) is part of the path, not a modifier.
fn strip_keyword<'a>(text: &'a str, keyword: &str) -> &'a str {
    match text.strip_prefix(keyword) {
        Some(rest) if rest.starts_with(char::is_whitespace) => rest.trim_start(),
        _ => text,
    }
}

/// Where a new `path` belongs among `existing` (assumed in document order,
/// not necessarily sorted — a caller inserting one import into an otherwise
/// unsorted block still lands it in the *locally* correct alphabetical slot,
/// without re-sorting the file's existing imports, which isn't its job).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ImportInsertion {
    /// `path` is already imported, by itself or with its whole package, or
    /// another type of its name is and the two could not both be — nothing
    /// to insert.
    AlreadyImported,
    /// Insert immediately before this existing import's start byte — the
    /// first one (in document order) whose own path sorts after `path`.
    Before(usize),
    /// No existing import sorts after `path` — insert immediately after this
    /// last existing import's end byte. `0` when there are no imports at
    /// all; the caller decides the real anchor.
    AfterLast(usize),
}

/// Pure string comparison: a wildcard covers `path` when it is of the same
/// package (or class, for a static one).
fn import_insertion(existing: &[ExistingImport], path: &str) -> ImportInsertion {
    let (package, name) = path.rsplit_once('.').unwrap_or(("", path));
    // Methods of one name may come from several classes, types may not.
    let is_type = name.starts_with(char::is_uppercase);
    let covers = |import: &ExistingImport| match import.path.rsplit_once(['.', ' ']) {
        Some((of, "*")) => of == package,
        Some((_, imported)) if is_type => imported == name,
        _ => import.path == path,
    };
    if existing.iter().any(covers) {
        return ImportInsertion::AlreadyImported;
    }
    match existing.iter().find(|e| e.path.as_str() > path) {
        Some(next) => ImportInsertion::Before(next.byte_range.start),
        None => ImportInsertion::AfterLast(existing.last().map_or(0, |last| last.byte_range.end)),
    }
}

/// Whether `qualified_name` is a class's method (`Assertions.assertThat`), by
/// the usual capitals: a class has one, a method and a package have none.
fn names_a_method(qualified_name: &str) -> bool {
    let mut parts = qualified_name.rsplit('.');
    let mut starts_with = |is: fn(char) -> bool| parts.next().is_some_and(|part| part.starts_with(is));
    starts_with(char::is_lowercase) && starts_with(char::is_uppercase)
}

/// Those of Kotlin itself, then Java's.
const KOTLINS_PACKAGES: [&str; kotlin_library::PACKAGES.len() + 1] = {
    let mut all = ["java.lang"; kotlin_library::PACKAGES.len() + 1];
    let mut at = 0;
    while at < kotlin_library::PACKAGES.len() {
        all[at] = kotlin_library::PACKAGES[at];
        at += 1;
    }
    all
};

/// The packages every file in `language_id` can use without an import.
pub(crate) fn known_packages(language_id: &str) -> &'static [&'static str] {
    match language_id {
        JAVA => &["java.lang"],
        KOTLIN => &KOTLINS_PACKAGES,
        _ => &[],
    }
}

/// The edit that imports `qualified_name` into `source`, or `None` when it
/// already is, `source` is of the same package, every file knows it or
/// `language_id` is not a JVM language. A class's method gets
/// Java's `import static`. Static imports and the others are kept in blocks of
/// their own, each in order.
pub fn import_edit(tree: &Tree, source: &str, language_id: &str, qualified_name: &str) -> Option<ImportEdit> {
    import_kind(language_id)?;
    let is_known = |package: &str| Some(package) == package_of(tree.root_node(), source) || known_packages(language_id).contains(&package);
    if qualified_name.rsplit_once('.').is_some_and(|(package, _)| is_known(package)) {
        return None;
    }
    // What is in no package is there for the files that are in none either, and
    // Java has no import of it.
    if !qualified_name.contains('.') && (language_id == JAVA || package_of(tree.root_node(), source).is_none()) {
        return None;
    }
    let is_static = language_id == JAVA && names_a_method(qualified_name);
    let (alike, others): (Vec<_>, Vec<_>) =
        existing_imports(tree.root_node(), source, language_id).into_iter().partition(|import| import.is_static == is_static);

    let statement = match language_id {
        JAVA if is_static => format!("import static {qualified_name};"),
        JAVA => format!("import {qualified_name};"),
        _ => format!("import {qualified_name}"),
    };

    let (byte, text) = match (import_insertion(&alike, qualified_name), others.last()) {
        (ImportInsertion::AlreadyImported, _) => return None,
        (ImportInsertion::Before(byte), _) => (byte, format!("{statement}\n")),
        (ImportInsertion::AfterLast(byte), _) if !alike.is_empty() => (byte, format!("\n{statement}")),
        // The first of its block.
        (ImportInsertion::AfterLast(_), Some(last)) => (last.byte_range.end, format!("\n\n{statement}")),
        (ImportInsertion::AfterLast(_), None) => first_import_insertion_point(tree, &statement),
    };
    Some(ImportEdit { byte, text })
}

/// The package the file says it is of.
pub(crate) fn package_of<'a>(root: Node, source: &'a str) -> Option<&'a str> {
    let mut cursor = root.walk();
    let declaration = root.children(&mut cursor).find(|child| matches!(child.kind(), "package_declaration" | "package_header"))?;
    // An annotation may come before Java's.
    let mut cursor = declaration.walk();
    let name = declaration.named_children(&mut cursor).filter(|part| !part.is_extra()).last()?;
    Some(&source[name.byte_range()])
}

/// Where to put the file's very first import: right after the `package`
/// declaration (Java `package_declaration`, Kotlin `package_header` — both,
/// like an import itself, always a direct child of the root node), or at the
/// very start of the file if there's no package declaration either (an
/// unusual but valid default-package Java file).
fn first_import_insertion_point(tree: &Tree, statement: &str) -> (usize, String) {
    let mut cursor = tree.root_node().walk();
    let package_end = tree
        .root_node()
        .children(&mut cursor)
        .find(|child| matches!(child.kind(), "package_declaration" | "package_header"))
        .map(|node| node.end_byte());

    match package_end {
        Some(byte) => (byte, format!("\n\n{statement}")),
        None => (0, format!("{statement}\n\n")),
    }
}

#[cfg(test)]
#[path = "imports_test.rs"]
mod imports_test;
