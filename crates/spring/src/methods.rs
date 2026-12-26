use fg_extension::{TakenLambda, Walk, walk_tree};
use std::num::NonZeroU16 as FieldId;
use std::sync::OnceLock;

use tree_sitter::{Node, Tree};

use crate::fields::{body_members, has_modifier, record_components, type_body_java};
use crate::lombok_members::generated_methods;
use crate::type_names::{JAVA_TYPES, declared_name};

/// One overridable method found by `methods_in_type` — enough to render a
/// picker entry and generate an `@Override` stub from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MethodSignature {
    pub name: String,
    pub return_type: String,
    /// `(type, name)` per parameter, in declaration order.
    pub params: Vec<(String, String)>,
    /// `TypeMember::lambda`
    pub lambda: Option<TakenLambda>,
}

/// The class declaration whose body contains `cursor_byte`, if any — the
/// starting point for "Override Method": which class a stub gets added to.
/// Returns the class's name and the byte offset generated code should be
/// inserted at (just before its closing `}`), the same convention
/// `ClassFields::insertion_byte` uses. Walking up from the cursor's own
/// node (rather than scanning the whole tree for every class and checking
/// which one contains `cursor_byte`) naturally finds the *innermost*
/// enclosing class first for nested classes, with no extra bookkeeping.
pub fn enclosing_class(tree: &Tree, source: &str, cursor_byte: usize) -> Option<(String, usize)> {
    let mut node = tree
        .root_node()
        .named_descendant_for_byte_range(cursor_byte, cursor_byte)?;
    loop {
        if node.kind() == "class_declaration" {
            let name = node.child_by_field_name("name")?;
            let body = node.child_by_field_name("body")?;
            return Some((source[name.byte_range()].to_string(), body.end_byte().saturating_sub(1)));
        }
        node = node.parent()?;
    }
}

/// Strips generic type arguments (`Foo<Bar>` -> `Foo`) and any package
/// qualification (`java.util.Foo` -> `Foo`) down to the bare simple name —
/// what a same-name-as-the-class `.java` file is actually called on disk,
/// which is what the caller needs to look the superclass's source up by.
pub(crate) fn simple_name(raw: &str) -> String {
    let no_generics = raw.split('<').next().unwrap_or(raw);
    no_generics.rsplit('.').next().unwrap_or(no_generics).trim().to_string()
}

pub(crate) fn find_class_node<'a>(root: Node<'a>, source: &str, class_name: &str) -> Option<Node<'a>> {
    let mut found = None;
    walk_tree(root, |node, _| {
        if node.kind() == "class_declaration"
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

/// The simple name of the type `class_name` extends, or — if it has no
/// `extends` clause — the first type it `implements`, if any. Only ever
/// one name: `Override Method`'s scope is deliberately limited to a single
/// in-project supertype (see `crates/app`'s `codegen`), so a class
/// implementing several interfaces only ever offers methods from the
/// first one — full multi-interface merging is out of scope for this
/// first cut.
pub fn superclass_name(tree: &Tree, source: &str, class_name: &str) -> Option<String> {
    let class_node = JAVA_TYPES.find(tree, source, class_name)?;
    match class_node.kind() {
        // `new Base() { }`
        "object_creation_expression" => {
            let base = class_node.child_by_field_name("type")?;
            return Some(simple_name(&source[base.byte_range()]));
        }
        // A constant with a body extends its enum.
        "enum_constant" => return declared_name(class_node.parent()?.parent()?, source),
        _ => {}
    }

    if let Some(superclass) = class_node.child_by_field_name("superclass") {
        let type_node = superclass.named_child(0)?;
        return Some(simple_name(&source[type_node.byte_range()]));
    }

    let mut cursor = class_node.walk();
    let interfaces = class_node
        .child_by_field_name("interfaces")
        .or_else(|| class_node.named_children(&mut cursor).find(|child| child.kind() == "extends_interfaces"))?;
    let type_list = interfaces.named_child(0)?;
    let first_type = type_list.named_child(0)?;
    Some(simple_name(&source[first_type.byte_range()]))
}

/// The ids of the fields a signature is read from. `child_by_field_name` looks
/// for the name among all of the grammar's each time, and a large class has
/// thousands of methods.
struct SignatureFields {
    of_type: Option<FieldId>,
    name: Option<FieldId>,
    parameters: Option<FieldId>,
}

/// The child of `node`, of a Java tree, in the field `which`.
fn field<'t>(node: Node<'t>, which: impl Fn(&SignatureFields) -> Option<FieldId>) -> Option<Node<'t>> {
    static FIELDS: OnceLock<SignatureFields> = OnceLock::new();
    let fields = FIELDS.get_or_init(|| {
        let java = tree_sitter::Language::new(tree_sitter_java::LANGUAGE);
        let id = |name: &str| java.field_id_for_name(name);
        SignatureFields { of_type: id("type"), name: id("name"), parameters: id("parameters") }
    });
    node.child_by_field_id(which(fields)?.get())
}

/// One method's signature, if `node` is a `method_declaration`.
pub(crate) fn method_signature(node: Node, source: &str) -> Option<MethodSignature> {
    if node.kind() != "method_declaration" {
        return None;
    }
    let type_node = field(node, |fields| fields.of_type)?;
    let name_node = field(node, |fields| fields.name)?;
    let params_node = field(node, |fields| fields.parameters)?;

    Some(MethodSignature {
        name: source[name_node.byte_range()].to_string(),
        return_type: source[type_node.byte_range()].to_string(),
        params: parameters(params_node, source),
        lambda: None,
    })
}

/// The type and name of each parameter in `list`, a method's or a
/// constructor's.
pub(crate) fn parameters(list: Node, source: &str) -> Vec<(String, String)> {
    if let Some(plain) = plain_parameters(&source[list.byte_range()]) {
        return plain;
    }
    let mut cursor = list.walk();
    let parameter = |param: Node| match param.kind() {
        "formal_parameter" => formal_parameter(param, source),
        "spread_parameter" => spread_parameter(param, source),
        _ => None,
    };
    list.children(&mut cursor).filter_map(parameter).collect()
}

/// The parameters `list` writes, read off its text: `(String name, int count)`.
/// Going through its nodes takes ten times as long, and a word's popup asks for
/// those of every method around it. `None` where one has more to it than a type
/// and a name.
fn plain_parameters(list: &str) -> Option<Vec<(String, String)>> {
    let inner = list.strip_prefix('(')?.strip_suffix(')')?;
    let is_plain = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'$' | b' ' | b',' | b'<' | b'>' | b'?' | b'.' | b'[' | b']');
    if !inner.bytes().all(is_plain) || inner.contains("...") {
        return None;
    }
    if inner.trim().is_empty() {
        return Some(Vec::new());
    }
    let mut parameters = Vec::new();
    let (mut depth, mut start) = (0usize, 0);
    for (at, b) in inner.bytes().chain(*b",").enumerate() {
        match b {
            b'<' => depth += 1,
            b'>' => depth = depth.checked_sub(1)?,
            b',' if depth == 0 => {
                let (written, name) = inner[start..at].trim().rsplit_once(' ')?;
                let written = written.trim_end();
                let is_name = name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'$');
                let is_whole = is_name && !written.is_empty() && !written.ends_with(['.', '<', ',', '?', '[']);
                // `final` is no part of the type; `this` is no parameter.
                if !is_whole || name == "this" || written == "final" || written.starts_with("final ") {
                    return None;
                }
                parameters.push((written.to_string(), name.to_string()));
                start = at + 1;
            }
            _ => {}
        }
    }
    (depth == 0).then_some(parameters)
}

pub(crate) fn formal_parameter(param: Node, source: &str) -> Option<(String, String)> {
    let ptype = field(param, |fields| fields.of_type)?;
    let pname = field(param, |fields| fields.name)?;
    Some((source[ptype.byte_range()].to_string(), source[pname.byte_range()].to_string()))
}

/// A varargs parameter (`Object... args`). tree-sitter-java gives it no
/// field names: its type is the named child that is neither a modifier nor
/// the declarator, and the `...` stays part of the type so a generated
/// override still declares varargs.
fn spread_parameter(param: Node, source: &str) -> Option<(String, String)> {
    let mut cursor = param.walk();
    let children: Vec<Node> = param.named_children(&mut cursor).collect();
    let ptype = children.iter().find(|c| {
        !matches!(c.kind(), "modifiers" | "annotation" | "marker_annotation" | "variable_declarator")
    })?;
    let declarator = children.iter().find(|c| c.kind() == "variable_declarator")?;
    let pname = declarator.child_by_field_name("name")?;
    Some((format!("{}...", &source[ptype.byte_range()]), source[pname.byte_range()].to_string()))
}

/// Every overridable method declared directly in `type_name`'s class or
/// interface body, and a record's accessors — the candidate list `Override Method` offers, before
/// the caller excludes whatever the current class already overrides.
/// Constructors aren't included: they're a distinct `constructor_
/// declaration` node kind in tree-sitter-java's grammar, never a
/// `method_declaration`, so `method_signature`'s own node-kind check
/// already excludes them without needing a name-based check.
pub fn methods_in_type(tree: &Tree, source: &str, type_name: &str) -> Vec<MethodSignature> {
    methods_without(tree, source, type_name, &["static", "private", "final"])
}

/// The methods a value of `type_name` has: completion's listing for a
/// variable.
pub fn methods_of_a_value(tree: &Tree, source: &str, type_name: &str) -> Vec<MethodSignature> {
    methods_without(tree, source, type_name, &["static", "private"])
}

/// The methods a subtype of `type_name` has from it. An interface keeps its
/// static ones to itself.
pub fn inherited_methods(tree: &Tree, source: &str, type_name: &str) -> Vec<MethodSignature> {
    let is_interface = JAVA_TYPES
        .find(tree, source, type_name)
        .is_some_and(|type_node| type_node.kind() == "interface_declaration");
    let hidden: &[&str] = if is_interface { &["static", "private"] } else { &["private"] };
    methods_without(tree, source, type_name, hidden)
}

/// Every method declared directly in `type_name`'s class or interface
/// body, regardless of visibility/`static`/`final` — completion's `this.`
/// listing, as opposed to `methods_in_type`'s "what's overridable" filtering.
pub fn all_methods_in_type(tree: &Tree, source: &str, type_name: &str) -> Vec<MethodSignature> {
    methods_without(tree, source, type_name, &[])
}

/// The methods directly in `type_name`'s body, those Lombok adds to it
/// included, with none of the `hidden` modifiers (matched by token, see
/// `fields::has_modifier`).
fn methods_without(tree: &Tree, source: &str, type_name: &str, hidden: &[&str]) -> Vec<MethodSignature> {
    let type_node = JAVA_TYPES.find(tree, source, type_name);
    let members = type_node.and_then(type_body_java).map(body_members).unwrap_or_default();
    // A hidden one still keeps Lombok from adding its own.
    let (nodes, written): (Vec<Node>, Vec<MethodSignature>) =
        members.into_iter().filter_map(|member| Some((member, method_signature(member, source)?))).unzip();
    let generated = generated_methods(tree, source, type_name, || written.clone())
        .into_iter()
        .filter(|method| !hidden.iter().any(|modifier| method.has_modifier(modifier)))
        .map(|generated| generated.method);
    let declared: Vec<MethodSignature> = nodes
        .into_iter()
        .zip(written)
        .filter(|(node, _)| !hidden.iter().any(|modifier| has_modifier(*node, modifier)))
        .map(|(_, method)| method)
        .collect();
    let is_declared = |name: &str| declared.iter().any(|method| method.name == name && method.params.is_empty());
    let mut methods: Vec<MethodSignature> = type_node
        .map(|type_node| record_components(type_node, source))
        .unwrap_or_default()
        .into_iter()
        .filter(|component| !is_declared(&component.name))
        .map(|component| MethodSignature {
            name: component.name,
            return_type: component.java_type,
            params: Vec::new(),
            lambda: None,
        })
        .collect();
    methods.extend(declared);
    methods.extend(generated);
    methods
}

#[cfg(test)]
#[path = "methods_test.rs"]
mod methods_test;
