//! The members a type declares itself.

use fg_extension::{MemberKind, TypeDeclaration, TypeFields, TypeMember};
use tree_sitter::Tree;

use crate::JAVA;
use crate::fields::{FieldInfo, java_classes_with_fields};
use crate::methods::MethodSignature;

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

pub(super) fn field_member(field: FieldInfo) -> TypeMember {
    TypeMember {
        name: field.name,
        kind: MemberKind::Field,
        type_text: field.java_type,
        params: Vec::new(),
        read_only: field.is_final,
        is_common: false,
        lambda: None,
    }
}

pub(super) fn type_member((name, keyword): (String, &str)) -> TypeMember {
    TypeMember {
        name,
        kind: MemberKind::Type,
        type_text: keyword.to_string(),
        params: Vec::new(),
        read_only: false,
        is_common: false,
        lambda: None,
    }
}

pub(super) fn method_member(method: MethodSignature) -> TypeMember {
    TypeMember {
        name: method.name,
        kind: MemberKind::Method,
        type_text: method.return_type,
        params: method.params,
        read_only: false,
        is_common: false,
        lambda: method.lambda,
    }
}
