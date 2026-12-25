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

mod calls;
mod following;
mod members;
mod names;
mod returned;
mod this_type;
mod values;

use std::cell::Cell;
use std::ops::Range;

use fg_extension::{
    MemberKind, MemberStep, MemberView, ReceiverType, StepKind, TakenLambda, TypeDeclaration, TypeMember, Walk,
    split_name, walk_tree,
};
use tree_sitter::{Node, Tree};
use crate::function_types::{named_values_of_function, receiver_of_function};
use crate::jvm_library::shown;
use crate::lambda_names::names_of_values;
use crate::inferred_arguments;
use crate::fields::{FieldInfo, body_members, fields_in_type, type_body_java};
use crate::identifier_type::{
    This, child_by_kind, enclosing_class_kotlin, is_told_by_creation, this_of_lambda, type_body_kotlin,
};
use crate::kotlin_members::{
    all_kotlin_functions_in_type, data_class_functions, kotlin_component_type, kotlin_function_signature,
    kotlin_functions_in_type, kotlin_member_value, kotlin_nested_types, kotlin_properties_in_type,
    kotlin_static_members, kotlin_superclass_name,
};
use crate::methods::{
    MethodSignature, all_methods_in_type, enclosing_class, inherited_methods, method_signature, methods_in_type, methods_of_a_value,
    superclass_name,
};
use crate::kotlin_view::with_arguments;
use crate::constructors::constructors;
use crate::library_types::{CONSTRUCTOR, UNKNOWN, holds_others, member_of_holder, name_and_arguments};
use crate::lombok_members::{delegates, extended_builder, field_name_constants, generated_type};
use crate::receiver_chain::{Link, chain_before};
use crate::static_members::{nested_types, static_members};
use crate::type_names::{JAVA_TYPES, KOTLIN_TYPES, TypeKinds, aliased};
use crate::type_parameters::{in_words_of, type_parameters};
use crate::type_signature::TypeArguments;
use crate::{JAVA, KOTLIN};

pub use members::types_with_fields;
use members::{field_member, method_member, type_member};
use values::is_function;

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

/// Every type `type_name` extends or implements, the superclass first, then the
/// ones the compiler adds: `Enum` to an enum, `Object` to all. In Kotlin those
/// two are for the Java files that use the type. The types whose methods
/// Lombok's `@Delegate` hands on come last, seen from `Outside`.
pub fn supertypes(language_id: &str, tree: &Tree, source: &str, type_name: &str) -> Vec<ReceiverType> {
    let Some(model) = Model::of(language_id, tree, source) else {
        return Vec::new();
    };
    let (type_name, arguments) = model.with_its_arguments(type_name);
    let arguments = in_words_of(language_id, arguments);
    let declaration = model.types.find(tree, source, type_name);
    let generated = language_id == JAVA && declaration.is_none();
    if declaration.is_none() && !(generated && generated_type(tree, source, type_name).is_some()) {
        return Vec::new();
    }
    let kind = declaration.map(|declaration| declaration.kind()).unwrap_or_default();
    if let Some(aliased) = declaration.and_then(aliased).map(|aliased| &source[aliased.byte_range()]) {
        // What it names has the members.
        let is_function = aliased.contains("->");
        let named = || model.receiver(model.type_named(type_name, &with_arguments(aliased, &arguments)), MemberView::Inherited);
        return if is_function { Vec::new() } else { vec![named()] };
    }
    let mut written: Vec<String> = match kind {
        // A constant or an entry with a body extends its enum.
        "enum_constant" | "enum_entry" => supertype(language_id, tree, source, type_name).into_iter().collect(),
        _ => declaration.into_iter().flat_map(written_supertypes).map(|written| source[written.byte_range()].to_string()).collect(),
    };
    let is_enum = kind == "enum_declaration"
        || declaration.is_some_and(|declaration| child_by_kind(declaration, "enum_class_body").is_some())
        || (generated && field_name_constants(tree, source, type_name).is_some_and(|(_, is_enum)| is_enum));
    if is_enum {
        written.push(format!("java.lang.Enum<{type_name}>"));
    } else if kind == "record_declaration" {
        written.push("java.lang.Record".to_string());
    }
    written.push("java.lang.Object".to_string());
    let named = |written: &String, view| model.receiver(model.type_named(type_name, &with_arguments(written, &arguments)), view);
    let mut supertypes: Vec<ReceiverType> = written.iter().map(|written| named(written, MemberView::Inherited)).collect();
    if language_id == JAVA {
        if let Some(builder) = extended_builder(tree, source, type_name) {
            let superclass = model.type_named(&builder.owner, &builder.superclass);
            let written = format!("{}.{}", superclass.split('<').next().unwrap_or_default(), builder.class_name);
            supertypes.insert(0, model.receiver(written, MemberView::Inherited));
        }
        let delegates = declaration.map(|declaration| delegates(tree, source, declaration)).unwrap_or_default();
        supertypes.extend(delegates.iter().map(|delegate| ReceiverType {
            excluded: delegate.excluded.iter().map(|written| named(written, MemberView::Outside)).collect(),
            ..named(&delegate.written, MemberView::Outside)
        }));
    }
    supertypes
}

/// The type `written` stands for, in an answer of the project's library.
pub fn written_type(language_id: &str, tree: &Tree, source: &str, written: &str, view: MemberView) -> Option<ReceiverType> {
    let model = Model::of(language_id, tree, source)?;
    // Not `receiver` with `view`: a name in full has no constant to look for.
    Some(ReceiverType { view, ..model.receiver(model.type_named("", written), MemberView::Outside) })
}

/// The type of the value at `range`, given to a call, or of what it returns if
/// it is a function.
pub fn argument_type(language_id: &str, tree: &Tree, source: &str, range: Range<usize>) -> Option<ReceiverType> {
    let model = Model::of(language_id, tree, source)?;
    let value = model.value_at(&range)?;
    let found = match is_function(value, source) {
        true => model.returned_by(value, MAX_VALUES),
        false => model.value_type(value, MAX_VALUES),
    };
    found.map(|found| model.by_own_names(found))
}

/// `type_name`'s own members as `view` sees them. A Java array has two.
///
/// Kotlin has no `Overridable` answer: "Override Method" generates Java, so
/// nobody asks.
pub fn type_members(language_id: &str, tree: &Tree, source: &str, type_name: &str, view: MemberView) -> Vec<TypeMember> {
    if language_id == JAVA && view == MemberView::Outside && type_name.starts_with("Array<") {
        return array_members(type_name);
    }
    if view == MemberView::Constructors {
        return constructors(language_id, tree, source, type_name).into_iter().map(method_member).collect();
    }
    if view == MemberView::InheritedStatic && !hands_down_statics(language_id, tree, source, type_name) {
        // Of an interface, its constants alone.
        let own = type_members(language_id, tree, source, type_name, MemberView::Static).into_iter();
        return own.filter(|member| language_id == JAVA && member.kind != MemberKind::Method).collect();
    }
    let is_inside = view == MemberView::StaticInside;
    let view = if is_by_name(view) { MemberView::Static } else { view };
    let with_those_of_data = |functions: Vec<MethodSignature>| [functions, data_class_functions(tree, source, type_name, false)].concat();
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
        (JAVA, MemberView::Static) => static_members(tree, source, type_name, is_inside),
        (KOTLIN, MemberView::Static) => kotlin_static_members(tree, source, type_name, is_inside),
        (JAVA, MemberView::Overridable) => (Vec::new(), methods_in_type(tree, source, type_name)),
        (KOTLIN, MemberView::Inside) => (
            kotlin_properties_in_type(tree, source, type_name, true),
            with_those_of_data(all_kotlin_functions_in_type(tree, source, type_name)),
        ),
        // Kotlin's `private` is all either of them cannot see.
        (KOTLIN, MemberView::Outside | MemberView::Inherited) => (
            kotlin_properties_in_type(tree, source, type_name, false),
            with_those_of_data(kotlin_functions_in_type(tree, source, type_name)),
        ),
        _ => return Vec::new(),
    };
    let types = match (language_id, view) {
        (JAVA, MemberView::Static) => nested_types(tree, source, type_name, is_inside),
        (KOTLIN, MemberView::Static) => kotlin_nested_types(tree, source, type_name, is_inside),
        _ => Vec::new(),
    };
    fields
        .into_iter()
        .map(field_member)
        .chain(methods.into_iter().map(method_member))
        .chain(types.into_iter().map(type_member))
        .collect()
}

/// Whether `view` is of what a type has without a value of it.
pub(crate) fn is_by_name(view: MemberView) -> bool {
    use MemberView::{InheritedStatic, Static, StaticInside, StaticWithInherited};
    matches!(view, InheritedStatic | Static | StaticInside | StaticWithInherited)
}

/// Whether a subtype has the static methods of `type_name`, or Kotlin's of its
/// companion. An interface keeps them to itself.
pub(crate) fn hands_down_statics(language_id: &str, tree: &Tree, source: &str, type_name: &str) -> bool {
    let types = if language_id == JAVA { &JAVA_TYPES } else { &KOTLIN_TYPES };
    let declaration = types.find(tree, source, type_name);
    !declaration.is_some_and(|declaration| declaration.kind() == "interface_declaration" || child_by_kind(declaration, "interface").is_some())
}

/// The members of the array `Model::type_named` names `Array<Order>`.
fn array_members(type_name: &str) -> Vec<TypeMember> {
    let element = name_and_arguments(type_name).map(|(_, arguments)| arguments[0]).unwrap_or_default();
    let length = FieldInfo { name: "length".to_string(), java_type: "int".to_string(), is_final: true };
    let clone = MethodSignature { name: "clone".to_string(), return_type: format!("{element}[]"), params: Vec::new(), lambda: None };
    vec![field_member(length), method_member(clone)]
}

/// What is written before a `.` at `byte`, as a type and the members to follow
/// from it. The type comes from the first word that tells one: `this` is the
/// type the cursor sits in or, in a Kotlin extension, the one it extends, and in
/// `order.apply { }` what `order` is;
/// `super` is the type's supertype; `Outer.this` and Kotlin's `this@Outer` name
/// a type around. Any other word is a variable whose declared type is looked up
/// (parameter, then local, then field), else, with a capital, a type's own
/// name, else a member `this` inherits. A package before a type is skipped.
/// `new Foo()`, Kotlin's `Foo()`, a cast in parentheses and a string tell
/// theirs too.
///
/// A variable declared without a type has its value's.
///
/// `receiver` alone is looked at when it is not what ends at `byte`.
pub fn receiver_type(language_id: &str, tree: &Tree, source: &str, byte: usize, receiver: &str) -> Option<ReceiverType> {
    let model = Model::of(language_id, tree, source)?;
    let links = if source.get(..byte)?.ends_with(receiver) {
        chain_before(tree, source, byte)?
    } else {
        vec![Link { name: receiver, start: byte, arguments: None, given: Vec::new() }]
    };
    model.follow(&links, byte, MAX_VALUES).map(|found| model.by_own_names(found))
}

/// How many variables set to another, and lambdas after another, are followed:
/// `val a = b` and `val b = a` are possible in code still typed.
pub(crate) const MAX_VALUES: usize = 16;

/// How many branches are looked at for the type they have in common.
const MAX_BRANCHES: usize = 16;

/// How long the type arguments of a type may be written.
const MAX_ARGUMENTS: usize = 1000;

/// How many chains are read for one answer. In `a.map { }.map { }.map { }` the
/// last lambda's value is read through the first's twice, and so on.
const MAX_CHAINS: usize = 256;

/// How many lambdas around a place are looked at for what `this` is there.
const MAX_LAMBDAS: usize = 32;

/// `Extension::this_in_function`
pub fn this_in_function(language_id: &str, tree: &Tree, source: &str, at: usize) -> Option<ReceiverType> {
    let model = Model::of(language_id, tree, source)?;
    let mut node = tree.root_node().descendant_for_byte_range(at, at + 1)?;
    while node.kind() != "lambda_literal" {
        node = node.parent().filter(|node| node.start_byte() == at)?;
    }
    match this_of_lambda(node, source)? {
        This::Given(call) => model.this_given_by(&call, MAX_VALUES).map(|this| model.by_own_names(this)),
        _ => None,
    }
}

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
    let (type_name, arguments) = model.with_its_arguments(type_name);
    let arguments = in_words_of(language_id, arguments);
    if name_and_arguments(type_name).is_some() {
        let told = member_of_holder(type_name, step)?;
        // The type a chain goes through is seldom imported.
        let is_holder = holds_others(&told);
        return Some(model.receiver_among(told, MemberView::Outside, is_holder));
    }
    if let StepKind::ValueTaken { index, count } = step.kind {
        return model.value_taken(type_name, &arguments, index, count);
    }
    if let StepKind::LambdaParameter(parameter) = &step.kind {
        // Kotlin's `Rule { }` implements an interface.
        if step.name == CONSTRUCTOR
            && let Some(taken) = model.value_taken(type_name, &arguments, parameter.index, parameter.count)
        {
            return Some(taken);
        }
        let signatures = model.signatures_of(type_name, &arguments, step);
        return model.taken(type_name, &arguments, inferred_arguments::taken(&signatures, step, parameter)?, parameter);
    }
    if let StepKind::LambdaReceiver { function } = step.kind {
        if step.name.is_empty() {
            // Of the function the type itself stands for.
            let function = &source[aliased(model.types.find(tree, source, type_name)?)?.byte_range()];
            return Some(model.seen_in(type_name, &arguments, receiver_of_function(function)?));
        }
        let signatures = model.signatures_of(type_name, &arguments, step);
        return Some(model.receiver_taken(type_name, &arguments, inferred_arguments::receiver(&signatures, step, function)?));
    }
    if step.kind == StepKind::Creation {
        let created = inferred_arguments::returned(&model.constructors(type_name), step)?;
        let (_, inferred) = name_and_arguments(&created)?;
        // Else it is the type itself, without any.
        let is_told = inferred.iter().any(|argument| *argument != UNKNOWN);
        return is_told.then(|| model.receiver(created, MemberView::Outside));
    }
    let kind = if step.arguments.is_some() { MemberKind::Method } else { MemberKind::Field };
    let mut members = members_named(language_id, tree, source, type_name, step);
    let signatures = if kind == MemberKind::Method { model.signatures(type_name, &arguments, &members) } else { Vec::new() };
    if members.iter().any(|member| Some(member.params.len()) == step.arguments) {
        members.retain(|member| Some(member.params.len()) == step.arguments);
    }
    if let Some(member) = members.first() {
        // Listed as the `Box` that `val box = Box(order)` is.
        let value = || kotlin_member_value(tree, source, type_name, step).filter(|_| language_id == KOTLIN);
        if member.type_text.is_empty() || value().is_some_and(|value| is_told_by_creation(value, source, &member.type_text)) {
            let value = model.by_own_names(model.value_type(value()?, MAX_VALUES)?);
            return Some(given(value, type_name, &arguments));
        }
        let is_told = members.iter().all(|other| other.type_text == member.type_text);
        if !is_told || signatures.iter().any(|signature| !signature.parameters.is_empty()) {
            let returned = inferred_arguments::returned(&signatures, step)?;
            return Some(model.receiver(model.type_named(type_name, &returned), MemberView::Outside));
        }
        if is_told && kind == MemberKind::Method && model.returns_its_receiver(type_name, member) {
            let itself = model.receiver(type_name.to_string(), MemberView::Outside);
            return Some(ReceiverType { is_the_receivers: true, ..itself });
        }
        let written = model.standing_for(type_name, &arguments, &member.type_text);
        return Some(model.receiver(model.type_named(type_name, &written), MemberView::Outside));
    }
    let nested = format!("{type_name}.{}", step.name);
    // Kotlin calls a type to create one.
    let view = if step.arguments.is_some() { MemberView::Outside } else { model.by_name() };
    if model.declared(&nested).is_some() {
        return Some(model.receiver(nested, view));
    }
    let component = step.name.strip_prefix("component").and_then(|number| number.parse::<usize>().ok()?.checked_sub(1));
    let inherited = match component.filter(|_| language_id == KOTLIN) {
        Some(index) => {
            let written = kotlin_component_type(tree, source, type_name, index)?;
            model.type_named(type_name, &model.standing_for(type_name, &arguments, &written))
        }
        None => {
            let declaration = model.types.find(tree, source, type_name);
            let supertypes = declaration.map(written_supertypes).unwrap_or_default();
            let delegates = declaration
                .filter(|_| language_id == JAVA && kind == MemberKind::Method)
                .map(|declaration| delegates(tree, source, declaration))
                .unwrap_or_default();
            supertypes
                .into_iter()
                .map(|written| source[written.byte_range()].to_string())
                .chain(delegates.into_iter().map(|delegate| delegate.written))
                .find_map(|written| member_of_holder(&model.type_named(type_name, &with_arguments(&written, &arguments)), step))?
        }
    };
    Some(model.receiver(inherited, MemberView::Outside))
}

/// `Extension::member_depends_on_arguments`
pub fn member_depends_on_arguments(language_id: &str, tree: &Tree, source: &str, type_name: &str, step: &MemberStep) -> bool {
    let Some(model) = Model::of(language_id, tree, source).filter(|_| step.arguments.is_some() && !step.given.is_empty()) else {
        return false;
    };
    let (type_name, arguments) = model.with_its_arguments(type_name);
    let signatures = if step.kind == StepKind::Creation {
        model.constructors(type_name)
    } else {
        model.signatures_of(type_name, &arguments, step)
    };
    match step.kind.is_of_function_given() {
        true => inferred_arguments::taken_depends_on_arguments(&signatures, step),
        false => inferred_arguments::depends_on_arguments(&signatures, step),
    }
}

/// The members of `type_name` that `step` may be, whatever they take.
fn members_named(language_id: &str, tree: &Tree, source: &str, type_name: &str, step: &MemberStep) -> Vec<TypeMember> {
    if let Some(model) = Model::of(language_id, tree, source).filter(|_| step.arguments.is_some()) {
        // Those written with that name are found without reading all the others,
        // and Lombok adds none that takes as many values, or a function.
        let written: Vec<MethodSignature> = model.methods_named(type_name, &step.name).into_iter().map(|(_, method)| method).collect();
        if step.kind.is_of_function_given() || written.iter().any(|method| Some(method.params.len()) == step.arguments) {
            return written.into_iter().map(method_member).collect();
        }
    }
    let kind = if step.arguments.is_some() { MemberKind::Method } else { MemberKind::Field };
    let seen = [MemberView::Static, MemberView::Inside].into_iter();
    let members = seen.flat_map(|view| type_members(language_id, tree, source, type_name, view));
    members.filter(|member| member.kind == kind && member.name == step.name).collect()
}

/// `value`, told inside the type `type_name`, for one that is given
/// `arguments`.
fn given(mut value: ReceiverType, type_name: &str, arguments: &TypeArguments) -> ReceiverType {
    if arguments.is_empty() {
        return value;
    }
    // `this`, in a type named without its own.
    if value.type_name == type_name {
        let written: Vec<&str> = arguments.iter().map(|(_, argument)| argument.as_str()).collect();
        value.type_name = format!("{type_name}<{}>", written.join(", "));
    } else {
        value.type_name = with_arguments(&value.type_name, arguments);
    }
    value.library_names.iter_mut().for_each(|name| *name = with_arguments(name, arguments));
    for step in &mut value.steps {
        if let StepKind::Common { others } = &mut step.kind {
            *others = std::mem::take(others).into_iter().map(|other| given(other, type_name, arguments)).collect();
        }
    }
    value.otherwise = value.otherwise.map(|otherwise| Box::new(given(*otherwise, type_name, arguments)));
    value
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

/// The names and types of the values that a function takes which stands for a
/// value of the type `declaration`: those of the first method it leaves open,
/// or of the function that Kotlin's `typealias` names.
fn values_to_implement(language_id: &str, declaration: Node, source: &str) -> Option<Vec<(String, String)>> {
    if let Some(function) = aliased(declaration) {
        let values = named_values_of_function(&source[function.byte_range()])?;
        return Some(values.into_iter().map(|(name, type_)| (name.to_string(), type_)).collect());
    }
    let methods = open_methods(language_id, declaration, source);
    Some(methods.into_iter().next()?.params.into_iter().map(|(type_, name)| (name, type_)).collect())
}

/// The methods that the interface `declaration` leaves to be implemented, none
/// for another type.
fn open_methods(language_id: &str, declaration: Node, source: &str) -> Vec<MethodSignature> {
    if language_id == JAVA {
        let body = type_body_java(declaration).filter(|_| declaration.kind() == "interface_declaration");
        let is_open = |member: &Node| member.child_by_field_name("body").is_none();
        let members = body.map(body_members).unwrap_or_default().into_iter().filter(is_open);
        return members.filter_map(|member| method_signature(member, source)).collect();
    }
    let Some(body) = child_by_kind(declaration, "interface").and_then(|_| type_body_kotlin(declaration)) else {
        return Vec::new();
    };
    let is_open = |member: &Node| child_by_kind(*member, "function_body").is_none();
    let mut cursor = body.walk();
    body.named_children(&mut cursor).filter(is_open).filter_map(|member| kotlin_function_signature(member, source, true)).collect()
}

/// `Extension::declared_lambda`
pub fn declared_lambda(language_id: &str, tree: &Tree, source: &str, member: &TypeMember) -> Option<TakenLambda> {
    let lambda = member.lambda.as_ref()?;
    let model = Model::of(language_id, tree, source)?;
    let declaration = model.types.find(tree, source, &lambda.told_by)?;
    if aliased(declaration).is_none() && open_methods(language_id, declaration, source).len() != 1 {
        return None;
    }
    let (written, _) = member.params.last()?;
    let given = name_and_arguments(written.trim_end_matches('?')).map(|(_, arguments)| arguments).unwrap_or_default();
    let parameters = type_parameters(declaration, source).into_iter().map(|(name, _)| name);
    let arguments: TypeArguments = parameters.zip(given.into_iter().map(str::to_string)).collect();
    let values = values_to_implement(language_id, declaration, source)?;
    let as_kotlins = |written: &str| if language_id == JAVA { shown(written, true) } else { written.to_string() };
    let types: Vec<String> = values.iter().map(|(_, type_)| with_arguments(&as_kotlins(type_), &arguments)).collect();
    let names: Vec<&str> = values.iter().map(|(name, _)| name.as_str()).collect();
    let types: Vec<&str> = types.iter().map(String::as_str).collect();
    Some(TakenLambda { names: names_of_values(&names, &types), told_by: String::new(), ..*lambda })
}

/// One source and the types its language declares.
pub(crate) struct Model<'a> {
    language_id: &'a str,
    types: &'static TypeKinds,
    tree: &'a Tree,
    source: &'a str,
    chains_left: Cell<usize>,
}

impl<'a> Model<'a> {
    pub fn of(language_id: &'a str, tree: &'a Tree, source: &'a str) -> Option<Self> {
        let types = match language_id {
            JAVA => &JAVA_TYPES,
            KOTLIN => &KOTLIN_TYPES,
            _ => return None,
        };
        Some(Self { language_id, types, tree, source, chains_left: Cell::new(MAX_CHAINS) })
    }

    /// How a type is seen through its own name. Kotlin does not hand down what
    /// a companion has.
    fn by_name(&self) -> MemberView {
        if self.language_id == JAVA { MemberView::StaticWithInherited } else { MemberView::Static }
    }
}

fn rename_steps(found: &mut ReceiverType, aliases: &[(String, String)]) {
    for step in &mut found.steps {
        if let Some((path, _)) = aliases.iter().find(|(_, called)| *called == step.name) {
            step.name = split_name(path).1.to_string();
        }
        if let Some(returns) = &mut step.returns {
            rename_steps(returns, aliases);
        }
        if let StepKind::Common { others } = &mut step.kind {
            others.iter_mut().for_each(|other| rename_steps(other, aliases));
        }
    }
    if let Some(otherwise) = &mut found.otherwise {
        rename_steps(otherwise, aliases);
    }
}

/// What `steps` lead to from `owner`, the first of them written alone. Only
/// the last type `owner` may be is asked for one that is no type's member, or
/// it would hide a member of those after the first.
fn unqualified(owner: ReceiverType, steps: Vec<MemberStep>) -> ReceiverType {
    let mut all = owner.each();
    let last = all.len() - 1;
    for (at, type_) in all.iter_mut().enumerate() {
        let first = type_.steps.len();
        type_.steps.extend_from_slice(&steps);
        if let Some(step) = type_.steps.get_mut(first) {
            step.is_unqualified = at == last;
        }
    }
    ReceiverType::first_of(all).expect("a type is one of those it may be")
}

/// The type that has the functions `functions` stands for, and nothing else
/// (`imported_functions`).
fn only(functions: String) -> ReceiverType {
    ReceiverType {
        type_name: String::new(),
        source_name: String::new(),
        view: MemberView::Inside,
        in_this_file: true,
        library_names: vec![functions],
        steps: Vec::new(),
        is_the_receivers: false,
        otherwise: None,
        excluded: Vec::new(),
    }
}

/// `<Order>` of `ArrayList<Order>(1)`, when that is what comes at `start`. Of
/// Java's `<>` there are none.
fn type_arguments_at(source: &str, start: usize) -> Option<&str> {
    let rest = source[start..].strip_prefix('<')?;
    let mut depth = 1usize;
    let end = rest.find(|c| {
        depth = match c {
            '<' => depth + 1,
            '>' => depth - 1,
            _ => depth,
        };
        depth == 0
    })?;
    (!rest[..end].trim().is_empty()).then(|| &source[start..start + end + 2])
}

/// `type_` without what its type arguments are told by.
fn without_creation(type_: &ReceiverType) -> ReceiverType {
    let mut type_ = type_.clone();
    type_.steps.pop_if(|step| step.kind == StepKind::Creation);
    type_
}

#[cfg(test)]
#[path = "code_model_test.rs"]
mod code_model_test;
