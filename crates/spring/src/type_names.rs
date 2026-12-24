//! How this extension names a type to the editor and finds it again: by its
//! name (`Foo`), by its path when it sits in another (`Foo.Builder`), or, for
//! one without a name, by its node kind and place (`object_literal@120`),
//! which is good for the same source alone.

use fg_extension::{Walk, walk_tree};
use tree_sitter::{Node, Tree};

/// The node kinds that declare a type in one language.
pub(crate) struct TypeKinds {
    pub named: &'static [&'static str],
    /// The nodes whose body is a type without a name.
    pub unnamed: &'static [&'static str],
}

pub(crate) const JAVA_TYPES: TypeKinds = TypeKinds {
    named: &[
        "class_declaration",
        "interface_declaration",
        "enum_declaration",
        "record_declaration",
        "annotation_type_declaration",
    ],
    unnamed: &["object_creation_expression", "enum_constant"],
};

pub(crate) const KOTLIN_TYPES: TypeKinds = TypeKinds {
    named: &["class_declaration", "object_declaration", "type_alias"],
    unnamed: &["companion_object", "object_literal", "enum_entry"],
};

/// What comes before a type's name where it is declared, in either language.
const DECLARING: &[&str] = &["class", "interface", "enum", "record", "object", "typealias"];

impl TypeKinds {
    fn is_named(&self, node: Node) -> bool {
        self.named.contains(&node.kind())
    }

    /// What `this` means at `node`: the named type around it, or the unnamed
    /// one whose body it is in. (The arguments of `new Base(this) { }` are
    /// still the outer type's.)
    pub fn around<'a>(&self, node: Node<'a>) -> Option<Node<'a>> {
        let mut node = node;
        loop {
            if self.is_named(node) {
                return Some(node);
            }
            let parent = node.parent()?;
            if node.kind() == "class_body" && self.unnamed.contains(&parent.kind()) {
                return Some(parent);
            }
            node = parent;
        }
    }

    /// `type_node`'s path of names, or its kind and place when it has none.
    pub fn name_of(&self, type_node: Node, source: &str) -> Option<String> {
        if !self.is_named(type_node) {
            return Some(format!("{}@{}", type_node.kind(), type_node.start_byte()));
        }
        let mut names = vec![declared_name(type_node, source)?];
        let mut node = type_node;
        while let Some(outer) = self.named_around(node) {
            names.push(declared_name(outer, source)?);
            node = outer;
        }
        names.reverse();
        Some(names.join("."))
    }

    /// The type `name` stands for. A path may leave out its outermost types.
    pub fn find<'a>(&self, tree: &'a Tree, source: &str, name: &str) -> Option<Node<'a>> {
        let Some((kind, start)) = self.place(name) else {
            return self.find_named(tree, source, name);
        };
        let mut found = None;
        walk_tree(tree.root_node(), |node, _| {
            if node.start_byte() > start || node.end_byte() <= start {
                return Walk::Skip;
            }
            if node.kind() == kind && node.start_byte() == start {
                found = Some(node);
                return Walk::Stop;
            }
            Walk::Descend
        });
        found
    }

    /// The type at the path `path`. Looked for where the text has its name: one
    /// typed character asks for many, and a walk through the tree of a long
    /// file takes milliseconds.
    fn find_named<'a>(&self, tree: &'a Tree, source: &str, path: &str) -> Option<Node<'a>> {
        let name = path.rsplit('.').next().filter(|name| !name.is_empty())?;
        // A comment may come between them.
        let is_declared = |before: &str| {
            let before = before.trim_end();
            before.ends_with("*/") || DECLARING.iter().any(|keyword| before.ends_with(keyword))
        };
        let mut places = source.match_indices(name).filter(|(start, _)| is_declared(&source[..*start]));
        places.find_map(|(start, _)| {
            let written = tree.root_node().descendant_for_byte_range(start, start + name.len())?;
            let declaration = written.parent().filter(|parent| self.is_named(*parent))?;
            let is_its_name = name_node(declaration) == Some(written);
            Some(declaration).filter(|declaration| is_its_name && self.is_at_path(*declaration, source, path))
        })
    }

    /// The node kind and start of a type named by its place.
    fn place(&self, name: &str) -> Option<(&'static str, usize)> {
        let (kind, start) = name.split_once('@')?;
        let kind = self.unnamed.iter().copied().find(|unnamed| *unnamed == kind)?;
        Some((kind, start.parse().ok()?))
    }

    fn is_at_path(&self, type_node: Node, source: &str, path: &str) -> bool {
        let mut type_node = Some(type_node);
        path.rsplit('.').all(|name| {
            let Some(node) = type_node else {
                return false;
            };
            type_node = self.named_around(node);
            declared_name(node, source).as_deref() == Some(name)
        })
    }

    /// The nearest named type around `node`, itself left out.
    fn named_around<'a>(&self, node: Node<'a>) -> Option<Node<'a>> {
        let mut node = node.parent()?;
        while !self.is_named(node) {
            node = node.parent()?;
        }
        Some(node)
    }
}

pub(crate) fn declared_name(declaration: Node, source: &str) -> Option<String> {
    Some(source[name_node(declaration)?.byte_range()].to_string())
}

fn name_node(declaration: Node) -> Option<Node> {
    // The grammar has another name for that of Kotlin's `typealias`.
    let field = if declaration.kind() == "type_alias" { "type" } else { "name" };
    declaration.child_by_field_name(field)
}

/// The type that Kotlin's `typealias` stands for.
pub(crate) fn aliased(declaration: Node) -> Option<Node> {
    if declaration.kind() != "type_alias" {
        return None;
    }
    let mut cursor = declaration.walk();
    let after = declaration.children(&mut cursor).skip_while(|child| child.kind() != "=").skip(1);
    after.into_iter().find(|child| !child.is_extra())
}

/// A written type without its type arguments, package and `?`: `Foo.Builder`
/// of `com.example.Foo.Builder<String>`. A part with a capital is a type.
/// An array is none, so it stays as written.
pub(crate) fn type_path(written: &str) -> String {
    if written.trim_end().ends_with(']') {
        return written.to_string();
    }
    let no_generics = written.split('<').next().unwrap_or(written);
    let mut parts: Vec<&str> = no_generics.trim().trim_end_matches('?').split('.').map(str::trim).collect();
    let last = parts.pop().unwrap_or_default();
    let types = parts.iter().rposition(|part| !starts_with_a_capital(part)).map_or(0, |package| package + 1);
    parts.drain(..types);
    parts.push(last);
    parts.join(".")
}

pub(crate) fn starts_with_a_capital(name: &str) -> bool {
    name.starts_with(char::is_uppercase)
}

#[cfg(test)]
#[path = "type_names_test.rs"]
mod type_names_test;
