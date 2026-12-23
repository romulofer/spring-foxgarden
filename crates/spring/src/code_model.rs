//! The two JVM languages' answers to the editor's type-model questions
//! (`fg_extension::Extension::{enclosing_type, supertype, type_members,
//! receiver_type, types_with_fields}`), assembled from the per-language
//! tree walks in `fields`, `methods`, `kotlin_members` and
//! `identifier_type`.
//!
//! Everything here is a translation layer: those modules speak in
//! `FieldInfo`/`MethodSignature`, the vocabulary they were written in, and
//! this is the one place that turns that into the editor's own
//! `TypeMember`.

use fg_extension::{MemberKind, MemberView, ReceiverType, TypeDeclaration, TypeFields, TypeMember};
use tree_sitter::Tree;

use crate::fields::{FieldInfo, fields_in_type, java_classes_with_fields};
use crate::identifier_type::{
    enclosing_class_kotlin, extension_receiver_kotlin, type_body_kotlin, type_of_identifier_java,
    type_of_identifier_kotlin,
};
use crate::kotlin_members::{
    all_kotlin_functions_in_type, kotlin_enclosing_class, kotlin_functions_in_type, kotlin_nested_types,
    kotlin_properties_in_type, kotlin_static_members, kotlin_superclass_name,
};
use crate::methods::{
    MethodSignature, all_methods_in_type, enclosing_class, inherited_methods, methods_in_type, methods_of_a_value,
    superclass_name,
};
use crate::static_members::{nested_types, static_members};
use crate::type_names::{JAVA_TYPES, KOTLIN_TYPES, qualifier, starts_with_a_capital, type_path};
use crate::{JAVA, KOTLIN};

pub fn enclosing_type(language_id: &str, tree: &Tree, source: &str, byte: usize) -> Option<TypeDeclaration> {
    match language_id {
        JAVA => enclosing_class(tree, source, byte).map(|(name, insertion_byte)| TypeDeclaration {
            name,
            insertion_byte: Some(insertion_byte),
        }),
        KOTLIN => {
            let start = tree.root_node().named_descendant_for_byte_range(byte, byte)?;
            let class_node = enclosing_class_kotlin(start)?;
            let name = class_node.child_by_field_name("name")?;
            // A Kotlin class may have no body at all (`class Id(val v: Int)`),
            // and then there is nowhere to put a generated member.
            let insertion_byte = type_body_kotlin(class_node).map(|body| body.end_byte().saturating_sub(1));
            Some(TypeDeclaration {
                name: source[name.byte_range()].to_string(),
                insertion_byte,
            })
        }
        _ => None,
    }
}

pub fn supertype(language_id: &str, tree: &Tree, source: &str, type_name: &str) -> Option<String> {
    match language_id {
        JAVA => superclass_name(tree, source, type_name),
        KOTLIN => kotlin_superclass_name(tree, source, type_name),
        _ => None,
    }
}

/// `type_name`'s own members as `view` sees them.
///
/// Kotlin has no `Overridable` answer: "Override Method" generates Java, so
/// nobody asks.
pub fn type_members(language_id: &str, tree: &Tree, source: &str, type_name: &str, view: MemberView) -> Vec<TypeMember> {
    let (fields, methods) = match (language_id, view) {
        (JAVA, MemberView::Inside) => (
            fields_in_type(tree, source, type_name, true, true),
            all_methods_in_type(tree, source, type_name),
        ),
        (JAVA, MemberView::Outside) => (
            fields_in_type(tree, source, type_name, false, false),
            methods_of_a_value(tree, source, type_name),
        ),
        (JAVA, MemberView::Inherited) => (
            fields_in_type(tree, source, type_name, true, false),
            inherited_methods(tree, source, type_name),
        ),
        (JAVA, MemberView::Static) => static_members(tree, source, type_name),
        (KOTLIN, MemberView::Static) => kotlin_static_members(tree, source, type_name),
        (JAVA, MemberView::Overridable) => (Vec::new(), methods_in_type(tree, source, type_name)),
        (KOTLIN, MemberView::Inside) => (
            kotlin_properties_in_type(tree, source, type_name, true),
            all_kotlin_functions_in_type(tree, source, type_name),
        ),
        // Kotlin's `private` is all either of them cannot see.
        (KOTLIN, MemberView::Outside | MemberView::Inherited) => (
            kotlin_properties_in_type(tree, source, type_name, false),
            kotlin_functions_in_type(tree, source, type_name),
        ),
        _ => return Vec::new(),
    };
    let types = match (language_id, view) {
        (JAVA, MemberView::Static) => nested_types(tree, source, type_name),
        (KOTLIN, MemberView::Static) => kotlin_nested_types(tree, source, type_name),
        _ => Vec::new(),
    };
    fields
        .into_iter()
        .map(field_member)
        .chain(methods.into_iter().map(method_member))
        .chain(types.into_iter().map(type_member))
        .collect()
}

/// `this` is the type the cursor sits in or, in a Kotlin extension, the one it
/// extends; `super` is the type's supertype. Any other word is a variable whose
/// declared type is looked up (parameter, then local, then field), else, with
/// a capital, a type's own name. The types written before the word count:
/// `Outer.this`, `Outer.Nested`, and Kotlin's `this@Outer`.
pub fn receiver_type(language_id: &str, tree: &Tree, source: &str, byte: usize, receiver: &str) -> Option<ReceiverType> {
    let types = match language_id {
        JAVA => &JAVA_TYPES,
        KOTLIN => &KOTLIN_TYPES,
        _ => return None,
    };
    let this_type = || match language_id {
        JAVA => types.name_of(types.around(tree.root_node().named_descendant_for_byte_range(byte, byte)?)?, source),
        _ => kotlin_enclosing_class(tree, source, byte),
    };
    let start = source.get(..byte).and_then(|before| before.strip_suffix(receiver)).map(str::len);
    let outer = start.and_then(|start| qualifier(source, start));
    let is_label = language_id == KOTLIN && start.is_some_and(|start| source[..start].ends_with("this@"));

    let (type_name, view) = match (receiver, outer) {
        ("this", Some(outer)) => (outer.to_string(), MemberView::Inside),
        ("this", None) => match extended_type(language_id, tree, source, byte) {
            Some(extended) => (extended, MemberView::Outside),
            None => (this_type()?, MemberView::Inside),
        },
        ("super", _) => (supertype(language_id, tree, source, &this_type()?)?, MemberView::Inherited),
        (label, _) if is_label => (label.to_string(), MemberView::Inside),
        (nested, Some(outer)) if starts_with_a_capital(nested) => (format!("{outer}.{nested}"), MemberView::Static),
        (name, _) => match identifier_type(language_id, tree, source, byte, name) {
            Some(declared) => (declared, MemberView::Outside),
            None if starts_with_a_capital(name) => (name.to_string(), MemberView::Static),
            None => return None,
        },
    };
    Some(ReceiverType {
        in_this_file: types.find(tree, source, &type_name).is_some(),
        source_name: type_name.split('.').next().unwrap_or_default().to_string(),
        type_name,
        view,
    })
}

/// The type the Kotlin extension function or property around `byte` extends.
fn extended_type(language_id: &str, tree: &Tree, source: &str, byte: usize) -> Option<String> {
    if language_id != KOTLIN {
        return None;
    }
    let receiver = extension_receiver_kotlin(tree.root_node().named_descendant_for_byte_range(byte, byte)?)?;
    Some(type_path(&source[receiver.byte_range()].replace(['(', ')', '?'], "")))
}

/// A variable's declared type at `byte`: parameter, then local, then field.
fn identifier_type(language_id: &str, tree: &Tree, source: &str, byte: usize, name: &str) -> Option<String> {
    match language_id {
        JAVA => type_of_identifier_java(tree, source, byte, name),
        KOTLIN => type_of_identifier_kotlin(tree, source, byte, name),
        _ => None,
    }
}

/// Java's classes with instance fields. Kotlin has none to offer: code
/// generation is Java-only (see `codegen`).
pub fn types_with_fields(language_id: &str, tree: &Tree, source: &str) -> Vec<TypeFields> {
    if language_id != JAVA {
        return Vec::new();
    }
    java_classes_with_fields(tree, source)
        .into_iter()
        .map(|class| TypeFields {
            declaration: TypeDeclaration {
                name: class.name,
                insertion_byte: Some(class.insertion_byte),
            },
            fields: class.fields.into_iter().map(field_member).collect(),
        })
        .collect()
}

fn field_member(field: FieldInfo) -> TypeMember {
    TypeMember {
        name: field.name,
        kind: MemberKind::Field,
        type_text: field.java_type,
        params: Vec::new(),
        read_only: field.is_final,
    }
}

fn type_member((name, keyword): (String, &str)) -> TypeMember {
    TypeMember {
        name,
        kind: MemberKind::Type,
        type_text: keyword.to_string(),
        params: Vec::new(),
        read_only: false,
    }
}

fn method_member(method: MethodSignature) -> TypeMember {
    TypeMember {
        name: method.name,
        kind: MemberKind::Method,
        type_text: method.return_type,
        params: method.params,
        read_only: false,
    }
}

#[cfg(test)]
#[path = "code_model_test.rs"]
mod code_model_test;
