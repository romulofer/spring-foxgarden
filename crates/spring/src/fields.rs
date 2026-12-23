use fg_extension::{Walk, walk_tree};
use tree_sitter::{Node, Tree};

/// One field found in a class body, with what's needed to generate a
/// getter/setter for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FieldInfo {
    pub name: String,
    pub java_type: String,
    /// `final` fields can't be reassigned, so callers should generate only
    /// a getter for these, not a setter.
    pub is_final: bool,
}

/// One Java class with at least one eligible field, found by
/// `java_classes_with_fields`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClassFields {
    pub name: String,
    pub fields: Vec<FieldInfo>,
    /// Byte offset of the class body's closing `}` — where generated
    /// accessors get inserted, right before it.
    pub insertion_byte: usize,
}

/// Every field declared directly in `body` (a `class_declaration`'s body
/// node), in source order. Static fields are skipped unless
/// `include_static` is set — accessors (`java_classes_with_fields`'s use)
/// want them skipped (a much rarer, more deliberate choice than for
/// instance state), completion (`fields_in_type`'s use) wants them
/// included, since a class's constants are legitimately callable off
/// `this.`/`super.`. A multi-variable declaration (`int x, y;`) yields one
/// `FieldInfo` per variable. `private` fields are skipped unless
/// `include_private`: accessors and `this.`/`super.` see them, a value of
/// another type does not. An interface body's `constant_declaration`s count
/// as fields too.
pub(crate) fn fields_in_class_body(body: Node, source: &str, include_static: bool, include_private: bool) -> Vec<FieldInfo> {
    let mut fields = Vec::new();
    let mut body_cursor = body.walk();
    for field_decl in body.children(&mut body_cursor) {
        if has_modifier(field_decl, "static") && !include_static {
            continue;
        }
        if has_modifier(field_decl, "private") && !include_private {
            continue;
        }
        fields.extend(fields_of_declaration(field_decl, source));
    }
    fields
}

/// The fields `declaration` declares, one per variable. Empty when it is not a
/// field declaration.
pub(crate) fn fields_of_declaration(declaration: Node, source: &str) -> Vec<FieldInfo> {
    if !matches!(declaration.kind(), "field_declaration" | "constant_declaration") {
        return Vec::new();
    }
    let Some(type_node) = declaration.child_by_field_name("type") else {
        return Vec::new();
    };
    let mut cursor = declaration.walk();
    declaration
        .children_by_field_name("declarator", &mut cursor)
        .filter_map(|declarator| declarator.child_by_field_name("name"))
        .map(|name| FieldInfo {
            name: source[name.byte_range()].to_string(),
            java_type: source[type_node.byte_range()].to_string(),
            is_final: has_modifier(declaration, "final"),
        })
        .collect()
}

/// Whether `declaration`'s own `modifiers` child carries the `keyword`
/// token. Modifiers are anonymous tokens inside that node, whose kind is
/// the keyword itself, sitting next to annotations — so they are matched by
/// token kind rather than by searching the text, which would also match
/// `"static"` inside `@JsonProperty("staticUrl")` or `"final"` inside
/// `@Value("${app.final.limit}")`.
pub(crate) fn has_modifier(declaration: Node, keyword: &str) -> bool {
    let mut cursor = declaration.walk();
    let Some(modifiers) = declaration.children(&mut cursor).find(|c| c.kind() == "modifiers") else {
        return false;
    };
    let mut cursor = modifiers.walk();
    modifiers.children(&mut cursor).any(|token| token.kind() == keyword)
}

/// Every class in the file with at least one eligible field, in source
/// order — including nested classes, each keeping only its own directly
/// declared fields (a nested class's fields aren't attributed to its
/// enclosing class, since they're a separate `class_declaration` with its
/// own body). The data source for the getters/setters picker: which
/// classes exist to generate accessors for, and where to insert them.
pub fn java_classes_with_fields(tree: &Tree, source: &str) -> Vec<ClassFields> {
    let mut classes = Vec::new();
    collect_classes_with_fields(tree.root_node(), source, &mut classes);
    classes
}

fn collect_classes_with_fields(root: Node, source: &str, out: &mut Vec<ClassFields>) {
    walk_tree(root, |node, _| {
        if node.kind() == "class_declaration"
            && let Some(name_node) = node.child_by_field_name("name")
            && let Some(body) = node.child_by_field_name("body")
        {
            let fields = fields_in_class_body(body, source, false, true);
            if !fields.is_empty() {
                out.push(ClassFields {
                    name: source[name_node.byte_range()].to_string(),
                    fields,
                    insertion_byte: body.end_byte().saturating_sub(1),
                });
            }
        }
        Walk::Descend
    });
}

/// Every field declared directly in `type_name`'s class body, anywhere in
/// `tree` — analogous to `methods::methods_in_type` but for fields, and
/// completion's entry point for "what fields does this
/// type have," as opposed to `java_classes_with_fields`'s "every class
/// that has fields" whole-file listing. `include_static` and
/// `include_private` are threaded straight through to `fields_in_class_body`.
pub fn fields_in_type(
    tree: &Tree,
    source: &str,
    type_name: &str,
    include_static: bool,
    include_private: bool,
) -> Vec<FieldInfo> {
    let mut out = Vec::new();
    collect_fields_in_type(tree.root_node(), source, type_name, include_static, include_private, &mut out);
    out
}

fn collect_fields_in_type(
    root: Node,
    source: &str,
    type_name: &str,
    include_static: bool,
    include_private: bool,
    out: &mut Vec<FieldInfo>,
) {
    walk_tree(root, |node, _| {
        if !matches!(node.kind(), "class_declaration" | "interface_declaration")
            || !node
                .child_by_field_name("name")
                .is_some_and(|n| &source[n.byte_range()] == type_name)
        {
            return Walk::Descend;
        }
        if let Some(body) = node.child_by_field_name("body") {
            out.extend(fields_in_class_body(body, source, include_static, include_private));
        }
        Walk::Skip
    });
}

#[cfg(test)]
#[path = "fields_test.rs"]
mod fields_test;
