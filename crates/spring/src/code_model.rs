//! The two JVM languages' answers to the editor's type-model questions
//! (`fg_extension::Extension::{enclosing_type, supertype, type_members,
//! receiver_type, member_type, types_with_fields}`), assembled from the per-language
//! tree walks in `fields`, `methods`, `kotlin_members` and
//! `identifier_type`.
//!
//! Everything here is a translation layer: those modules speak in
//! `FieldInfo`/`MethodSignature`, the vocabulary they were written in, and
//! this is the one place that turns that into the editor's own
//! `TypeMember`.

use fg_extension::{
    MemberKind, MemberStep, MemberView, ReceiverType, TypeDeclaration, TypeFields, TypeMember, Walk, walk_tree,
};
use tree_sitter::{Node, Tree};

use crate::fields::{FieldInfo, fields_in_type, java_classes_with_fields};
use crate::identifier_type::{
    Declared, declared_java, declared_kotlin, enclosing_class_kotlin, expression_type_kotlin, extension_receiver_kotlin,
    type_body_kotlin,
};
use crate::kotlin_members::{
    all_kotlin_functions_in_type, kotlin_component_type, kotlin_enclosing_class, kotlin_functions_in_type, kotlin_member_value, kotlin_nested_types,
    kotlin_properties_in_type, kotlin_static_members, kotlin_superclass_name,
};
use crate::methods::{
    MethodSignature, all_methods_in_type, enclosing_class, inherited_methods, methods_in_type, methods_of_a_value,
    superclass_name,
};
use crate::imports::imported_paths;
use crate::library_types::{is_holder, member_of_holder, name_and_arguments, without_wildcard};
use crate::receiver_chain::{Link, chain_before, is_after_new};
use crate::static_members::{nested_types, static_members};
use crate::type_names::{JAVA_TYPES, KOTLIN_TYPES, TypeKinds, starts_with_a_capital, type_path};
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

/// What is written before a `.` at `byte`, as a type and the members to follow
/// from it. The type comes from the first word that tells one: `this` is the
/// type the cursor sits in or, in a Kotlin extension, the one it extends;
/// `super` is the type's supertype; `Outer.this` and Kotlin's `this@Outer` name
/// a type around. Any other word is a variable whose declared type is looked up
/// (parameter, then local, then field), else, with a capital, a type's own
/// name, else a member `this` inherits. A package before a type is skipped.
/// `new Foo()`, Kotlin's `Foo()` and a cast in parentheses tell theirs too.
///
/// A variable declared without a type has its value's.
///
/// `receiver` alone is looked at when it is not what ends at `byte`.
pub fn receiver_type(language_id: &str, tree: &Tree, source: &str, byte: usize, receiver: &str) -> Option<ReceiverType> {
    let model = Model::of(language_id, tree, source)?;
    let links = if source.get(..byte)?.ends_with(receiver) {
        chain_before(tree, source, byte)?
    } else {
        vec![Link { name: receiver, start: byte, arguments: None }]
    };
    model.follow(&links, byte, MAX_VALUES)
}

/// How many variables set to another are followed, `val a = b` and `val b = a`
/// being possible in code still typed.
const MAX_VALUES: usize = 8;

/// The type of the member `step` declared in `type_name`'s own body. Between
/// overloads the number of arguments decides, and `None` if that leaves types
/// that differ. A Kotlin member without a written type has its value's, which
/// may leave members to follow.
///
/// `type_name` can also be a library's type that holds others, as
/// `Model::type_named` names it, whose members `library_types` knows; so can
/// a type it extends.
pub fn member_type(language_id: &str, tree: &Tree, source: &str, type_name: &str, step: &MemberStep) -> Option<ReceiverType> {
    let model = Model::of(language_id, tree, source)?;
    if name_and_arguments(type_name).is_some() {
        return Some(model.receiver(member_of_holder(type_name, step)?, MemberView::Outside, &[]));
    }
    let kind = if step.arguments.is_some() { MemberKind::Method } else { MemberKind::Field };
    let mut members: Vec<TypeMember> = [MemberView::Static, MemberView::Inside]
        .into_iter()
        .flat_map(|view| type_members(language_id, tree, source, type_name, view))
        .filter(|member| member.kind == kind && member.name == step.name)
        .collect();
    if members.iter().any(|member| Some(member.params.len()) == step.arguments) {
        members.retain(|member| Some(member.params.len()) == step.arguments);
    }
    if let Some(member) = members.first() {
        if member.type_text.is_empty() {
            return model.value_type(kotlin_member_value(tree, source, type_name, step)?, MAX_VALUES);
        }
        let is_told = members.iter().all(|other| other.type_text == member.type_text);
        return is_told.then(|| model.receiver(model.type_named(type_name, &member.type_text), MemberView::Outside, &[]));
    }
    let nested = format!("{type_name}.{}", step.name);
    // Kotlin calls a type to create one.
    let view = if step.arguments.is_some() { MemberView::Outside } else { MemberView::Static };
    if model.types.find(tree, source, &nested).is_some() {
        return Some(model.receiver(nested, view, &[]));
    }
    let component = step.name.strip_prefix("component").and_then(|number| number.parse::<usize>().ok()?.checked_sub(1));
    let inherited = match component.filter(|_| language_id == KOTLIN) {
        Some(index) => model.type_named(type_name, &kotlin_component_type(tree, source, type_name, index)?),
        None => {
            let supertypes = model.types.find(tree, source, type_name).map(written_supertypes).unwrap_or_default();
            supertypes
                .into_iter()
                .find_map(|written| member_of_holder(&model.type_named(type_name, &source[written.byte_range()]), step))?
        }
    };
    Some(model.receiver(inherited, MemberView::Outside, &[]))
}

/// The types `declaration` extends and implements, as written.
fn written_supertypes(declaration: Node) -> Vec<Node> {
    let mut supertypes = Vec::new();
    walk_tree(declaration, |node, _| {
        match node.kind() {
            "generic_type" | "type_identifier" | "scoped_type_identifier" | "user_type" => supertypes.push(node),
            "superclass" | "super_interfaces" | "extends_interfaces" | "type_list" | "delegation_specifiers"
            | "delegation_specifier" | "constructor_invocation" | "explicit_delegation" => return Walk::Descend,
            _ if node == declaration => return Walk::Descend,
            _ => {}
        }
        Walk::Skip
    });
    supertypes
}

/// One source and the types its language declares.
struct Model<'a> {
    language_id: &'a str,
    types: &'static TypeKinds,
    tree: &'a Tree,
    source: &'a str,
}

impl<'a> Model<'a> {
    fn of(language_id: &'a str, tree: &'a Tree, source: &'a str) -> Option<Self> {
        let types = match language_id {
            JAVA => &JAVA_TYPES,
            KOTLIN => &KOTLIN_TYPES,
            _ => return None,
        };
        Some(Self { language_id, types, tree, source })
    }

    /// The type and the members to follow that `links`, read at `byte`, stand
    /// for (`receiver_type`).
    fn follow(&self, links: &[Link], byte: usize, values_left: usize) -> Option<ReceiverType> {
        let is_this = |link: &Link| link.arguments.is_none() && matches!(link.name, "this" | "super");
        if let Some(at) = links.iter().rposition(is_this) {
            let outer: Vec<&str> = links[..at].iter().map(|link| link.name).filter(|name| starts_with_a_capital(name)).collect();
            let (type_name, view) = match links[at].name {
                "this" if !outer.is_empty() => (outer.join("."), MemberView::Inside),
                "this" => self.this_type(byte)?,
                _ => (supertype(self.language_id, self.tree, self.source, &self.type_around(byte)?)?, MemberView::Inherited),
            };
            return Some(self.receiver(type_name, view, &links[at + 1..]));
        }
        let first = links[0];
        if self.language_id == KOTLIN && self.source[..first.start].ends_with("this@") {
            return Some(self.receiver(first.name.to_string(), MemberView::Inside, &links[1..]));
        }
        if first.name.is_empty() {
            return Some(self.receiver(self.cast_type(first.start)?, MemberView::Outside, &links[1..]));
        }

        if first.arguments.is_none() {
            let declared = match self.language_id {
                JAVA => declared_java(self.tree, self.source, byte, first.name),
                _ => declared_kotlin(self.tree, self.source, byte, first.name),
            };
            match declared {
                Some(Declared::Type(written)) => {
                    let around = self.type_around(byte).unwrap_or_default();
                    let declared = self.type_named(&around, &written);
                    return Some(self.receiver(declared, MemberView::Outside, &links[1..]));
                }
                Some(Declared::Value(value, steps)) => {
                    let mut found = self.value_type(value, values_left)?;
                    found.steps.extend(steps);
                    found.steps.extend(links[1..].iter().map(member_step));
                    return Some(found);
                }
                Some(Declared::Unknown) => return None,
                None => {}
            }
        }
        let is_type = |link: &Link| starts_with_a_capital(link.name);
        // `com.example.` before a type.
        let package = links.iter().position(is_type).filter(|types| links[..*types].iter().all(|link| link.arguments.is_none()));
        let links = &links[package.unwrap_or(0)..];
        // What is created: `Foo()` of `new Outer.Foo().bar()`.
        let created = match self.language_id {
            JAVA => links.iter().position(|link| link.arguments.is_some()).filter(|_| is_after_new(self.source, first.start)),
            _ => links.iter().position(|link| !is_type(link) || link.arguments.is_some()).filter(|at| is_type(&links[*at])),
        };
        if let Some(at) = created {
            let path: Vec<&str> = links[..=at].iter().map(|link| link.name).collect();
            return Some(self.receiver(path.join("."), MemberView::Outside, &links[at + 1..]));
        }
        if is_type(&links[0]) && links[0].arguments.is_none() {
            return Some(self.receiver(links[0].name.to_string(), MemberView::Static, &links[1..]));
        }
        let (type_name, view) = self.this_type(byte)?;
        Some(self.receiver(type_name, view, links))
    }

    /// The type of the expression `value`, when it is a chain, a cast or an
    /// object created there; Kotlin's `value ?: other` and `value!!` are
    /// `value`'s.
    fn value_type(&self, value: Node, values_left: usize) -> Option<ReceiverType> {
        let values_left = values_left.checked_sub(1)?;
        let around = || self.type_around(value.start_byte()).unwrap_or_default();
        let written = |node: Node| self.type_named(&around(), &self.source[node.byte_range()]);
        if self.language_id == KOTLIN
            && let Some(told) = expression_type_kotlin(value, self.source)
        {
            return Some(self.receiver(self.type_named(&around(), &told), MemberView::Outside, &[]));
        }
        match value.kind() {
            "parenthesized_expression" => self.value_type(value.named_child(0)?, values_left),
            "cast_expression" => Some(self.receiver(written(value.child_by_field_name("type")?), MemberView::Outside, &[])),
            "as_expression" => Some(self.receiver(written(value.child_by_field_name("right")?), MemberView::Outside, &[])),
            "binary_expression" | "unary_expression" => {
                let operator = value.child_by_field_name("operator")?;
                let operand = match &self.source[operator.byte_range()] {
                    "?:" => value.child_by_field_name("left")?,
                    "!!" => value.child_by_field_name("argument")?,
                    _ => return None,
                };
                self.value_type(operand, values_left)
            }
            "identifier" | "this" | "this_expression" | "field_access" | "method_invocation"
            | "object_creation_expression" | "navigation_expression" | "call_expression" | "array_access"
            | "index_expression" => {
                let end = value.end_byte();
                self.follow(&chain_before(self.tree, self.source, end)?, end, values_left)
            }
            _ => None,
        }
    }

    /// The type `byte` sits in.
    fn type_around(&self, byte: usize) -> Option<String> {
        match self.language_id {
            JAVA => {
                let node = self.tree.root_node().named_descendant_for_byte_range(byte, byte)?;
                self.types.name_of(self.types.around(node)?, self.source)
            }
            _ => kotlin_enclosing_class(self.tree, self.source, byte),
        }
    }

    /// What `this` is at `byte`.
    fn this_type(&self, byte: usize) -> Option<(String, MemberView)> {
        match extended_type(self.language_id, self.tree, self.source, byte) {
            Some(extended) => Some((self.type_named("", extended), MemberView::Outside)),
            None => Some((self.type_around(byte)?, MemberView::Inside)),
        }
    }

    /// The type of `((Foo) bar)` or `(bar as Foo)`, whose `(` is at `start`.
    fn cast_type(&self, start: usize) -> Option<String> {
        let mut node = self.tree.root_node().descendant_for_byte_range(start, start + 1)?.parent()?;
        while node.kind() == "parenthesized_expression" {
            node = node.named_child(0)?;
        }
        let written = match node.kind() {
            "cast_expression" => node.child_by_field_name("type")?,
            "as_expression" => node.child_by_field_name("right")?,
            _ => return None,
        };
        let around = self.type_around(start).unwrap_or_default();
        Some(self.type_named(&around, &self.source[written.byte_range()]))
    }

    /// The type `written` in the body of `type_name` stands for. One of a
    /// library's that holds others keeps its arguments, `List<Shop.Order>`, an
    /// array being one too: `Array<Order>`.
    fn type_named(&self, type_name: &str, written: &str) -> String {
        let written = without_wildcard(written);
        if let Some(element) = written.strip_suffix("[]") {
            return format!("Array<{}>", self.type_named(type_name, element));
        }
        if let Some((name, arguments)) = name_and_arguments(written) {
            let name = type_path(name);
            let is_declared_here = self.types.find(self.tree, self.source, &name).is_some();
            if !is_declared_here && is_holder(&name, &imported_paths(self.tree, self.source, self.language_id)) {
                let arguments: Vec<String> = arguments.iter().map(|written| self.type_named(type_name, written)).collect();
                return format!("{name}<{}>", arguments.join(", "));
            }
        }
        self.nearest_type(type_name, &type_path(&written.replace(['(', ')'], "")))
    }

    /// `written` in the body of `type_name`: a type declared there or in one
    /// around it, else just what it says.
    fn nearest_type(&self, type_name: &str, written: &str) -> String {
        let mut outer = Some(type_name);
        while let Some(path) = outer {
            let nested = format!("{path}.{written}");
            if self.types.find(self.tree, self.source, &nested).is_some() {
                return nested;
            }
            outer = path.rsplit_once('.').map(|(outer, _)| outer);
        }
        written.to_string()
    }

    fn receiver(&self, type_name: String, view: MemberView, links: &[Link]) -> ReceiverType {
        let mut steps: Vec<MemberStep> = links.iter().map(member_step).collect();
        if let Some((name, _)) = name_and_arguments(&type_name) {
            // Its arguments are names of this file.
            let source_name = name.to_string();
            return ReceiverType { type_name, source_name, view, in_this_file: true, steps };
        }
        let found = self.types.find(self.tree, self.source, &type_name);
        let in_this_file = found.is_some();
        let whole_name = found.and_then(|node| self.types.name_of(node, self.source));
        let mut type_name = whole_name.unwrap_or_else(|| self.imported(&type_name));
        // A constant can be imported by its own name as well as a type.
        if view == MemberView::Static
            && !in_this_file
            && let Some((first, rest)) = type_name.split_once('.')
        {
            let rest = rest.split('.').map(|name| MemberStep { name: name.to_string(), arguments: None });
            steps.splice(0..0, rest.collect::<Vec<_>>());
            type_name = first.to_string();
        }
        ReceiverType {
            source_name: type_name.split('.').next().unwrap_or_default().to_string(),
            type_name,
            view,
            in_this_file,
            steps,
        }
    }

    /// `type_name` with the types its first one is imported through:
    /// `Foo.Builder` for `Builder` after `import com.example.Foo.Builder`.
    fn imported(&self, type_name: &str) -> String {
        let (first, rest) = type_name.split_at(type_name.find('.').unwrap_or(type_name.len()));
        let paths = imported_paths(self.tree, self.source, self.language_id);
        let import = paths.iter().find(|path| path.rsplit('.').next() == Some(first));
        import.map_or_else(|| type_name.to_string(), |path| type_path(path) + rest)
    }
}

fn member_step(link: &Link) -> MemberStep {
    MemberStep {
        name: link.name.to_string(),
        arguments: link.arguments,
    }
}

/// The type the Kotlin extension function or property around `byte` extends.
fn extended_type<'a>(language_id: &str, tree: &Tree, source: &'a str, byte: usize) -> Option<&'a str> {
    if language_id != KOTLIN {
        return None;
    }
    let receiver = extension_receiver_kotlin(tree.root_node().named_descendant_for_byte_range(byte, byte)?)?;
    Some(&source[receiver.byte_range()])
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
