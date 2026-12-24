use fg_extension::{Walk, walk_tree};
use tree_sitter::{Node, Tree};

use crate::lombok_members::{FieldDefaults, logger};
use crate::methods::formal_parameter;
use crate::type_names::JAVA_TYPES;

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
/// as fields too. Lombok's `@Value` makes fields `private` and `final`.
pub(crate) fn fields_in_class_body(body: Node, source: &str, include_static: bool, include_private: bool) -> Vec<FieldInfo> {
    let defaults = FieldDefaults::of(body, source);
    let mut fields = Vec::new();
    for field_decl in body_members(body).into_iter().filter(|member| is_fields(*member)) {
        if has_modifier(field_decl, "static") && !include_static {
            continue;
        }
        if defaults.is_private(field_decl, source) && !include_private {
            continue;
        }
        let is_final = defaults.is_final(field_decl, source);
        fields.extend(fields_of_declaration(field_decl, source).into_iter().map(|field| FieldInfo { is_final, ..field }));
    }
    fields
}

fn is_fields(declaration: Node) -> bool {
    matches!(declaration.kind(), "field_declaration" | "constant_declaration")
}

/// The fields `declaration` declares, one per variable. Empty when it is not a
/// field declaration.
pub(crate) fn fields_of_declaration(declaration: Node, source: &str) -> Vec<FieldInfo> {
    if !is_fields(declaration) {
        return Vec::new();
    }
    let Some(type_node) = declaration.child_by_field_name("type") else {
        return Vec::new();
    };
    let mut cursor = declaration.walk();
    declaration
        .children_by_field_name("declarator", &mut cursor)
        .filter_map(|declarator| {
            Some(FieldInfo {
                name: source[declarator.child_by_field_name("name")?.byte_range()].to_string(),
                java_type: declared_type(type_node, declarator, source),
                is_final: has_modifier(declaration, "final"),
            })
        })
        .collect()
}

/// The type `declarator` gives its variable: `int[]` in `int a[]`.
pub(crate) fn declared_type(type_node: Node, declarator: Node, source: &str) -> String {
    let dimensions = declarator.child_by_field_name("dimensions").map(|dimensions| &source[dimensions.byte_range()]);
    source[type_node.byte_range()].to_string() + dimensions.unwrap_or_default()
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

/// The declarations directly in a type's `body`, those an enum has after its
/// constants included.
pub(crate) fn body_members(body: Node) -> Vec<Node> {
    let mut cursor = body.walk();
    let mut members = Vec::new();
    for member in body.named_children(&mut cursor) {
        if member.kind() == "enum_body_declarations" {
            members.extend(member.named_children(&mut member.walk()));
        } else {
            members.push(member);
        }
    }
    members
}

/// The body of a Java type, one without a name included.
pub(crate) fn type_body_java(type_node: Node) -> Option<Node> {
    let mut cursor = type_node.walk();
    type_node
        .child_by_field_name("body")
        .or_else(|| type_node.named_children(&mut cursor).find(|child| child.kind() == "class_body"))
}

/// A record's components, each the private final field it declares. Empty for
/// any other type.
pub(crate) fn record_components(type_node: Node, source: &str) -> Vec<FieldInfo> {
    if type_node.kind() != "record_declaration" {
        return Vec::new();
    }
    let Some(components) = type_node.child_by_field_name("parameters") else {
        return Vec::new();
    };
    let mut cursor = components.walk();
    components
        .named_children(&mut cursor)
        .filter_map(|component| formal_parameter(component, source))
        .map(|(java_type, name)| FieldInfo { name, java_type, is_final: true })
        .collect()
}

/// Every field declared directly in `type_name`'s class body, anywhere in
/// `tree` — analogous to `methods::methods_in_type` but for fields, and
/// completion's entry point for "what fields does this
/// type have," as opposed to `java_classes_with_fields`'s "every class
/// that has fields" whole-file listing. `include_static` and
/// `include_private` are threaded straight through to `fields_in_class_body`.
/// A record's components count as private, and so does the logger Lombok adds.
pub fn fields_in_type(
    tree: &Tree,
    source: &str,
    type_name: &str,
    include_static: bool,
    include_private: bool,
) -> Vec<FieldInfo> {
    let Some(type_node) = JAVA_TYPES.find(tree, source, type_name) else {
        return Vec::new();
    };
    let mut fields = Vec::new();
    if include_private {
        fields.extend(record_components(type_node, source));
    }
    if let Some(body) = type_body_java(type_node) {
        fields.extend(fields_in_class_body(body, source, include_static, include_private));
    }
    if include_static && include_private {
        let logger = logger(tree, source, type_node).filter(|logger| !fields.iter().any(|field| field.name == logger.name));
        fields.extend(logger);
    }
    fields
}

#[cfg(test)]
#[path = "fields_test.rs"]
mod fields_test;
