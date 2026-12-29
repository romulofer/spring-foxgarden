//! A parsed file, and what the names in it mean.

use std::ops::Range;

use fg_extension::{ImportKind, ProjectSource, Walk, WrittenImport, walk_tree};
use tree_sitter::{Node, Parser, Tree};

use crate::imports::{import_aliases, package_of};
use crate::written_imports::written_imports;
use crate::{JAVA, KOTLIN, kotlin_grammar};

pub(super) const TYPE_DECLARATIONS: &[&str] = &[
    "class_declaration", "interface_declaration", "enum_declaration", "record_declaration", "annotation_type_declaration",
    "object_declaration", "type_alias",
];

pub(super) struct Source<'a> {
    /// Which of the request's files it is.
    pub index: usize,
    pub language: &'static str,
    pub text: &'a str,
    pub tree: Tree,
    pub package: String,
    imports: Vec<WrittenImport>,
    /// What is imported under another name: the path and that name.
    aliases: Vec<(String, String)>,
    /// The types declared outside of others, and those inside.
    outer: Vec<&'a str>,
    inner: Vec<&'a str>,
}

/// Those of `files` in Java or Kotlin, parsed on as many threads as there are
/// cores.
pub(super) fn parsed(files: &[ProjectSource]) -> Vec<Source<'_>> {
    let known: Vec<(usize, &ProjectSource)> = files.iter().enumerate().filter(|(_, file)| super::is_parsed(file)).collect();
    let workers = std::thread::available_parallelism().map_or(1, usize::from);
    let chunk = known.len().div_ceil(workers).max(1);
    std::thread::scope(|scope| {
        let parse_all = |chunk: Vec<(usize, _)>| chunk.into_iter().filter_map(|(index, file)| Source::parse(index, file)).collect::<Vec<_>>();
        let threads: Vec<_> = known.chunks(chunk).map(|chunk| chunk.to_vec()).map(|chunk| scope.spawn(move || parse_all(chunk))).collect();
        threads.into_iter().flat_map(|thread| thread.join().unwrap_or_default()).collect()
    })
}

impl<'a> Source<'a> {
    fn parse(index: usize, file: &'a ProjectSource) -> Option<Self> {
        let (language, grammar) = match file.language_id? {
            JAVA => (JAVA, tree_sitter_java::LANGUAGE),
            KOTLIN => (KOTLIN, kotlin_grammar::LANGUAGE),
            _ => return None,
        };
        let mut parser = Parser::new();
        parser.set_language(&grammar.into()).ok()?;
        let text = file.text.as_str();
        let tree = parser.parse(text, None)?;
        let root = tree.root_node();
        let package = package_of(root, text).unwrap_or_default().replace('`', "");
        let aliases = import_aliases(root, text, language);
        let imports = written_imports(language, &tree, text);
        let (mut outer, mut inner) = (Vec::new(), Vec::new());
        walk_tree(root, |node, _| {
            if TYPE_DECLARATIONS.contains(&node.kind())
                && let Some(name) = declared_name(node)
            {
                let name = &text[name.byte_range()];
                if is_outermost(node) { outer.push(name) } else { inner.push(name) }
            }
            Walk::Descend
        });
        Some(Self { index, language, text, package, imports, aliases, outer, inner, tree })
    }

    pub fn text_of(&self, node: Node) -> &'a str {
        &self.text[node.byte_range()]
    }

    /// Whether it is where the type `package.name` is declared.
    pub fn declares(&self, package: &str, name: &str) -> bool {
        self.package == package && self.outer.contains(&name)
    }

    pub fn declares_inside(&self, name: &str) -> bool {
        self.inner.contains(&name)
    }

    pub fn is_alias(&self, name: &str) -> bool {
        self.aliases.iter().any(|(_, alias)| alias == name)
    }

    /// The path under which it imports `name` alone.
    pub fn import_of(&self, name: &str) -> Option<&str> {
        let paths = self.imports.iter().filter(|import| !import.is_whole && import.kind != ImportKind::StaticMember);
        let mut of_name = paths.map(|import| import.path.as_str()).filter(|path| path.rsplit('.').next() == Some(name));
        of_name.find(|path| !self.aliases.iter().any(|(aliased, _)| aliased == path))
    }

    pub fn is_in_import(&self, byte: usize) -> bool {
        self.imports.iter().any(|import| import.range.contains(&byte))
    }

    /// The packages it imports whole.
    pub fn whole_imports(&self) -> impl Iterator<Item = &str> {
        self.imports.iter().filter(|import| import.is_whole && import.kind != ImportKind::StaticMember).map(|import| import.path.as_str())
    }

    /// Whether Java knows functions of this Kotlin file by the name the file has.
    pub fn has_functions(&self) -> bool {
        if self.language != KOTLIN || self.text.contains("@file:JvmName") {
            return false;
        }
        let root = self.tree.root_node();
        let mut cursor = root.walk();
        root.children(&mut cursor).any(|child| matches!(child.kind(), "function_declaration" | "property_declaration"))
    }

    /// The name at `byte`, or right before it.
    pub fn name_at(&self, byte: usize) -> Option<Node<'_>> {
        let root = self.tree.root_node();
        let at = |byte: usize| root.descendant_for_byte_range(byte, byte).filter(|node| is_name_node(*node));
        at(byte).or_else(|| at(byte.checked_sub(1)?))
    }

    /// The names in it, each by its node.
    pub fn each_name<'t>(&'t self, mut visit: impl FnMut(Node<'t>, &'a str)) {
        walk_tree(self.tree.root_node(), |node, _| {
            if is_name_node(node) {
                visit(node, &self.text[node.byte_range()]);
            }
            Walk::Descend
        });
    }

    /// What is written before `node`, spaces left out.
    pub fn before(&self, node: Node) -> &'a str {
        self.text[..node.start_byte()].trim_end()
    }

    /// Whether `node` is a member of what comes before it.
    pub fn is_member(&self, node: Node) -> bool {
        let before = std::iter::successors(node.prev_sibling(), |node| node.prev_sibling()).find(|before| !before.is_extra());
        before.is_some_and(|before| matches!(before.kind(), "." | "?." | "::"))
    }

    /// The names before `node` with a `.` behind each: `a.b` for the `C` of
    /// `a.b.C`. `None` where there are none, or something else is there too.
    pub fn qualifier(&self, node: Node) -> Option<String> {
        let mut names: Vec<&str> = Vec::new();
        let mut rest = self.before(node);
        while let Some(before) = rest.strip_suffix('.') {
            let before = before.trim_end();
            let start = before.trim_end_matches(is_name_part).len();
            if start == before.len() {
                return None;
            }
            names.push(&before[start..]);
            rest = before[..start].trim_end();
        }
        names.reverse();
        (!names.is_empty() && !rest.ends_with("::")).then(|| names.join("."))
    }

    /// Whether it names some type `name`, by an import or without a package.
    pub fn uses_type_named(&self, name: &str) -> bool {
        let is_imported = self.imports.iter().any(|import| !import.is_whole && import.path.rsplit('.').next() == Some(name));
        let mut is_used = is_imported || self.is_alias(name) || self.outer.contains(&name) || self.inner.contains(&name);
        self.each_name(|node, text| is_used |= text == name && !self.is_member(node) && super::references::may_be_a_type(self, node));
        is_used
    }
}

pub(super) fn is_name_node(node: Node) -> bool {
    matches!(node.kind(), "identifier" | "type_identifier")
}

pub(super) fn is_name_part(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '$')
}

/// The name a declaration of a type gives it.
pub(super) fn declared_name(node: Node) -> Option<Node> {
    let field = if node.kind() == "type_alias" { "type" } else { "name" };
    node.child_by_field_name(field)
}

fn is_outermost(declaration: Node) -> bool {
    !around(declaration).any(|node| node.kind().ends_with("_body") || node.kind() == "block")
}

/// The type whose declaration `node` is in, or is the name of.
pub(super) fn enclosing_type(node: Node) -> Option<Node> {
    around(node).find(|node| TYPE_DECLARATIONS.contains(&node.kind()) || matches!(node.kind(), "companion_object" | "object_literal"))
}

/// The first name right in `node`: that of a Kotlin parameter or variable.
pub(super) fn first_name(node: Node) -> Option<Node> {
    (0..node.named_child_count()).filter_map(|at| node.named_child(at as u32)).find(|child| is_name_node(*child))
}

/// The annotations of a declaration.
pub(super) fn annotations(declaration: Node<'_>) -> Vec<Node<'_>> {
    // Those of a Kotlin function's parameter are written before it in the tree.
    let before = declaration.prev_named_sibling().filter(|before| before.kind() == "parameter_modifiers");
    let modifiers = named_children(declaration).filter(|child| child.kind() == "modifiers").chain(before);
    modifiers.flat_map(named_children).filter(|child| matches!(child.kind(), "annotation" | "marker_annotation")).collect()
}

fn named_children(node: Node<'_>) -> impl Iterator<Item = Node<'_>> {
    (0..node.named_child_count()).filter_map(move |at| node.named_child(at as u32))
}

/// `Column` of `@field:jakarta.persistence.Column(name = "a")`.
pub(super) fn annotation_name(text: &str) -> &str {
    let written = text.trim_start_matches('@').split('(').next().unwrap_or_default().trim();
    written.rsplit(['.', ':']).next().unwrap_or(written)
}

/// The nodes around `node`, the nearest first.
pub(super) fn around(node: Node<'_>) -> impl Iterator<Item = Node<'_>> {
    std::iter::successors(node.parent(), |node| node.parent())
}

/// What `call` calls: `getBean` of `context.getBean("a")`.
pub(super) fn called_name<'a>(call: Node, text: &'a str) -> Option<&'a str> {
    let called = match call.kind() {
        "method_invocation" => call.child_by_field_name("name")?,
        "object_creation_expression" => call.child_by_field_name("type")?,
        "call_expression" | "constructor_invocation" => call.named_child(0)?,
        _ => return None,
    };
    let written = text[called.byte_range()].split('<').next()?;
    written.trim().rsplit(['.', ':']).next()
}

/// Where `word` is in `text`, whole: not a part of a longer name.
pub(super) fn whole_words<'t>(text: &'t str, word: &'t str) -> impl Iterator<Item = Range<usize>> + 't {
    text.match_indices(word).map(|(start, _)| start..start + word.len()).filter(move |range| {
        !text[..range.start].ends_with(is_name_part) && !text[range.end..].starts_with(is_name_part)
    })
}
