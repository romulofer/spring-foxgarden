//! Kotlin member extraction for dot-completion's cross-project lookup —
//! the Kotlin counterpart to `fields.rs`/`methods.rs`. Reuses `FieldInfo`/
//! `MethodSignature` as-is rather than forking them: `is_final` maps to
//! `val`/`var`, `java_type` to Kotlin's declared type.

use fg_extension::{Walk, walk_tree};
use tree_sitter::{Node, Tree};

use crate::identifier_type::{
    child_by_kind, expression_after_equals, expression_type_kotlin, identifier_and_type_children,
    property_declaration_type, receiver_type_node, this_type_kotlin, type_body_kotlin, UNNAMED_TYPES_KOTLIN,
};
use crate::fields::FieldInfo;
use crate::methods::{MethodSignature, simple_name};

/// The type called `class_name`, or the one `kotlin_enclosing_class` named by
/// its place.
fn find_class_node<'a>(root: Node<'a>, source: &str, class_name: &str) -> Option<Node<'a>> {
    let mut found = None;
    if let Some((kind, start)) = unnamed_type(class_name) {
        walk_tree(root, |node, _| {
            if node.start_byte() > start || node.end_byte() <= start {
                return Walk::Skip;
            }
            if node.kind() == kind && node.start_byte() == start {
                found = Some(node);
                return Walk::Stop;
            }
            Walk::Descend
        });
        return found;
    }
    walk_tree(root, |node, _| {
        if matches!(node.kind(), "class_declaration" | "object_declaration")
            && node
                .child_by_field_name("name")
                .is_some_and(|n| &source[n.byte_range()] == class_name)
        {
            found = Some(node);
            return Walk::Stop;
        }
        Walk::Descend
    });
    found
}

/// The node kind and start of a type named by its place (`object_literal@120`).
fn unnamed_type(name: &str) -> Option<(&'static str, usize)> {
    UNNAMED_TYPES_KOTLIN.iter().copied().find_map(|kind| {
        let start = name.strip_prefix(kind)?.strip_prefix('@')?;
        Some((kind, start.parse().ok()?))
    })
}

/// Name of the class the cursor sits in — callers re-look-up members by
/// name afterward, mirroring `java_dot_completion_candidates`. A `companion
/// object`, an object expression or an enum entry has no name to be found by, so it gets its
/// kind and place, good for this `source` alone.
pub fn kotlin_enclosing_class(tree: &Tree, source: &str, cursor_byte: usize) -> Option<String> {
    let start = tree
        .root_node()
        .named_descendant_for_byte_range(cursor_byte, cursor_byte)?;
    let class_node = this_type_kotlin(start)?;
    if UNNAMED_TYPES_KOTLIN.contains(&class_node.kind()) {
        return Some(format!("{}@{}", class_node.kind(), class_node.start_byte()));
    }
    let name = class_node.child_by_field_name("name")?;
    Some(source[name.byte_range()].to_string())
}

/// Whether `source` declares a class or named `object` called `type_name`.
pub fn kotlin_declares_type(tree: &Tree, source: &str, type_name: &str) -> bool {
    find_class_node(tree.root_node(), source, type_name).is_some()
}

/// What `Foo.` lists: an enum's entries and the members of the companion, or
/// a named `object`'s own members, `private` ones left out.
pub fn kotlin_static_members(tree: &Tree, source: &str, type_name: &str) -> (Vec<FieldInfo>, Vec<MethodSignature>) {
    let (mut fields, mut functions) = (Vec::new(), Vec::new());
    let class_node = find_class_node(tree.root_node(), source, type_name);
    let Some((class_node, body)) = class_node.and_then(|node| Some((node, type_body_kotlin(node)?))) else {
        return (fields, functions);
    };
    let mut add_members_of = |body: Node| {
        fields.extend(kotlin_properties_in_class_body(body, source, false));
        functions.extend(kotlin_functions_in_class_body(body, source, false));
    };
    if class_node.kind() == "object_declaration" {
        add_members_of(body);
        return (fields, functions);
    }
    let mut cursor = body.walk();
    let companion = body.named_children(&mut cursor).find(|member| member.kind() == "companion_object");
    if let Some(companion_body) = companion.and_then(type_body_kotlin) {
        add_members_of(companion_body);
    }
    let mut cursor = body.walk();
    let entries = body.named_children(&mut cursor).filter(|member| member.kind() == "enum_entry");
    let entries = entries.filter_map(|entry| child_by_kind(entry, "identifier")).map(|name| FieldInfo {
        name: source[name.byte_range()].to_string(),
        java_type: type_name.to_string(),
        is_final: true,
    });
    fields.splice(0..0, entries);
    (fields, functions)
}

/// Simple name of the first type `class_name` delegates to (superclass or
/// first interface — `delegation_specifiers`' first entry; Kotlin's
/// grammar doesn't distinguish `extends`/`implements`). Only the first
/// entry, same scope limit Java's `superclass_name` already accepts.
pub fn kotlin_superclass_name(tree: &Tree, source: &str, class_name: &str) -> Option<String> {
    let class_node = find_class_node(tree.root_node(), source, class_name)?;
    let delegation_specifiers = child_by_kind(class_node, "delegation_specifiers")?;
    let specifier = delegation_specifiers.named_child(0)?;
    let inner = specifier.named_child(0)?;
    let type_node = match inner.kind() {
        "constructor_invocation" => inner.named_child(0)?,
        _ => inner,
    };
    Some(simple_name(&source[type_node.byte_range()]))
}

/// `FieldInfo` for every `property_declaration` directly in `body`, in
/// source order. One whose type the file does not tell (`val x = f()`) has an
/// empty `java_type`. `private` ones are skipped unless `unfiltered`
/// (`this.`/`super.` sees everything, an external receiver does not).
pub fn kotlin_properties_in_class_body(body: Node, source: &str, unfiltered: bool) -> Vec<FieldInfo> {
    let mut out = Vec::new();
    let mut cursor = body.walk();
    for member in body.named_children(&mut cursor) {
        // An extension declared here is a member of the type it extends.
        if member.kind() != "property_declaration" || receiver_type_node(member).is_some() {
            continue;
        }
        if !unfiltered && has_private_modifier(member, source) {
            continue;
        }
        let Some(var_decl) = child_by_kind(member, "variable_declaration") else {
            continue;
        };
        let (Some(ident), _) = identifier_and_type_children(var_decl) else {
            continue;
        };
        let raw_type = property_declaration_type(member, source).unwrap_or_default();
        out.push(FieldInfo {
            name: source[ident.byte_range()].to_string(),
            java_type: simple_name(&raw_type),
            is_final: child_by_kind(member, "val").is_some(),
        });
    }
    out
}

/// Constructor-promoted `val`/`var` parameters of `class_node`'s primary
/// constructor — `class Foo(val x: Int)`'s `x` is a member. A parameter
/// with neither modifier is constructor-only, not a member, and excluded.
fn kotlin_constructor_properties(class_node: Node, source: &str, unfiltered: bool) -> Vec<FieldInfo> {
    let mut out = Vec::new();
    let Some(primary_constructor) = child_by_kind(class_node, "primary_constructor") else {
        return out;
    };
    let Some(class_parameters) = child_by_kind(primary_constructor, "class_parameters") else {
        return out;
    };
    let mut cursor = class_parameters.walk();
    for param in class_parameters.named_children(&mut cursor) {
        if param.kind() != "class_parameter" {
            continue;
        }
        if !unfiltered && has_private_modifier(param, source) {
            continue;
        }
        let is_final = if child_by_kind(param, "val").is_some() {
            true
        } else if child_by_kind(param, "var").is_some() {
            false
        } else {
            continue;
        };
        let (ident, ty) = identifier_and_type_children(param);
        let (Some(ident), Some(ty)) = (ident, ty) else {
            continue;
        };
        out.push(FieldInfo {
            name: source[ident.byte_range()].to_string(),
            java_type: simple_name(&source[ty.byte_range()]),
            is_final,
        });
    }
    out
}

/// Every property `type_name` has: `class_body` properties plus
/// constructor-promoted parameters. Completion's actual entry point
/// (analogous to `fields::fields_in_type`).
pub fn kotlin_properties_in_type(tree: &Tree, source: &str, type_name: &str, unfiltered: bool) -> Vec<FieldInfo> {
    let Some(class_node) = find_class_node(tree.root_node(), source, type_name) else {
        return Vec::new();
    };
    let mut out = kotlin_constructor_properties(class_node, source, unfiltered);
    if let Some(body) = type_body_kotlin(class_node) {
        out.extend(kotlin_properties_in_class_body(body, source, unfiltered));
    }
    out
}

/// A function's return type: the type node after its parameter list.
/// Position matters — an extension function's receiver (`fun String.shout()`)
/// is a type node too, before the name — and so does kind, since a comment
/// between the signature and the body, or a `where` clause, is also a named
/// child there. `None` when it is not written.
fn return_type_node(node: Node) -> Option<Node> {
    let params_end = child_by_kind(node, "function_value_parameters")?.end_byte();
    let mut cursor = node.walk();
    node.named_children(&mut cursor).find(|c| {
        c.start_byte() >= params_end
            && !c.is_extra()
            && !matches!(c.kind(), "function_body" | "type_constraints")
    })
}

/// A function's return type: the written one, else `Unit` for a `{ }` body or
/// none, else what the expression after `=` tells. Empty when that is nothing.
fn return_type(node: Node, source: &str) -> String {
    if let Some(written) = return_type_node(node) {
        return source[written.byte_range()].to_string();
    }
    let expression = child_by_kind(node, "function_body").and_then(expression_after_equals);
    match expression {
        Some(expression) => expression_type_kotlin(expression, source).unwrap_or_default(),
        None => "Unit".to_string(),
    }
}

/// Whether `modifiers` declares `private` visibility — read from its
/// `visibility_modifier` child, not its text, which also holds annotation
/// arguments (`@Suppress("privateApi")`).
fn is_private(modifiers: Node, source: &str) -> bool {
    let mut cursor = modifiers.walk();
    modifiers
        .named_children(&mut cursor)
        .any(|c| c.kind() == "visibility_modifier" && &source[c.byte_range()] == "private")
}

/// Whether `declaration`'s own `modifiers` child declares `private`.
fn has_private_modifier(declaration: Node, source: &str) -> bool {
    child_by_kind(declaration, "modifiers").is_some_and(|modifiers| is_private(modifiers, source))
}

/// One function's signature, if `node` is a `function_declaration` —
/// excludes `private` functions unless `unfiltered` (`this.`/`super.`
/// sees everything; an external receiver doesn't, mirroring Java's
/// `method_signature`).
fn kotlin_function_signature(node: Node, source: &str, unfiltered: bool) -> Option<MethodSignature> {
    if node.kind() != "function_declaration" {
        return None;
    }
    if !unfiltered
        && let Some(modifiers) = child_by_kind(node, "modifiers")
        && is_private(modifiers, source)
    {
        return None;
    }

    let name_node = node.child_by_field_name("name")?;
    let return_type = return_type(node, source);

    let params_node = child_by_kind(node, "function_value_parameters")?;
    let mut params = Vec::new();
    let mut cursor = params_node.walk();
    for param in params_node.named_children(&mut cursor) {
        if param.kind() != "parameter" {
            continue;
        }
        let (ident, ty) = identifier_and_type_children(param);
        if let (Some(ident), Some(ty)) = (ident, ty) {
            params.push((
                source[ty.byte_range()].to_string(),
                source[ident.byte_range()].to_string(),
            ));
        }
    }

    Some(MethodSignature {
        name: source[name_node.byte_range()].to_string(),
        return_type,
        params,
    })
}

fn collect_kotlin_functions(tree: &Tree, source: &str, type_name: &str, unfiltered: bool) -> Vec<MethodSignature> {
    let Some(class_node) = find_class_node(tree.root_node(), source, type_name) else {
        return Vec::new();
    };
    let Some(body) = type_body_kotlin(class_node) else {
        return Vec::new();
    };
    kotlin_functions_in_class_body(body, source, unfiltered)
}

fn kotlin_functions_in_class_body(body: Node, source: &str, unfiltered: bool) -> Vec<MethodSignature> {
    let mut cursor = body.walk();
    body.named_children(&mut cursor)
        .filter(|member| receiver_type_node(*member).is_none())
        .filter_map(|member| kotlin_function_signature(member, source, unfiltered))
        .collect()
}

/// Every function in `type_name`'s body, excluding `private` — an
/// external receiver's view, mirroring `methods_in_type`.
pub fn kotlin_functions_in_type(tree: &Tree, source: &str, type_name: &str) -> Vec<MethodSignature> {
    collect_kotlin_functions(tree, source, type_name, false)
}

/// Every function in `type_name`'s body, regardless of visibility —
/// `this.`/`super.`'s listing, mirroring `all_methods_in_type`.
pub fn all_kotlin_functions_in_type(tree: &Tree, source: &str, type_name: &str) -> Vec<MethodSignature> {
    collect_kotlin_functions(tree, source, type_name, true)
}

#[cfg(test)]
#[path = "kotlin_members_test.rs"]
mod kotlin_members_test;
