//! Receiver-type resolution for dot-completion: given a bare
//! identifier `x` and where the cursor sits, what's `x`'s declared type?
//! `this.`/`super.` aren't handled here — those route directly through
//! `enclosing_class`/`superclass_name` at the call site ("no new resolution logic, just
//! routing"). This
//! module only resolves case 2, a bare identifier: nearest declaration
//! wins, in order parameter, then local variable, then field.
//!
//! Purely syntactic, same as `methods.rs`/`fields.rs`: a JDK/stdlib-typed
//! local resolves here exactly like a project-local type would (e.g.
//! `String s` resolves to `Some("String")`) — there's no classpath
//! knowledge at this layer to tell the difference. Filtering those out is
//! the member lookup's job, where the resolved name fails to find a matching
//! project source file and the caller falls back to word-completion.

use std::ops::Range;

use fg_extension::{GivenValue, LambdaParameter, MemberStep, StepKind, Walk, walk_tree};
use tree_sitter::{Node, Tree};

use crate::fields::{fields_in_class_body, record_components, type_body_java};
use crate::library_types::{call, component, created_by, has_no_it, steps_to_element, steps_to_lambda_parameter};
use crate::static_members::enum_constants;
use crate::type_names::{KOTLIN_TYPES, starts_with_a_capital};

/// What the declaration of a variable tells of its type.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Declared<'a> {
    /// The type as written, or as the form of its value alone tells it.
    Type(String),
    /// No type is written: the value it comes from, and the members to follow
    /// from that value's type to its own, none when it is set to the value.
    Value(Node<'a>, Vec<MemberStep>),
    /// The same, from what the function named here, called on nothing, is a
    /// member of. In Java it may be the type that a `new` creates.
    OfFunction(Node<'a>, Vec<MemberStep>),
    /// What a stream is collected by, `Collectors.mapping(..)`, and which value
    /// of how many a function takes that it is given.
    Collected(Node<'a>, (usize, usize)),
    /// Neither, so nothing further out by the same name is meant.
    Unknown,
}

fn parameter_type(function: Node, source: &str, name: &str) -> Option<String> {
    let params = function.child_by_field_name("parameters")?;
    let mut cursor = params.walk();
    for param in params.children(&mut cursor) {
        if param.kind() != "formal_parameter" {
            continue;
        }
        let param_name = param.child_by_field_name("name")?;
        if &source[param_name.byte_range()] == name {
            let type_node = param.child_by_field_name("type")?;
            return Some(source[type_node.byte_range()].to_string());
        }
    }
    None
}

/// The nearest declaration of local `name` that ends before `cursor_byte` in
/// the subtree: a variable is not in scope before its declaration nor in its
/// own value, and of two same-named locals the later preceding one wins.
/// Subtrees that begin after the cursor are not walked. Block scoping is not
/// modelled.
fn local_variable<'a>(root: Node<'a>, source: &str, name: &str, cursor_byte: usize) -> Option<Declared<'a>> {
    let mut best: Option<(usize, Declared<'a>)> = None;
    walk_tree(root, |node, _| {
        // What another method declares, in a class inside this one, is its own.
        let is_elsewhere = node != root && node.kind() == "method_declaration" && node.end_byte() <= cursor_byte;
        if node.start_byte() > cursor_byte || is_elsewhere {
            return Walk::Skip;
        }
        if node.end_byte() < cursor_byte
            && best.as_ref().is_none_or(|(start, _)| node.start_byte() >= *start)
            && let Some(declared) = declared_by(node, source, name)
        {
            best = Some((node.start_byte(), declared));
        }
        Walk::Descend
    });
    best.map(|(_, declared)| declared)
}

/// What `node` declares `name` with, if it is a statement or a pattern that
/// declares a local of that name.
fn declared_by<'a>(node: Node<'a>, source: &str, name: &str) -> Option<Declared<'a>> {
    let is_named = |node: &Node| &source[node.byte_range()] == name;
    match node.kind() {
        "local_variable_declaration" => {
            let mut cursor = node.walk();
            let declarator = node
                .children_by_field_name("declarator", &mut cursor)
                .find(|declarator| declarator.child_by_field_name("name").as_ref().is_some_and(is_named))?;
            Some(variable_type(node.child_by_field_name("type")?, declarator.child_by_field_name("value"), source))
        }
        // `try (Foo foo = ...)`
        "resource" => {
            node.child_by_field_name("name").filter(is_named)?;
            Some(variable_type(node.child_by_field_name("type")?, node.child_by_field_name("value"), source))
        }
        // `foo instanceof Foo name`
        "instanceof_expression" => {
            node.child_by_field_name("name").filter(is_named)?;
            Some(variable_type(node.child_by_field_name("right")?, None, source))
        }
        // `catch (Foo name)`, `case Foo name`, `Point(Foo name)`
        "catch_formal_parameter" | "type_pattern" | "record_pattern_component" => {
            let mut cursor = node.walk();
            let parts: Vec<Node> = node.named_children(&mut cursor).filter(|part| part.kind() != "modifiers").collect();
            let [type_node, variable] = parts[..] else {
                return None;
            };
            is_named(&variable).then(|| variable_type(type_node, None, source))
        }
        _ => None,
    }
}

/// The type a local is declared with. For a `var`, or Lombok's `val`, it is the one its value is
/// created with (`new Foo()`), else its value tells it, as it does the type
/// arguments left out of `new Foo<>(bar)`.
fn variable_type<'a>(type_node: Node, value: Option<Node<'a>>, source: &str) -> Declared<'a> {
    let written = |node: Node| Declared::Type(source[node.byte_range()].to_string());
    if !matches!(&source[type_node.byte_range()], "var" | "val") {
        return written(type_node);
    }
    let Some(value) = value else {
        return Declared::Unknown;
    };
    let is_open = |type_: &Node| child_by_kind(*type_, "type_arguments").is_some_and(|arguments| arguments.named_child_count() == 0);
    let created = value.child_by_field_name("type").filter(|_| value.kind() == "object_creation_expression");
    created.filter(|type_| !is_open(type_)).map_or(Declared::Value(value, Vec::new()), written)
}

/// The step to the `index`th of the `count` parameters of a lambda, the
/// `function`th of the values `given` to a call of `method`. `on_value` tells
/// whether the call is on something.
fn lambda_parameter(
    method: &str,
    given: Vec<Range<usize>>,
    function: usize,
    (index, count): (usize, usize),
    on_value: bool,
) -> Vec<MemberStep> {
    let otherwise = steps_to_lambda_parameter(method, index, count).filter(|_| on_value);
    if let Some(steps) = otherwise.as_ref().filter(|steps| steps.is_empty()) {
        return steps.clone();
    }
    let given: Vec<GivenValue> =
        given.into_iter().map(|range| GivenValue { supertypes: Vec::new(), range, is_function: false, name: None, type_: None }).collect();
    vec![MemberStep {
        arguments: Some(given.len()),
        given,
        kind: StepKind::LambdaParameter(LambdaParameter { function, index, count, otherwise }),
        ..call(method)
    }]
}

/// Where each of a Java call's `arguments` is, and which of them `lambda` is.
fn given_with(arguments: Node, lambda: Node) -> Option<(Vec<Range<usize>>, usize)> {
    let mut cursor = arguments.walk();
    let given: Vec<Node> = arguments.named_children(&mut cursor).filter(|given| !given.is_extra() && !given.is_error()).collect();
    let function = given.iter().position(|given| *given == lambda)?;
    Some((given.iter().map(Node::byte_range).collect(), function))
}

/// What the parameter `name` of `lambda` is: its written type, else what the
/// method given the lambda gives to it.
fn lambda_parameter_java<'a>(lambda: Node<'a>, source: &str, name: &str) -> Option<Declared<'a>> {
    if let Some(written) = parameter_type(lambda, source, name).filter(|written| written != "var") {
        return Some(Declared::Type(written));
    }
    let parameters = lambda.child_by_field_name("parameters")?;
    let mut cursor = parameters.walk();
    let names: Vec<Node> = match parameters.kind() {
        "identifier" => vec![parameters],
        "formal_parameters" => {
            parameters.named_children(&mut cursor).filter_map(|parameter| parameter.child_by_field_name("name")).collect()
        }
        _ => parameters.named_children(&mut cursor).filter(|parameter| parameter.kind() == "identifier").collect(),
    };
    let index = names.iter().position(|parameter| &source[parameter.byte_range()] == name)?;
    let call_given = |argument: Node<'a>| argument.parent()?.parent().filter(|call| call.kind() == "method_invocation");
    let is_of_collectors = |call: &Node| {
        let object = call.child_by_field_name("object").map(|object| &source[object.byte_range()]);
        object.is_some_and(|object| matches!(object.split('.').next(), Some("Collectors" | "Comparator")))
    };
    if let Some(collector) = call_given(lambda).filter(|call| is_of_collectors(call) && source[call.byte_range()].starts_with("Collectors")) {
        return Some(Declared::Collected(collector, (index, names.len())));
    }
    let mut call = call_given(lambda);
    let is_collected = names.len() == 1 && call.as_ref().is_some_and(is_of_collectors);
    // `Comparator.comparing(order -> ...)` is given what the stream sorts.
    while let Some(collector) = call.filter(|call| names.len() == 1 && is_of_collectors(call)) {
        call = call_given(collector);
    }
    let creation = lambda.parent().and_then(|list| list.parent()).filter(|call| call.kind() != "method_invocation");
    if let Some((creation, created)) = creation.and_then(|creation| Some((creation, created_java(creation)?))) {
        let (given, function) = given_with(creation.child_by_field_name("arguments")?, lambda)?;
        let steps = lambda_parameter("", given, function, (index, names.len()), false);
        return Some(Declared::OfFunction(created, steps));
    }
    let part = call.and_then(|call| {
        let name = call.child_by_field_name("name")?;
        let method = &source[name.byte_range()];
        let object = call.child_by_field_name("object");
        if is_collected {
            return Some(Declared::Value(object?, steps_to_lambda_parameter(method, index, names.len())?));
        }
        let (given, function) = given_with(call.child_by_field_name("arguments")?, lambda)?;
        let steps = lambda_parameter(method, given, function, (index, names.len()), object.is_some());
        Some(object.map_or_else(|| Declared::OfFunction(name, steps.clone()), |object| Declared::Value(object, steps.clone())))
    });
    Some(part.unwrap_or(Declared::Unknown))
}

/// The type whose constructor `creation` calls, as it is written there or where
/// the type around is declared: `new Reply<Line>(..)`, `super(..)`, `this(..)`
/// and an enum's constant.
fn created_java(creation: Node) -> Option<Node> {
    let around = |kinds: &[&str]| {
        std::iter::successors(creation.parent(), Node::parent).find(|node| kinds.contains(&node.kind()))
    };
    match creation.kind() {
        "object_creation_expression" => creation.child_by_field_name("type"),
        "enum_constant" => around(&["enum_declaration"])?.child_by_field_name("name"),
        "explicit_constructor_invocation" => {
            let declaration = around(&["class_declaration", "enum_declaration", "record_declaration"])?;
            match creation.child_by_field_name("constructor")?.kind() {
                "super" => declaration.child_by_field_name("superclass")?.named_child(0),
                _ => declaration.child_by_field_name("name"),
            }
        }
        _ => None,
    }
}

/// What a scope around the cursor (a loop, a lambda, a method or a type)
/// declares `name` with. `None` for any other node.
fn declared_in_scope_java<'a>(scope: Node<'a>, source: &str, cursor_byte: usize, name: &str) -> Option<Declared<'a>> {
    match scope.kind() {
        // `for (Foo foo : foos)`
        "enhanced_for_statement" => {
            let variable = scope.child_by_field_name("name")?;
            let type_node = scope.child_by_field_name("type")?;
            let values = scope.child_by_field_name("value")?;
            let is_it = &source[variable.byte_range()] == name && cursor_byte > values.end_byte();
            is_it.then(|| match variable_type(type_node, Some(values), source) {
                Declared::Value(values, _) => Declared::Value(values, steps_to_element()),
                written => written,
            })
        }
        "lambda_expression" => lambda_parameter_java(scope, source, name),
        "method_declaration" | "constructor_declaration" | "compact_constructor_declaration" | "static_initializer" => {
            parameter_type(scope, source, name)
                .map(Declared::Type)
                .or_else(|| local_variable(scope, source, name, cursor_byte))
        }
        "class_declaration" | "interface_declaration" | "enum_declaration" | "record_declaration"
        | "object_creation_expression" | "enum_constant" => {
            // Statics too: a type's own code names them bare.
            let fields = type_body_java(scope).map(|body| fields_in_class_body(body, source, true, true));
            record_components(scope, source)
                .into_iter()
                .chain(enum_constants(scope, source))
                .chain(fields.unwrap_or_default())
                .find(|field| field.name == name)
                .map(|field| Declared::Type(field.java_type))
        }
        _ => None,
    }
}

/// What the variable `name` is declared with at `cursor_byte`, nearest scope
/// first: a loop's variable or a lambda's parameters, a method's parameters,
/// then its local variables, then the fields of the type around it, then whatever is around that type. `None` if nothing in
/// scope declares `name`.
pub(crate) fn declared_java<'a>(tree: &'a Tree, source: &str, cursor_byte: usize, name: &str) -> Option<Declared<'a>> {
    let mut scope = tree
        .root_node()
        .named_descendant_for_byte_range(cursor_byte, cursor_byte)?;
    loop {
        if let Some(declared) = declared_in_scope_java(scope, source, cursor_byte, name) {
            return Some(declared);
        }
        scope = scope.parent()?;
    }
}

// --- Kotlin ---
//
// None of the node kinds below (`parameter`, `class_parameter`,
// `variable_declaration`, `property_declaration`, `class_parameters`,
// `function_value_parameters`) carry field names in
// `tree-sitter-kotlin-ng`'s own `node-types.json` (verified fresh against
// 1.1.0's grammar, per `TECHNICAL_DEBT.md` #3's discipline) — everything
// here is `child_by_kind`, never `child_by_field_name`.

pub(crate) fn child_by_kind<'a>(node: Node<'a>, kind: &str) -> Option<Node<'a>> {
    let mut cursor = node.walk();
    node.children(&mut cursor).find(|c| c.kind() == kind)
}

/// `parameter`/`class_parameter` both shape as `identifier` then a type
/// node (concretely `user_type` or another `type` subtype — `type` itself
/// never appears as a literal node kind) as their two relevant named
/// children, `class_parameter` additionally allowing an optional
/// `modifiers` before and a default-value `expression` after. Taking the
/// first non-`identifier`/non-`modifiers` named child as the type relies
/// on `type` always preceding a default `expression` in source order,
/// true for both node kinds.
pub(crate) fn identifier_and_type_children<'a>(node: Node<'a>) -> (Option<Node<'a>>, Option<Node<'a>>) {
    let mut identifier = None;
    let mut type_node = None;
    let mut cursor = node.walk();
    for child in node.named_children(&mut cursor) {
        match child.kind() {
            "identifier" if identifier.is_none() => identifier = Some(child),
            "modifiers" => {}
            _ if type_node.is_none() => type_node = Some(child),
            _ => {}
        }
    }
    (identifier, type_node)
}

/// The class or named `object` around `node`.
pub(crate) fn enclosing_class_kotlin(node: Node) -> Option<Node> {
    let mut node = node;
    loop {
        if matches!(node.kind(), "class_declaration" | "object_declaration") {
            return Some(node);
        }
        node = node.parent()?;
    }
}

/// The body of a Kotlin type, an `enum class` included.
pub(crate) fn type_body_kotlin(node: Node) -> Option<Node> {
    child_by_kind(node, "class_body").or_else(|| child_by_kind(node, "enum_class_body"))
}

/// The type `declaration` extends, when it is an extension function or
/// property (`fun Foo.bar()`).
pub(crate) fn receiver_type_node(declaration: Node) -> Option<Node> {
    if !matches!(declaration.kind(), "function_declaration" | "anonymous_function" | "property_declaration") {
        return None;
    }
    let mut cursor = declaration.walk();
    // Past the name or the parameters, a type is the one returned.
    declaration
        .named_children(&mut cursor)
        .take_while(|c| !matches!(c.kind(), "identifier" | "variable_declaration" | "function_value_parameters"))
        .find(|c| matches!(c.kind(), "user_type" | "nullable_type" | "parenthesized_type"))
}

/// What `this` is in Kotlin when it is not the type around.
pub(crate) enum This<'a> {
    /// An extension's: the type it extends.
    Extended(Node<'a>),
    /// A lambda's, as in `order.apply { }` and `with(order) { }`: the value.
    Value(Node<'a>),
    /// A lambda's, if the function it is given to makes it one.
    Given(LambdaCall<'a, 'a>),
}

/// What gives `this` a type at `node`, the nearest first, up to the type
/// around.
pub(crate) fn this_kotlin<'a>(node: Node<'a>, source: &'a str) -> Vec<This<'a>> {
    let this_type = KOTLIN_TYPES.around(node);
    let around = std::iter::successors(Some(node), |node| node.parent()).take_while(|node| this_type != Some(*node));
    let this = |node: Node<'a>| match receiver_type_node(node) {
        Some(receiver) => Some(This::Extended(receiver)),
        None => this_of_lambda(node, source),
    };
    around.filter_map(this).collect()
}

/// What `this` may be in `lambda` that it is not around it.
pub(crate) fn this_of_lambda<'a>(lambda: Node<'a>, source: &'a str) -> Option<This<'a>> {
    if lambda.kind() != "lambda_literal" {
        return None;
    }
    let call = LambdaCall::of(lambda, source)?;
    match call.function {
        "apply" | "run" if call.value.is_some() => call.value.map(This::Value),
        "with" => last_child(child_by_kind(call.arguments?, "value_argument")?).map(This::Value),
        // Those whose lambda is known to be given a value, and no `this`.
        "also" | "let" | "takeIf" | "takeUnless" | "use" | "map" | "filter" | "forEach" if call.value.is_some() => None,
        _ => Some(This::Given(call)),
    }
}

/// What `this@label` is, should `node` be what has that label: an extension
/// function of that name, or a lambda that is given to one or has it written
/// before it.
pub(crate) fn this_labelled<'a>(node: Node<'a>, source: &'a str, label: &str) -> Option<This<'a>> {
    if let Some(extended) = receiver_type_node(node) {
        let name = node.child_by_field_name("name")?;
        return (&source[name.byte_range()] == label).then_some(This::Extended(extended));
    }
    if node.kind() != "lambda_literal" {
        return None;
    }
    let written = source[..node.start_byte()].trim_end().strip_suffix('@');
    let has_label = match written {
        Some(before) => before.strip_suffix(label).is_some_and(|before| !before.ends_with(|c: char| c.is_alphanumeric() || c == '_')),
        None => LambdaCall::of(node, source).is_some_and(|call| call.function == label),
    };
    has_label.then(|| this_of_lambda(node, source))?
}

fn parameter_type_kotlin(function: Node, source: &str, name: &str) -> Option<String> {
    let params = child_by_kind(function, "function_value_parameters")?;
    let mut cursor = params.walk();
    for param in params.named_children(&mut cursor) {
        if param.kind() != "parameter" {
            continue;
        }
        let (ident, ty) = identifier_and_type_children(param);
        if ident.is_some_and(|n| &source[n.byte_range()] == name) {
            return ty.map(|n| source[n.byte_range()].to_string());
        }
    }
    None
}

fn primary_constructor_class_parameter_type(class_node: Node, source: &str, name: &str) -> Option<String> {
    let primary_constructor = child_by_kind(class_node, "primary_constructor")?;
    let class_parameters = child_by_kind(primary_constructor, "class_parameters")?;
    let mut cursor = class_parameters.walk();
    for param in class_parameters.named_children(&mut cursor) {
        if param.kind() != "class_parameter" {
            continue;
        }
        let (ident, ty) = identifier_and_type_children(param);
        if ident.is_some_and(|n| &source[n.byte_range()] == name) {
            return ty.map(|n| source[n.byte_range()].to_string());
        }
    }
    None
}

/// A `property_declaration`'s type: its `variable_declaration` child's own
/// explicit `type` if there is one, checked *first* and returned without
/// ever looking at the initializer — otherwise what the initializer says by
/// itself (`expression_type_kotlin`).
pub(crate) fn property_declaration_type(property: Node, source: &str) -> Option<String> {
    let var_decl = child_by_kind(property, "variable_declaration")?;
    let (_, explicit_type) = identifier_and_type_children(var_decl);
    if let Some(explicit_type) = explicit_type {
        return Some(source[explicit_type.byte_range()].to_string());
    }

    expression_type_kotlin(property_value(property, source)?, source)
}

/// The expression a property's value comes from: the one after its `=`, the
/// last of its `by lazy { }`, or what its `get()` returns.
pub(crate) fn property_value<'a>(property: Node<'a>, source: &str) -> Option<Node<'a>> {
    if let Some(value) = expression_after_equals(property) {
        return Some(value);
    }
    if let Some(delegate) = child_by_kind(property, "property_delegate") {
        let is_lazy = |call: &Node| source[call.byte_range()].split(['(', '{', '<', ' ']).next() == Some("lazy");
        let call = delegate.named_child(0).filter(is_lazy)?;
        return last_child(child_by_kind(child_by_kind(call, "annotated_lambda")?, "lambda_literal")?);
    }
    let body = child_by_kind(child_by_kind(property, "getter")?, "function_body")?;
    expression_after_equals(body).or_else(|| {
        let last = last_child(child_by_kind(body, "block")?)?;
        last_child(Some(last).filter(|last| last.kind() == "return_expression")?)
    })
}

/// The last child of `node` that is not a comment.
pub(crate) fn last_child(node: Node) -> Option<Node> {
    let mut cursor = node.walk();
    node.named_children(&mut cursor).filter(|child| !child.is_extra()).last()
}

/// The expression after `node`'s own `=`: a property's initializer, or the
/// body of a function written `fun f() = ...`.
pub(crate) fn expression_after_equals(node: Node) -> Option<Node> {
    let mut cursor = node.walk();
    node.children(&mut cursor)
        .skip_while(|child| child.kind() != "=")
        .skip(1)
        .find(|child| !child.is_extra())
}

/// The type `expression` has by its form alone: a literal's, or the class of
/// what looks like a constructor call (a bare, uppercase-leading callee), its
/// type arguments included, or the one `listOf<Foo>()` and its like create. This
/// is not real type inference — anything else (another function call, an
/// existing variable) is `None` rather than a wrong guess.
pub(crate) fn expression_type_kotlin(expression: Node, source: &str) -> Option<String> {
    let text = &source[expression.byte_range()];
    let type_name = match expression.kind() {
        "string_literal" | "multiline_string_literal" => "String",
        "character_literal" => "Char",
        // The grammar has no node of their own for these.
        _ if matches!(text, "true" | "false") => "Boolean",
        "float_literal" if text.ends_with(['f', 'F']) => "Float",
        "float_literal" => "Double",
        "number_literal" => return number_type_kotlin(text).map(str::to_string),
        // `-1`: the sign changes nothing.
        "unary_expression" if text.starts_with('-') => {
            let number = expression.named_child(0)?;
            return matches!(number.kind(), "number_literal" | "float_literal")
                .then(|| expression_type_kotlin(number, source))?;
        }
        // The grammar takes `Box<Foo>(1)` for two comparisons.
        "call_expression" | "binary_expression" => return called_type_kotlin(expression, text),
        _ => return None,
    };
    Some(type_name.to_string())
}

/// Whether `expression`, which `expression_type_kotlin` tells the type of, may
/// tell its type arguments too, by the values given: `Box(order)`.
pub(crate) fn is_open_creation(expression: Node) -> bool {
    let is_given_any = |arguments: Node| arguments.named_child_count() > 0;
    expression.kind() == "call_expression"
        && child_by_kind(expression, "type_arguments").is_none()
        && child_by_kind(expression, "value_arguments").is_some_and(is_given_any)
}

/// Whether a member listed as a `type_text` has it from `value`, which may tell
/// its type arguments too: `Box` of `val box = Box(order)`, but not a type
/// written for it.
pub(crate) fn is_told_by_creation(value: Node, source: &str, type_text: &str) -> bool {
    is_open_creation(value) && expression_type_kotlin(value, source).is_some_and(|told| told == type_text)
}

/// The type `text`, the source of `call`, creates: `Box<Foo>` of `Box<Foo>(1)`.
fn called_type_kotlin(call: Node, text: &str) -> Option<String> {
    let is_type_char = |c: char| c.is_alphanumeric() || c.is_whitespace() || "_.,<>?*".contains(c);
    let callee = match call.kind() {
        "call_expression" => {
            let name = call.named_child(0).filter(|callee| callee.kind() == "identifier")?;
            let end = child_by_kind(call, "type_arguments").unwrap_or(name).end_byte();
            &text[..end - call.start_byte()]
        }
        _ => {
            let arguments = call.child_by_field_name("right").filter(|right| right.kind() == "parenthesized_expression")?;
            let callee = text[..arguments.start_byte() - call.start_byte()].trim_end();
            Some(callee).filter(|callee| callee.ends_with('>') && callee.chars().all(is_type_char))?
        }
    };
    let (name, arguments) = callee.split_at(callee.find('<').unwrap_or(callee.len()));
    if name.starts_with(char::is_uppercase) {
        return Some(callee.to_string());
    }
    let created = created_by(name.trim_end()).filter(|_| !arguments.is_empty())?;
    Some(format!("{created}{arguments}"))
}

/// `Int`, or `Long` with an `L` or when the value does not fit. An unsigned
/// number is `None`.
fn number_type_kotlin(literal: &str) -> Option<&'static str> {
    let digits = literal.replace('_', "").to_lowercase();
    if digits.ends_with('l') {
        return (!digits.ends_with("ul")).then_some("Long");
    }
    let value = match (digits.strip_prefix("0x"), digits.strip_prefix("0b")) {
        (Some(hex), _) => u64::from_str_radix(hex, 16),
        (_, Some(binary)) => u64::from_str_radix(binary, 2),
        _ => digits.parse(),
    }
    .ok()?;
    Some(if value <= i32::MAX as u64 { "Int" } else { "Long" })
}

/// What the property `name` that `property` declares has: the type written, or
/// told by the form of its value, else that value.
fn declared_by_property<'a>(property: Node<'a>, source: &str, name: &str) -> Option<Declared<'a>> {
    let value = property_value(property, source);
    let destructured = child_by_kind(property, "multi_variable_declaration");
    let pattern = destructured.or_else(|| child_by_kind(property, "variable_declaration"))?;
    let declared = declared_by_pattern(pattern, source, name, value.map(Origin::Value), Vec::new())?;
    match value.and_then(|value| expression_type_kotlin(value, source)) {
        Some(told) if destructured.is_none() && !value.is_some_and(is_open_creation) && matches!(declared, Declared::Value(..)) => Some(Declared::Type(told)),
        _ => Some(declared),
    }
}

/// What the steps to a variable start from.
#[derive(Clone, Copy)]
enum Origin<'a> {
    Value(Node<'a>),
    /// `Declared::OfFunction`
    Function(Node<'a>),
}

impl<'a> Origin<'a> {
    fn leading(self, steps: Vec<MemberStep>) -> Declared<'a> {
        match self {
            Self::Value(value) => Declared::Value(value, steps),
            Self::Function(name) => Declared::OfFunction(name, steps),
        }
    }
}

/// What the variable `name` of `pattern` has: a `foo` or a `(foo, bar)` that is
/// given what `steps` lead to from `origin`.
fn declared_by_pattern<'a>(
    pattern: Node,
    source: &str,
    name: &str,
    origin: Option<Origin<'a>>,
    mut steps: Vec<MemberStep>,
) -> Option<Declared<'a>> {
    let type_if_named = |variable: Node| {
        let (identifier, written) = identifier_and_type_children(variable);
        let is_it = identifier.is_some_and(|identifier| &source[identifier.byte_range()] == name);
        is_it.then(|| written.map(|written| source[written.byte_range()].to_string()))
    };
    let written = if pattern.kind() == "multi_variable_declaration" {
        let mut cursor = pattern.walk();
        let variables = pattern.named_children(&mut cursor).filter(|part| part.kind() == "variable_declaration");
        let (index, written) =
            variables.enumerate().find_map(|(index, part)| Some((index, type_if_named(part)?)))?;
        steps.push(component(index));
        written
    } else {
        type_if_named(pattern)?
    };
    Some(match (written, origin) {
        (Some(written), _) => Declared::Type(written),
        (None, Some(origin)) => origin.leading(steps),
        (None, None) => Declared::Unknown,
    })
}

/// Whether `node` declares the property `name`.
pub(crate) fn is_property_named(node: Node, source: &str, name: &str) -> bool {
    node.kind() == "property_declaration"
        && child_by_kind(node, "variable_declaration")
            .and_then(|declaration| identifier_and_type_children(declaration).0)
            .is_some_and(|identifier| &source[identifier.byte_range()] == name)
}

/// Kotlin's counterpart of `local_variable`.
fn local_property<'a>(root: Node<'a>, source: &str, name: &str, cursor_byte: usize) -> Option<Declared<'a>> {
    let mut best: Option<(usize, Declared<'a>)> = None;
    walk_tree(root, |node, _| {
        if node.start_byte() > cursor_byte {
            return Walk::Skip;
        }
        if node.kind() == "property_declaration"
            && node.end_byte() < cursor_byte
            && best.as_ref().is_none_or(|(start, _)| node.start_byte() >= *start)
            && let Some(declared) = declared_by_property(node, source, name)
        {
            best = Some((node.start_byte(), declared));
        }
        Walk::Descend
    });
    best.map(|(_, declared)| declared)
}

/// The call a Kotlin lambda is given to.
pub(crate) struct LambdaCall<'t, 's> {
    /// What the function is called on.
    pub value: Option<Node<'t>>,
    pub function: &'s str,
    /// Its name, or the type a constructor called without one is of:
    /// `Reply<Line>` in `class Page : Reply<Line>({ })`, `function` being empty.
    pub name: Node<'t>,
    /// The ones in parentheses, before a lambda after them.
    arguments: Option<Node<'t>>,
    /// Where each value it is given is, and which of them the lambda is.
    pub given: Vec<Range<usize>>,
    pub at: usize,
    /// Where the lambda starts.
    pub lambda: usize,
}

impl<'t, 's> LambdaCall<'t, 's> {
    /// `None` when `lambda` is no function's argument.
    fn of(lambda: Node<'t>, source: &'s str) -> Option<Self> {
        let values_of = |list: Node<'t>| {
            let mut cursor = list.walk();
            list.named_children(&mut cursor).filter(|value| value.kind() == "value_argument").collect::<Vec<_>>()
        };
        if let Some(callee) = called_with_types(lambda, source) {
            let (value, name) = value_and_name(callee)?;
            return Some(Self { value, function: &source[name.byte_range()], name, arguments: None, given: vec![lambda.byte_range()], at: 0, lambda: lambda.start_byte() });
        }
        let mut call = lambda.parent()?;
        let mut given: Option<(Vec<Range<usize>>, usize)> = None;
        while matches!(call.kind(), "annotated_lambda" | "value_argument" | "value_arguments") {
            if call.kind() == "value_arguments" {
                let values = values_of(call);
                let at = values.iter().position(|value| value.byte_range().contains(&lambda.start_byte()))?;
                given = Some((values.iter().map(Node::byte_range).collect(), at));
            }
            call = call.parent()?;
        }
        if call.kind() != "call_expression" {
            let (given, at) = given?;
            return Some(Self { value: None, function: "", name: created_kotlin(call, source)?, arguments: None, given, at, lambda: lambda.start_byte() });
        }
        // `fold(0) { }` is a call of what `fold(0)` gives.
        let (mut callee, mut arguments) = (call.named_child(0)?, None);
        while callee.kind() == "call_expression" {
            arguments = child_by_kind(callee, "value_arguments");
            callee = callee.named_child(0)?;
        }
        let (value, function) = value_and_name(callee)?;
        let (given, at) = given.unwrap_or_else(|| {
            // After the parentheses.
            let mut given: Vec<Range<usize>> = arguments.map(values_of).unwrap_or_default().iter().map(Node::byte_range).collect();
            given.push(lambda.byte_range());
            let at = given.len() - 1;
            (given, at)
        });
        Some(Self { value, function: &source[function.byte_range()], name: function, arguments, given, at, lambda: lambda.start_byte() })
    }

    /// What names the type created, should the call create one: `Dialog.Button`
    /// in `Dialog.Button { }`, or the function, called on nothing. `None` for a
    /// function called on a value.
    pub fn created(&self, source: &str) -> Option<Node<'t>> {
        if self.value.is_none() {
            return Some(self.name);
        }
        let path = self.name.parent().filter(|_| starts_with_a_capital(self.function))?;
        let is_path = |written: &str| written.chars().all(|c| c.is_alphanumeric() || matches!(c, '_' | '.'));
        is_path(&source[path.byte_range()]).then_some(path)
    }
}

/// The type whose constructor `call`, which is written without its name or in a
/// class's header, calls: `class Page : Reply<Line>({ })`, `super({ })`,
/// `this({ })` and an enum's entry.
fn created_kotlin<'t>(call: Node<'t>, source: &str) -> Option<Node<'t>> {
    let declaration = || std::iter::successors(call.parent(), Node::parent).find(|node| node.kind() == "class_declaration");
    match call.kind() {
        "constructor_invocation" => child_by_kind(call, "user_type"),
        "enum_entry" => declaration()?.child_by_field_name("name"),
        "constructor_delegation_call" if source[call.byte_range()].starts_with("super") => {
            // The class is by custom the first of them.
            let first = child_by_kind(declaration()?, "delegation_specifiers")?.named_child(0)?;
            child_by_kind(first, "user_type")
        }
        "constructor_delegation_call" => declaration()?.child_by_field_name("name"),
        _ => None,
    }
}

/// The values that `compareBy { }`, given to a function called on them, is to
/// compare: `orders` in `orders.sortedWith(compareBy { it.total })`.
fn compared_by<'t>(call: &LambdaCall<'t, '_>, source: &str) -> Option<Node<'t>> {
    let is_comparator = call.value.is_none() && matches!(call.function, "compareBy" | "compareByDescending");
    let mut node = call.name.parent().filter(|_| is_comparator)?;
    if source[call.name.end_byte()..].trim_start().starts_with('<') {
        return None;
    }
    // The call has another in it when it is given a function in parentheses too.
    while node.kind() == "call_expression" {
        node = node.parent()?;
    }
    let given_to = node.parent().filter(|_| node.kind() == "value_argument")?.parent()?;
    let function = given_to.child(0).filter(|function| given_to.kind() == "call_expression" && function.kind() == "navigation_expression")?;
    function.named_child(0)
}

/// What `callee` is called on, and its name.
fn value_and_name(callee: Node) -> Option<(Option<Node>, Node)> {
    Some(match callee.kind() {
        "navigation_expression" => (callee.named_child(0), last_child(callee)?),
        _ => (None, callee),
    })
}

/// `compareBy` in `compareBy<Order> { }`, given `lambda`. The grammar takes it
/// for two comparisons, `(compareBy < Order) > { }`, which no code has.
fn called_with_types<'t>(lambda: Node<'t>, source: &str) -> Option<Node<'t>> {
    let compared = |node: Node<'t>, with: &str| {
        let (left, right) = (node.child_by_field_name("left")?, node.child_by_field_name("right")?);
        let is_with = node.kind() == "binary_expression" && source[left.end_byte()..right.start_byte()].trim() == with;
        is_with.then_some((left, right))
    };
    // `f<Order>({ })`
    let lambda = lambda.parent().filter(|around| around.kind() == "parenthesized_expression").unwrap_or(lambda);
    let (types, given) = compared(lambda.parent()?, ">")?;
    if given != lambda {
        return None;
    }
    if let Some((callee, _)) = compared(types, "<") {
        return Some(callee);
    }
    // `g(f<A, B> { })`: to the grammar `f < A` is another value given to `g`.
    let mut value = lambda.parent()?.parent().filter(|value| value.kind() == "value_argument")?;
    let is_type = |node: Node| matches!(node.kind(), "identifier" | "navigation_expression");
    while is_type(types) {
        value = value.prev_named_sibling()?;
        let other = value.named_child(0)?;
        match compared(other, "<") {
            Some((callee, first)) => return is_type(first).then_some(callee),
            None if is_type(other) => {}
            None => return None,
        }
    }
    None
}

/// What the parameter `name` of `lambda`, `it` included, is: its written type,
/// else what the function given the lambda gives to it.
fn lambda_parameter_kotlin<'a>(lambda: Node<'a>, source: &str, name: &str) -> Option<Declared<'a>> {
    let call = LambdaCall::of(lambda, source);
    let function = call.as_ref().map_or("", |call| call.function);
    let compared = call.as_ref().and_then(|call| compared_by(call, source));
    // What the call is of, and the steps from there.
    let part = |index: usize, count: usize| {
        let Some(call) = &call else { return (None, Vec::new()) };
        if let Some(values) = compared {
            return (Some(Origin::Value(values)), steps_to_element());
        }
        let steps = lambda_parameter(call.function, call.given.clone(), call.at, (index, count), call.value.is_some());
        (call.created(source).map(Origin::Function).or(call.value.map(Origin::Value)), steps)
    };

    let Some(parameters) = child_by_kind(lambda, "lambda_parameters") else {
        if name != "it" || has_no_it(function) {
            return None;
        }
        let (origin, steps) = part(0, 1);
        return Some(origin.map_or(Declared::Unknown, |origin| origin.leading(steps)));
    };
    let mut cursor = parameters.walk();
    let patterns: Vec<Node> = parameters.named_children(&mut cursor).filter(|child| !child.is_extra()).collect();
    patterns.iter().enumerate().find_map(|(index, pattern)| {
        let (origin, steps) = part(index, patterns.len());
        declared_by_pattern(*pattern, source, name, origin, steps)
    })
}

/// What the variable `name` of `for (name in values)` has, in the loop's body.
fn loop_variable_kotlin<'a>(scope: Node<'a>, source: &str, name: &str, cursor_byte: usize) -> Option<Declared<'a>> {
    let mut cursor = scope.walk();
    let mut parts = scope.named_children(&mut cursor).filter(|part| !part.is_extra());
    let pattern = parts.find(|part| matches!(part.kind(), "variable_declaration" | "multi_variable_declaration"))?;
    let values = parts.next().filter(|values| values.end_byte() < cursor_byte)?;
    declared_by_pattern(pattern, source, name, Some(Origin::Value(values)), steps_to_element())
}

fn class_body_property<'a>(class_body: Node<'a>, source: &str, name: &str) -> Option<Declared<'a>> {
    let mut cursor = class_body.walk();
    class_body
        .named_children(&mut cursor)
        .find(|member| is_property_named(*member, source, name))
        .and_then(|property| declared_by_property(property, source, name))
}

/// What a scope around the cursor (a loop, a lambda, a function or a type)
/// declares `name` with.
/// A type's constructor `val`/`var`s come before its body's properties. `None`
/// for any other node.
fn declared_in_scope_kotlin<'a>(scope: Node<'a>, source: &str, cursor_byte: usize, name: &str) -> Option<Declared<'a>> {
    match scope.kind() {
        "function_declaration" => parameter_type_kotlin(scope, source, name)
            .map(Declared::Type)
            .or_else(|| local_property(scope, source, name, cursor_byte)),
        "for_statement" => local_property(scope, source, name, cursor_byte)
            .or_else(|| loop_variable_kotlin(scope, source, name, cursor_byte)),
        "lambda_literal" => local_property(scope, source, name, cursor_byte)
            .or_else(|| lambda_parameter_kotlin(scope, source, name)),
        "class_declaration" | "object_declaration" | "companion_object" | "object_literal" => {
            primary_constructor_class_parameter_type(scope, source, name)
                .map(Declared::Type)
                .or_else(|| class_body_property(type_body_kotlin(scope)?, source, name))
        }
        _ => None,
    }
}

/// What the variable `name` is declared with at `cursor_byte` in Kotlin,
/// nearest scope first: a function's parameters, then its local properties,
/// then the members of the type around it, so a local `val repo` shadows a
/// constructor's `val repo`. An object expression or a local class also sees
/// what is around it; the search ends at a type that is a member of another or
/// of the file. With it comes the type when it is a member of one.
pub(crate) fn declared_kotlin<'a>(
    tree: &'a Tree,
    source: &str,
    cursor_byte: usize,
    name: &str,
) -> Option<(Declared<'a>, Option<Node<'a>>)> {
    let mut scope = tree
        .root_node()
        .named_descendant_for_byte_range(cursor_byte, cursor_byte)?;
    loop {
        let is_type = matches!(scope.kind(), "class_declaration" | "object_declaration" | "companion_object");
        if let Some(declared) = declared_in_scope_kotlin(scope, source, cursor_byte, name) {
            let is_member = is_type || scope.kind() == "object_literal";
            return Some((declared, is_member.then_some(scope)));
        }
        let parent = scope.parent()?;
        if is_type && matches!(parent.kind(), "class_body" | "enum_class_body" | "source_file") {
            return None;
        }
        scope = parent;
    }
}

#[cfg(test)]
#[path = "identifier_type_test.rs"]
mod identifier_type_test;

#[cfg(test)]
#[path = "identifier_type_kotlin_test.rs"]
mod identifier_type_kotlin_test;
