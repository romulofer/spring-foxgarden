//! The members of a type as a file of the project's other JVM language writes
//! them. Kotlin's `order.day` is Java's `getDay()`, and Java's `order.getDay()`
//! is Kotlin's `val day`; a companion's members are Java's `Order.Companion.`.

use fg_extension::{MemberKind, MemberStep, MemberView, ReceiverType, StepKind, TypeMember};
use tree_sitter::{Node, Tree};

use crate::code_model::{self, Model};
use crate::fields::record_components;
use crate::identifier_type::{child_by_kind, receiver_type_node, type_body_kotlin};
use crate::jvm_library::{kotlin_property, shown};
use crate::kotlin_members::{
    kotlin_function_signature, kotlin_member_property, kotlin_nested_types, modifiers_of, primary_constructor_parameters,
};
use crate::kotlin_names::{in_java_words, in_kotlin, known_everywhere};
use crate::lambda_names::lambda_told_by;
use crate::library_types::{call, name_and_arguments, name_in_full, without_wildcard};
use crate::static_members::implicit_enum_methods;
use crate::type_names::{JAVA_TYPES, KOTLIN_TYPES, declared_name};
use crate::type_parameters::fill;
use crate::{JAVA, KOTLIN};

/// `code_model::type_members`, as a file of the language `reader` writes them.
pub fn type_members(
    reader: &str,
    language_id: &str,
    tree: &Tree,
    source: &str,
    type_name: &str,
    view: MemberView,
) -> Vec<TypeMember> {
    let Some((type_name, arguments)) = Model::of(language_id, tree, source).map(|model| model.with_its_arguments(type_name)) else {
        return Vec::new();
    };
    let is_kept = view == MemberView::InheritedStatic && !code_model::hands_down_statics(language_id, tree, source, type_name);
    let mut members = if reader == language_id {
        code_model::type_members(language_id, tree, source, type_name, view)
    } else {
        seen_from(reader, language_id, tree, source, type_name, view).into_iter().map(|seen| seen.member).collect()
    };
    if is_kept {
        members.retain(|member| member.kind != MemberKind::Method);
    }
    members.iter_mut().for_each(|member| fill(member, &arguments, reader));
    members
}

/// `code_model::member_type`, for a `step` in a file of the language `reader`.
pub fn member_type(
    reader: &str,
    language_id: &str,
    tree: &Tree,
    source: &str,
    type_name: &str,
    step: &MemberStep,
) -> Option<ReceiverType> {
    let step = &with_known_names(reader, language_id, step);
    let own = |step: &MemberStep| code_model::member_type(language_id, tree, source, type_name, step);
    if reader == language_id || step.kind != StepKind::Member {
        return own(step);
    }
    let (type_name, _) = Model::of(language_id, tree, source)?.with_its_arguments(type_name);
    // A library's type is the same one to both.
    if name_and_arguments(type_name).is_some() {
        return own(step);
    }
    let seen = [MemberView::Static, MemberView::Outside]
        .into_iter()
        .flat_map(|view| seen_from(reader, language_id, tree, source, type_name, view))
        .find(|seen| {
            seen.member.name == step.name
                && match step.arguments {
                    None => seen.member.kind != MemberKind::Method,
                    Some(count) => seen.member.kind == MemberKind::Method && seen.member.params.len() == count,
                }
        });
    match seen.map(|seen| seen.told_by) {
        Some(ToldBy::Type(name)) => code_model::written_type(language_id, tree, source, &name, MemberView::Outside),
        Some(ToldBy::Member(member)) => own(&member),
        Some(ToldBy::Itself) => own(step),
        // Kotlin can call a getter and creates a type by calling it.
        None => own(step).filter(|_| step.arguments.is_some()),
    }
}

/// `step`, written in a file in `reader`, with the types of what it is given
/// named as a source in `language_id` can read them.
fn with_known_names(reader: &str, language_id: &str, step: &MemberStep) -> MemberStep {
    let translated = |written: &str| if language_id == KOTLIN { in_kotlin(written) } else { in_java_words(written) };
    let mut step = step.clone();
    let known = |name: &str| translated(known_everywhere(name, reader == KOTLIN).as_deref().unwrap_or(name));
    for given in &mut step.given {
        if let Some(type_) = &mut given.type_ {
            type_.type_name = known(name_in_full(type_));
            type_.library_names.clear();
        }
        given.supertypes.iter_mut().for_each(|name| *name = known(name));
    }
    step.type_arguments.iter_mut().for_each(|argument| *argument = translated(argument));
    step
}

/// A member under the name the other language has for it.
struct Seen {
    member: TypeMember,
    told_by: ToldBy,
}

/// Where a member's type is told.
enum ToldBy {
    /// By the member of the same name.
    Itself,
    /// By this one.
    Member(MemberStep),
    /// It is this type of the same source.
    Type(String),
}

impl Seen {
    fn field(name: &str, type_text: String, read_only: bool, told_by: ToldBy) -> Self {
        Self::new(name, MemberKind::Field, type_text, Vec::new(), read_only, told_by)
    }

    fn method(name: &str, type_text: String, params: Vec<(String, String)>, told_by: ToldBy) -> Self {
        Self::new(name, MemberKind::Method, type_text, params, false, told_by)
    }

    fn new(
        name: &str,
        kind: MemberKind,
        type_text: String,
        params: Vec<(String, String)>,
        read_only: bool,
        told_by: ToldBy,
    ) -> Self {
        let member = TypeMember { name: name.to_string(), kind, type_text, params, read_only, is_common: false, lambda: None };
        Self { member, told_by }
    }
}

fn seen_from(reader: &str, language_id: &str, tree: &Tree, source: &str, type_name: &str, view: MemberView) -> Vec<Seen> {
    let view = if code_model::is_by_name(view) { MemberView::Static } else { view };
    match (reader, language_id, view) {
        // Nobody asks: "Override Method" stays in one language.
        (.., MemberView::Overridable) => Vec::new(),
        (.., MemberView::Constructors) => {
            let written = |type_: &str| if reader == JAVA { java_type(type_) } else { shown(type_, true) };
            let constructors = code_model::type_members(language_id, tree, source, type_name, view).into_iter();
            let seen = constructors.map(|member| {
                let params = member.params.iter().map(|(type_, name)| (written(type_), name.clone())).collect();
                Seen { member: TypeMember { params, ..member }, told_by: ToldBy::Itself }
            });
            seen.collect()
        }
        (KOTLIN, JAVA, _) => java_seen_from_kotlin(tree, source, type_name, view).unwrap_or_default(),
        (JAVA, KOTLIN, MemberView::Static) => kotlin_statics_seen_from_java(tree, source, type_name).unwrap_or_default(),
        // Kotlin's arrays are Java's.
        (JAVA, KOTLIN, MemberView::Outside) if name_and_arguments(type_name).is_some() => {
            let members = code_model::type_members(JAVA, tree, source, type_name, view).into_iter();
            members.map(|member| Seen { member, told_by: ToldBy::Itself }).collect()
        }
        (JAVA, KOTLIN, _) => {
            let Some(type_node) = KOTLIN_TYPES.find(tree, source, type_name) else {
                return Vec::new();
            };
            // An object's constants are static.
            let is_object = matches!(type_node.kind(), "object_declaration" | "companion_object");
            kotlin_declarations(type_node)
                .into_iter()
                .filter(|member| !(is_object && is_constant(&modifiers_of(*member, source))))
                .flat_map(|member| kotlin_member_seen_from_java(member, source).unwrap_or_default())
                .collect()
        }
        _ => Vec::new(),
    }
}

/// The Java type `type_name`'s members in Kotlin: a value's getters and a
/// record's components are properties, and what is static is had by the type's
/// name alone.
fn java_seen_from_kotlin(tree: &Tree, source: &str, type_name: &str, view: MemberView) -> Option<Vec<Seen>> {
    // Kotlin's arrays have members of their own.
    if name_and_arguments(type_name).is_some() {
        return None;
    }
    let type_node = JAVA_TYPES.find(tree, source, type_name);
    let of_value = view != MemberView::Static;
    let view = if of_value { MemberView::Outside } else { view };
    // Lombok's builders have no declaration.
    let members = code_model::type_members(JAVA, tree, source, type_name, view);
    let components = type_node.map(|type_node| record_components(type_node, source)).unwrap_or_default();
    let is_component = |name: &str| components.iter().any(|component| component.name == name);
    let is_field = |name: &str| members.iter().any(|member| member.kind == MemberKind::Field && member.name == name);
    let has_setter = |getter: &str| {
        let property = getter.strip_prefix("get").or_else(|| getter.strip_prefix("is"));
        let setter = property.map(|property| format!("set{property}"));
        members.iter().any(|member| Some(&member.name) == setter.as_ref() && member.params.len() == 1)
    };
    let mut seen = Vec::new();
    for member in &members {
        let is_getter = of_value && member.kind == MemberKind::Method && member.params.is_empty() && member.type_text != "void";
        let property = match &member.name {
            name if is_getter && is_component(name) => Some(name.clone()),
            name if is_getter => kotlin_property(name),
            _ => None,
        };
        let type_text = if member.kind == MemberKind::Type { member.type_text.clone() } else { shown(&member.type_text, true) };
        seen.push(match property {
            // A field Kotlin can see comes before the getter.
            Some(property) if is_field(&property) => continue,
            Some(property) => {
                Seen::field(&property, type_text, !has_setter(&member.name), ToldBy::Member(call(&member.name)))
            }
            None => {
                let params: Vec<_> = member.params.iter().map(|(type_, name)| (shown(type_, true), name.clone())).collect();
                let lambda = params.last().and_then(|(type_, _)| lambda_told_by(type_, params.len() > 1));
                Seen { member: TypeMember { type_text, params, lambda, ..member.clone() }, told_by: ToldBy::Itself }
            }
        });
    }
    if !of_value && let Some(enum_name) = type_node.filter(|node| node.kind() == "enum_declaration") {
        let entries = format!("EnumEntries<{}>", declared_name(enum_name, source)?);
        seen.push(Seen::field("entries", entries, true, ToldBy::Itself));
    }
    Some(seen)
}

/// What Java has by the name of the Kotlin type `type_name`: an enum's entries,
/// what `const`, `@JvmField` and `@JvmStatic` make static, the companion or the
/// `object` itself, and the types declared in it.
fn kotlin_statics_seen_from_java(tree: &Tree, source: &str, type_name: &str) -> Option<Vec<Seen>> {
    let type_node = KOTLIN_TYPES.find(tree, source, type_name)?;
    let name = declared_name(type_node, source)?;
    let body = type_body_kotlin(type_node);
    let members = body.map(children).unwrap_or_default();
    let mut seen = Vec::new();
    if body.is_some_and(|body| body.kind() == "enum_class_body") {
        let entries = members.iter().filter(|member| member.kind() == "enum_entry");
        for entry in entries.filter_map(|entry| child_by_kind(*entry, "identifier")) {
            seen.push(Seen::field(&source[entry.byte_range()], name.clone(), true, ToldBy::Itself));
        }
        for method in implicit_enum_methods(&name, format!("{name}[]")) {
            seen.push(Seen::method(&method.name, method.return_type, method.params, ToldBy::Itself));
        }
        seen.push(Seen::method("getEntries", format!("EnumEntries<{name}>"), Vec::new(), ToldBy::Itself));
    }
    let is_object = type_node.kind() == "object_declaration";
    let companion = members.iter().copied().find(|member| member.kind() == "companion_object");
    let holder = if is_object { Some(type_node) } else { companion };
    for member in holder.map(kotlin_declarations).unwrap_or_default() {
        let modifiers = modifiers_of(member, source);
        if is_constant(&modifiers) {
            seen.extend(kotlin_member_property(member, source).filter(|_| is_seen(&modifiers)).map(|property| {
                Seen::field(&property.name, java_type(&property.java_type), property.is_final, ToldBy::Itself)
            }));
        } else if modifiers.contains(&"@JvmStatic") {
            seen.extend(kotlin_member_seen_from_java(member, source).unwrap_or_default());
        }
    }
    if is_object {
        seen.push(Seen::field("INSTANCE", name, true, ToldBy::Type(type_name.to_string())));
    } else if let Some(companion) = companion.filter(|companion| is_seen(&modifiers_of(*companion, source))) {
        let name = child_by_kind(companion, "identifier").map_or("Companion", |name| &source[name.byte_range()]);
        let itself = KOTLIN_TYPES.name_of(companion, source)?;
        seen.push(Seen::field(name, name.to_string(), true, ToldBy::Type(itself)));
    }
    for (name, keyword) in kotlin_nested_types(tree, source, type_name, false) {
        let keyword = if keyword == "object" { "class" } else { keyword };
        seen.push(Seen::new(&name, MemberKind::Type, keyword.to_string(), Vec::new(), false, ToldBy::Itself));
    }
    Some(seen)
}

/// What Java can call on a value for the Kotlin declaration `member`: a
/// property's getter and setter, or a function. `None` for one that Java does
/// not see under its name, and for an extension.
fn kotlin_member_seen_from_java(member: Node, source: &str) -> Option<Vec<Seen>> {
    let modifiers = modifiers_of(member, source);
    if !is_seen(&modifiers) || receiver_type_node(member).is_some() {
        return None;
    }
    if let Some(function) = kotlin_function_signature(member, source, true) {
        let mut params: Vec<_> = function.params.into_iter().map(|(type_, name)| (java_type(&type_), name)).collect();
        let mut returns = java_type(&function.return_type);
        if modifiers.contains(&"suspend") {
            params.push((format!("Continuation<? super {}>", boxed(&function.return_type)), "continuation".to_string()));
            returns = "Object".to_string();
        }
        return Some(vec![Seen::method(&function.name, returns, params, ToldBy::Itself)]);
    }
    let property = kotlin_member_property(member, source)?;
    let type_text = java_type(&property.java_type);
    if modifiers.contains(&"@JvmField") {
        return Some(vec![Seen::field(&property.name, type_text, property.is_final, ToldBy::Itself)]);
    }
    if modifiers.contains(&"const") {
        return None;
    }
    // `isPaid` is its own getter, and `setPaid` sets it.
    let of_is = property.name.strip_prefix("is").filter(|rest| rest.starts_with(|c: char| !c.is_lowercase()));
    let capitalized = || {
        let mut letters = property.name.chars();
        letters.next().map(|first| first.to_uppercase().chain(letters).collect::<String>()).unwrap_or_default()
    };
    let getter = if of_is.is_some() { property.name.clone() } else { format!("get{}", capitalized()) };
    let told_by = MemberStep { arguments: None, ..call(&property.name) };
    let mut accessors = vec![Seen::method(&getter, type_text.clone(), Vec::new(), ToldBy::Member(told_by))];
    let is_settable = child_by_kind(member, "setter").is_none_or(|setter| is_seen(&modifiers_of(setter, source)));
    if !property.is_final && is_settable {
        let setter = format!("set{}", of_is.map_or_else(capitalized, str::to_string));
        accessors.push(Seen::method(&setter, "void".to_string(), vec![(type_text, "value".to_string())], ToldBy::Itself));
    }
    Some(accessors)
}

/// The constructor's parameters and the declarations in the body of
/// `type_node`.
fn kotlin_declarations(type_node: Node) -> Vec<Node> {
    let mut declarations = primary_constructor_parameters(type_node);
    declarations.extend(type_body_kotlin(type_node).map(children).unwrap_or_default());
    declarations
}

fn children(node: Node) -> Vec<Node> {
    let mut cursor = node.walk();
    node.named_children(&mut cursor).collect()
}

/// Whether Java has a member with `modifiers` as a static field.
fn is_constant(modifiers: &[&str]) -> bool {
    modifiers.iter().any(|modifier| matches!(*modifier, "const" | "@JvmField"))
}

/// Whether Java can name a member with `modifiers`: an `internal` one has a
/// mangled name.
fn is_seen(modifiers: &[&str]) -> bool {
    !modifiers.iter().any(|modifier| matches!(*modifier, "private" | "internal"))
}

/// The Kotlin type `written` in Java's notation.
fn java_type(written: &str) -> String {
    if let Some(repeated) = written.strip_suffix("...") {
        return java_type(repeated) + "...";
    }
    let written = without_wildcard(written);
    let (name, is_nullable) = written.strip_suffix('?').map_or((written, false), |name| (name, true));
    match name {
        "Unit" if !is_nullable => "void".to_string(),
        _ if PRIMITIVES.contains(&name) && !is_nullable => name.to_lowercase(),
        _ => boxed(name),
    }
}

const PRIMITIVES: &[&str] = &["Boolean", "Byte", "Char", "Double", "Float", "Int", "Long", "Short"];

/// `java_type` of a type argument, which is never a primitive.
fn boxed(written: &str) -> String {
    let written = without_wildcard(written);
    let name = written.trim_end_matches('?');
    if name.contains("->") {
        return written.to_string();
    }
    // `IntArray`
    if let Some(element) = name.strip_suffix("Array").filter(|element| PRIMITIVES.contains(element)) {
        return format!("{}[]", element.to_lowercase());
    }
    match (name, name_and_arguments(name)) {
        ("Any", _) => "Object".to_string(),
        ("Int", _) => "Integer".to_string(),
        ("Char", _) => "Character".to_string(),
        (_, Some(("Array", arguments))) => format!("{}[]", boxed(arguments[0])),
        (_, Some((holder, arguments))) => {
            let arguments: Vec<String> = arguments.into_iter().map(boxed).collect();
            format!("{}<{}>", holder.strip_prefix("Mutable").unwrap_or(holder), arguments.join(", "))
        }
        _ => name.to_string(),
    }
}

#[cfg(test)]
#[path = "across_languages_test.rs"]
mod across_languages_test;
