//! Kotlin member extraction for dot-completion's cross-project lookup —
//! the Kotlin counterpart to `fields.rs`/`methods.rs`. Reuses `FieldInfo`/
//! `MethodSignature` as-is rather than forking them: `is_final` maps to
//! `val`/`var`, `java_type` to Kotlin's declared type.

use fg_extension::{MemberKind, MemberStep, TakenLambda, TypeMember};
use tree_sitter::{Node, Tree};

use crate::identifier_type::{
    child_by_kind, expression_after_equals, expression_type_kotlin, identifier_and_type_children,
    is_property_named, property_declaration_type, property_value, receiver_type_node, type_body_kotlin,
};
use crate::fields::FieldInfo;
use crate::lambda_names::lambda_told_by;
use crate::methods::{MethodSignature, simple_name};
use crate::static_members::implicit_enum_methods;
use crate::type_names::{KOTLIN_TYPES, declared_name};
use crate::type_parameters::type_parameters;

/// The name `KOTLIN_TYPES` gives the type the cursor sits in, for callers to
/// look its members up by.
pub fn kotlin_enclosing_class(tree: &Tree, source: &str, cursor_byte: usize) -> Option<String> {
    let start = tree
        .root_node()
        .named_descendant_for_byte_range(cursor_byte, cursor_byte)?;
    KOTLIN_TYPES.name_of(KOTLIN_TYPES.around(start)?, source)
}

/// What `Foo.` lists: an enum's entries and the members of the companion, or
/// a named `object`'s own members, `private` ones left out unless `is_inside`. An enum has three
/// it does not declare.
pub fn kotlin_static_members(tree: &Tree, source: &str, type_name: &str, is_inside: bool) -> (Vec<FieldInfo>, Vec<MethodSignature>) {
    let (mut fields, mut functions) = (Vec::new(), Vec::new());
    let class_node = KOTLIN_TYPES.find(tree, source, type_name);
    let Some((class_node, body)) = class_node.and_then(|node| Some((node, type_body_kotlin(node)?))) else {
        return (fields, functions);
    };
    let mut add_members_of = |body: Node| {
        fields.extend(kotlin_properties_in_class_body(body, source, is_inside));
        functions.extend(kotlin_functions_in_class_body(body, source, is_inside));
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
    let enum_name = declared_name(class_node, source).unwrap_or_default();
    let mut cursor = body.walk();
    let entries = body.named_children(&mut cursor).filter(|member| member.kind() == "enum_entry");
    let entries = entries.filter_map(|entry| child_by_kind(entry, "identifier")).map(|name| FieldInfo {
        name: source[name.byte_range()].to_string(),
        java_type: enum_name.clone(),
        is_final: true,
    });
    fields.splice(0..0, entries);
    if body.kind() == "enum_class_body" {
        fields.push(FieldInfo {
            name: "entries".to_string(),
            java_type: format!("EnumEntries<{enum_name}>"),
            is_final: true,
        });
        functions.extend(implicit_enum_methods(&enum_name, format!("Array<{enum_name}>")));
    }
    (fields, functions)
}

/// The classes, interfaces and named objects declared in `type_name`'s body,
/// `private` ones left out unless `is_inside`, each with the keyword that
/// declares it.
pub fn kotlin_nested_types(tree: &Tree, source: &str, type_name: &str, is_inside: bool) -> Vec<(String, &'static str)> {
    let Some(body) = KOTLIN_TYPES.find(tree, source, type_name).and_then(type_body_kotlin) else {
        return Vec::new();
    };
    let mut cursor = body.walk();
    body.named_children(&mut cursor)
        .filter(|member| is_inside || !has_private_modifier(*member, source))
        .filter_map(|member| {
            let keyword = match member.kind() {
                "object_declaration" => "object",
                "class_declaration" if child_by_kind(member, "interface").is_some() => "interface",
                "class_declaration" => "class",
                _ => return None,
            };
            Some((declared_name(member, source)?, keyword))
        })
        .collect()
}

/// Simple name of the first type `class_name` delegates to (superclass or
/// first interface — `delegation_specifiers`' first entry; Kotlin's
/// grammar doesn't distinguish `extends`/`implements`). Only the first
/// entry, same scope limit Java's `superclass_name` already accepts.
pub fn kotlin_superclass_name(tree: &Tree, source: &str, class_name: &str) -> Option<String> {
    let class_node = KOTLIN_TYPES.find(tree, source, class_name)?;
    if class_node.kind() == "enum_entry" {
        // An entry with a body extends its enum.
        return declared_name(class_node.parent()?.parent()?, source);
    }
    let delegation_specifiers = child_by_kind(class_node, "delegation_specifiers")?;
    // The class is the one whose constructor is called.
    let mut cursor = delegation_specifiers.walk();
    let is_created = |specifier: &Node| child_by_kind(*specifier, "constructor_invocation").is_some();
    let created = delegation_specifiers.named_children(&mut cursor).find(is_created);
    let specifier = created.or_else(|| delegation_specifiers.named_child(0))?;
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
        out.extend(kotlin_member_property(member, source));
    }
    out
}

/// The property `member` declares, be it a `property_declaration` of a body or
/// a `val`/`var` parameter of a primary constructor. `None` for anything else.
pub(crate) fn kotlin_member_property(member: Node, source: &str) -> Option<FieldInfo> {
    let is_final = child_by_kind(member, "val").is_some();
    let (name, type_text) = match member.kind() {
        "property_declaration" => {
            let (name, _) = identifier_and_type_children(child_by_kind(member, "variable_declaration")?);
            (name?, property_declaration_type(member, source).unwrap_or_default())
        }
        "class_parameter" if is_final || child_by_kind(member, "var").is_some() => {
            let (name, type_node) = identifier_and_type_children(member);
            (name?, source[type_node?.byte_range()].to_string())
        }
        _ => return None,
    };
    Some(FieldInfo { name: source[name.byte_range()].to_string(), java_type: type_text, is_final })
}

/// The parameters of `class_node`'s primary constructor.
pub(crate) fn primary_constructor_parameters(class_node: Node) -> Vec<Node> {
    let parameters = child_by_kind(class_node, "primary_constructor").and_then(|node| child_by_kind(node, "class_parameters"));
    let Some(parameters) = parameters else {
        return Vec::new();
    };
    let mut cursor = parameters.walk();
    parameters.named_children(&mut cursor).filter(|child| child.kind() == "class_parameter").collect()
}

/// Constructor-promoted `val`/`var` parameters of `class_node`'s primary
/// constructor — `class Foo(val x: Int)`'s `x` is a member. A parameter
/// with neither modifier is constructor-only, not a member, and excluded.
fn kotlin_constructor_properties(class_node: Node, source: &str, unfiltered: bool) -> Vec<FieldInfo> {
    primary_constructor_parameters(class_node)
        .into_iter()
        .filter(|param| unfiltered || !has_private_modifier(*param, source))
        .filter_map(|param| kotlin_member_property(param, source))
        .collect()
}

/// Every property `type_name` has: `class_body` properties plus
/// constructor-promoted parameters. Completion's actual entry point
/// (analogous to `fields::fields_in_type`).
pub fn kotlin_properties_in_type(tree: &Tree, source: &str, type_name: &str, unfiltered: bool) -> Vec<FieldInfo> {
    let Some(class_node) = KOTLIN_TYPES.find(tree, source, type_name) else {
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

/// The value that tells the type of a member declared without one: what the
/// property `step` names is set to, or the function returns after its `=`.
/// The companion's members count too.
pub(crate) fn kotlin_member_value<'a>(tree: &'a Tree, source: &str, type_name: &str, step: &MemberStep) -> Option<Node<'a>> {
    let body = type_body_kotlin(KOTLIN_TYPES.find(tree, source, type_name)?)?;
    let mut cursor = body.walk();
    let companion = body.named_children(&mut cursor).find(|member| member.kind() == "companion_object");
    [Some(body), companion.and_then(type_body_kotlin)].into_iter().flatten().find_map(|body| {
        let mut cursor = body.walk();
        body.named_children(&mut cursor).find_map(|member| {
            if step.arguments.is_none() {
                return is_property_named(member, source, &step.name).then(|| property_value(member, source))?;
            }
            let signature = kotlin_function_signature(member, source, true)?;
            let is_it = signature.name == step.name && Some(signature.params.len()) == step.arguments;
            is_it.then(|| expression_after_equals(child_by_kind(member, "function_body")?))?
        })
    })
}

/// The type of what `val (a, b) = value` gives the `index`th name, `value`
/// being of the data class `type_name`: its constructor's parameter there.
pub(crate) fn kotlin_component_type(tree: &Tree, source: &str, type_name: &str, index: usize) -> Option<String> {
    let parameter = primary_constructor_parameters(KOTLIN_TYPES.find(tree, source, type_name)?).into_iter().nth(index)?;
    Some(source[identifier_and_type_children(parameter).1?.byte_range()].to_string())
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

/// `declaration`'s own modifiers, an annotation as `@JvmStatic`, without its
/// arguments.
pub(crate) fn modifiers_of<'a>(declaration: Node, source: &'a str) -> Vec<&'a str> {
    let written = modifier_texts(declaration, source).into_iter();
    written.map(|modifier| modifier.split('(').next().unwrap_or(modifier).trim_end()).collect()
}

/// `declaration`'s own modifiers and annotations, as they are written.
pub(crate) fn modifier_texts<'a>(declaration: Node, source: &'a str) -> Vec<&'a str> {
    let Some(modifiers) = child_by_kind(declaration, "modifiers") else {
        return Vec::new();
    };
    let mut cursor = modifiers.walk();
    modifiers.named_children(&mut cursor).map(|modifier| &source[modifier.byte_range()]).collect()
}

/// What Kotlin adds to the data class `type_name`: `copy`, and with
/// `components` one function for each value it is created with.
pub(crate) fn data_class_functions(tree: &Tree, source: &str, type_name: &str, components: bool) -> Vec<MethodSignature> {
    let class_node = KOTLIN_TYPES.find(tree, source, type_name).filter(|node| modifiers_of(*node, source).contains(&"data"));
    let Some((class_node, name)) = class_node.and_then(|node| Some((node, declared_name(node, source)?))) else {
        return Vec::new();
    };
    let own: Vec<String> = type_parameters(class_node, source).into_iter().map(|(name, _)| name).collect();
    let itself = if own.is_empty() { name } else { format!("{name}<{}>", own.join(", ")) };
    let parameters = primary_constructor_parameters(class_node);
    let function = |name: String, return_type: String, params| MethodSignature { name, return_type, params, lambda: None };
    let component = |(at, parameter): (usize, &Node)| {
        let property = kotlin_member_property(*parameter, source).filter(|_| !has_private_modifier(*parameter, source))?;
        Some(function(format!("component{}", at + 1), property.java_type, Vec::new()))
    };
    let mut functions: Vec<MethodSignature> = parameters.iter().enumerate().filter(|_| components).filter_map(component).collect();
    functions.push(function("copy".to_string(), itself, kotlin_parameters(parameters, source)));
    functions
}

/// Whether `declaration`'s own `modifiers` child declares `private`.
pub(crate) fn has_private_modifier(declaration: Node, source: &str) -> bool {
    child_by_kind(declaration, "modifiers").is_some_and(|modifiers| is_private(modifiers, source))
}

/// One function's signature, if `node` is a `function_declaration` —
/// excludes `private` functions unless `unfiltered` (`this.`/`super.`
/// sees everything; an external receiver doesn't, mirroring Java's
/// `method_signature`).
pub(crate) fn kotlin_function_signature(node: Node, source: &str, unfiltered: bool) -> Option<MethodSignature> {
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
    let mut cursor = params_node.walk();
    let given: Vec<Node> = params_node.named_children(&mut cursor).collect();

    Some(MethodSignature {
        name: source[name_node.byte_range()].to_string(),
        return_type,
        lambda: taken_lambda(&given, source),
        params: kotlin_parameters(given, source),
    })
}

/// The function that kotlin-language-server writes as
/// `inline fun <T> Iterable<T>.drop(n: Int = ..., by: (T) -> Boolean): List<T>`.
pub(crate) fn described_function(described: &str) -> Option<TypeMember> {
    if !described.split_whitespace().any(|word| word == "fun") {
        return None;
    }
    // Of Java's types it says with a `!` that they may be null.
    let source = described.replace("= ...", "= 0").replace('!', "");
    let mut parser = tree_sitter::Parser::new();
    parser.set_language(&crate::kotlin_grammar::LANGUAGE.into()).ok()?;
    let tree = parser.parse(&source, None)?;
    let root = tree.root_node();
    let function = root.named_children(&mut root.walk()).find_map(|node| kotlin_function_signature(node, &source, true))?;
    Some(TypeMember {
        name: function.name,
        kind: MemberKind::Method,
        type_text: function.return_type,
        params: function.params,
        read_only: false,
        is_common: false,
        lambda: function.lambda.filter(|lambda| lambda.told_by.is_empty()),
    })
}

/// The function that has to be given for the last parameter in `list`, the
/// children of a function's. One with a default is no reason to give another.
fn taken_lambda(list: &[Node], source: &str) -> Option<TakenLambda> {
    let last = list.last().filter(|last| last.kind() == "parameter")?;
    let (_, type_) = identifier_and_type_children(*last);
    // Its modifiers come before a parameter, its default after it.
    let is_vararg = |at: usize| {
        let before = at.checked_sub(1).map(|before| list[before]).filter(|before| before.kind() == "parameter_modifiers");
        before.is_some_and(|modifiers| source[modifiers.byte_range()].split_whitespace().any(|modifier| modifier == "vararg"))
    };
    let has_default = |at: usize| !matches!(list[at + 1].kind(), "parameter" | "parameter_modifiers");
    let at_last = list.len() - 1;
    let mut others = (0..at_last).filter(|at| list[*at].kind() == "parameter");
    let after_others = !others.all(|at| has_default(at) || is_vararg(at));
    lambda_told_by(&source[type_?.byte_range()], after_others).filter(|_| !is_vararg(at_last))
}

/// The type and name of each parameter among the children of a function's or a
/// constructor's list. A `vararg`'s type has Java's `...` after it.
pub(crate) fn kotlin_parameters(list: Vec<Node>, source: &str) -> Vec<(String, String)> {
    let is_variadic = |modifiers: Node| source[modifiers.byte_range()].split_whitespace().any(|modifier| modifier == "vararg");
    let mut parameters = Vec::new();
    // A function's are written before the parameter's node, a constructor's
    // in it.
    let mut before = None;
    for node in list {
        if !matches!(node.kind(), "parameter" | "class_parameter") {
            before = Some(node).filter(|node| node.kind() == "parameter_modifiers");
            continue;
        }
        let modifiers = before.take().or_else(|| child_by_kind(node, "modifiers"));
        if let (Some(name), Some(type_)) = identifier_and_type_children(node) {
            let repeated = if modifiers.is_some_and(is_variadic) { "..." } else { "" };
            parameters.push((source[type_.byte_range()].to_string() + repeated, source[name.byte_range()].to_string()));
        }
    }
    parameters
}

fn collect_kotlin_functions(tree: &Tree, source: &str, type_name: &str, unfiltered: bool) -> Vec<MethodSignature> {
    let Some(class_node) = KOTLIN_TYPES.find(tree, source, type_name) else {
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
