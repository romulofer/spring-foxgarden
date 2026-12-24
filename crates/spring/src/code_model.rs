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

use std::cell::Cell;
use std::ops::Range;

use fg_extension::{split_name, 
    GivenValue, LambdaParameter, MemberKind, MemberStep, MemberView, ReceiverType, StepKind, TakenLambda, TypeDeclaration, TypeFields, TypeMember, Walk, walk_tree,
};
use tree_sitter::{Node, Tree};

use crate::branches::{returned_values, values_of_branches};
use crate::call_types::boxed;
use crate::function_types::{named_values_of_function, receiver_of_function};
use crate::jvm_library::shown;
use crate::lambda_names::names_of_values;
use crate::inferred_arguments::{self, Signature, Taken};
use crate::fields::{FieldInfo, body_members, fields_in_type, java_classes_with_fields, type_body_java};
use crate::identifier_type::{
    Declared, This, child_by_kind, declared_java, declared_kotlin, enclosing_class_kotlin, expression_type_kotlin, is_open_creation, is_told_by_creation, last_child, receiver_type_node,
    LambdaCall, this_kotlin, this_labelled, this_of_lambda, type_body_kotlin,
};
use crate::kotlin_members::{
    all_kotlin_functions_in_type, data_class_functions, kotlin_component_type, kotlin_function_signature, kotlin_enclosing_class, kotlin_functions_in_type, kotlin_member_value, kotlin_nested_types,
    kotlin_properties_in_type, kotlin_static_members, kotlin_superclass_name,
};
use crate::methods::{
    MethodSignature, all_methods_in_type, enclosing_class, inherited_methods, method_signature, methods_in_type, methods_of_a_value,
    superclass_name,
};
use crate::imported_functions::{type_imported_for, type_of_imported_functions};
use crate::imports::{import_aliases, imported_paths, package_of};
use crate::kotlin_names::known_everywhere;
use crate::kotlin_view::with_arguments;
use crate::constructors::constructors;
use crate::library_types::{
    self,
    CONSTRUCTOR,
    UNKNOWN,
    call, holds_others, names_in_library, is_holder, is_its_receiver, is_made_of_what_is_returned, is_what_is_returned, member_of_holder,
    name_and_arguments, steps_to_element, without_wildcard, steps_to_lambda_parameter,
};
use crate::lombok_members::{delegates, extended_builder, field_name_constants, generated_type, returns_its_builder};
use crate::receiver_chain::{Link, before_type_arguments, chain_before, is_after_new};
use crate::static_members::{nested_types, static_members};
use crate::type_names::{JAVA_TYPES, KOTLIN_TYPES, TypeKinds, aliased, declared_name, starts_with_a_capital, type_path};
use crate::types_around::{TypeAround, types_around};
use crate::type_parameters::{bound_around, in_words_of, type_parameters};
use crate::type_signature::TypeArguments;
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

    /// The type and the members to follow that `links`, read at `byte`, stand
    /// for (`receiver_type`).
    pub fn follow(&self, links: &[Link], byte: usize, values_left: usize) -> Option<ReceiverType> {
        self.chains_left.set(self.chains_left.get().checked_sub(1)?);
        let then = |mut found: ReceiverType, links: &[Link]| {
            let steps: Vec<MemberStep> = links.iter().flat_map(|link| self.steps(link, values_left)).collect();
            found.follow_with(&steps);
            Some(found)
        };
        let returning = links.iter().enumerate().rev().find_map(|(at, link)| {
            let is_returned = self.language_id == KOTLIN && is_what_is_returned(link.name, at > 0);
            Some((at, self.function_given(link).filter(|_| is_returned)?))
        });
        if let Some((at, function)) = returning {
            return then(self.returned_by(function, values_left)?, &links[at + 1..]);
        }
        let is_this = |link: &Link| link.arguments.is_none() && matches!(link.name, "this" | "super");
        if let Some(at) = links.iter().rposition(is_this) {
            let outer: Vec<&str> = links[..at].iter().map(|link| link.name).filter(|name| starts_with_a_capital(name)).collect();
            let (type_name, view) = match links[at].name {
                "this" if !outer.is_empty() => (outer.join("."), MemberView::Inside),
                "this" => return then(self.this(byte, values_left)?, &links[at + 1..]),
                _ => {
                    let supertypes = supertypes(self.language_id, self.tree, self.source, &self.type_around(byte)?);
                    return then(supertypes.into_iter().next()?, &links[at + 1..]);
                }
            };
            return then(self.receiver(type_name, view), &links[at + 1..]);
        }
        let first = &links[0];
        if let Some(built) = self.function_given(first).filter(|_| self.type_arguments_after(first).is_empty())
            && self.language_id == KOTLIN
            && let Some(built) = self.built(first.name, built, false, values_left)
        {
            return then(built, &links[1..]);
        }
        if self.language_id == KOTLIN && self.source[..first.start].ends_with("this@") {
            return then(self.this_named(first.name, byte, values_left), &links[1..]);
        }
        if first.name.is_empty() {
            return then(self.group_type(first.start, values_left)?, &links[1..]);
        }

        if first.arguments.is_none() {
            let (declared, of_type) = match self.language_id {
                JAVA => (declared_java(self.tree, self.source, byte, first.name), None),
                _ => declared_kotlin(self.tree, self.source, byte, first.name).unzip(),
            };
            // What `this` is in a lambda comes before a type's own property.
            let mut nearer = of_type.flatten().map(|type_node| self.nearer_than(type_node, byte, values_left)).unwrap_or_default();
            if !nearer.is_empty() {
                let own: Vec<MemberStep> = links.iter().flat_map(|link| self.steps(link, values_left)).collect();
                nearer.iter_mut().for_each(|nearer| nearer.follow_with(&own));
            }
            let then = |found: ReceiverType, links: &[Link]| ReceiverType::first_of(nearer.into_iter().chain(then(found, links)).collect());
            match declared {
                Some(Declared::Type(written)) => {
                    let around = self.type_around(byte).unwrap_or_default();
                    let place = self.tree.root_node().descendant_for_byte_range(byte, byte);
                    let written = place.and_then(|place| bound_around(place, self.source, &written)).unwrap_or(written);
                    let declared = self.type_named(&around, &written);
                    return then(self.receiver(declared, MemberView::Outside), &links[1..]);
                }
                Some(Declared::Value(value, steps)) => {
                    let mut found = self.value_type(value, values_left)?;
                    let steps: Vec<MemberStep> = steps.into_iter().map(|step| self.with_given(step)).collect();
                    found.follow_with(&steps);
                    return then(found, &links[1..]);
                }
                Some(Declared::OfFunction(name, steps)) => {
                    let mut steps: Vec<MemberStep> = steps.into_iter().map(|step| self.with_given(step)).collect();
                    if let Some(first) = steps.first_mut().filter(|first| first.kind.is_of_function_given()) {
                        let called = Link { name: &self.source[name.byte_range()], start: name.start_byte(), arguments: Some(0), given: Vec::new() };
                        first.type_arguments = self.written_type_arguments(&called);
                    }
                    let created = self.of_creation(name, &steps);
                    let of_function = self.of_function(name, steps, values_left);
                    return then(ReceiverType::first_of(created.into_iter().chain(of_function).collect())?, &links[1..]);
                }
                Some(Declared::Collected(collector, taken)) => {
                    return then(self.taken_by_collector(collector, taken, values_left)?, &links[1..]);
                }
                Some(Declared::Unknown) => return None,
                None => {}
            }
        }
        let is_type = |link: &Link| starts_with_a_capital(link.name);
        // `com.example.` before a type.
        let package = links.iter().position(is_type).filter(|types| links[..*types].iter().all(|link| link.arguments.is_none()));
        let (package, links) = links.split_at(package.unwrap_or(0));
        let in_package = |name: &str| package.iter().map(|link| link.name).chain([name]).collect::<Vec<_>>().join(".");
        // What is created: `Foo()` of `new Outer.Foo().bar()`.
        let created = match self.language_id {
            JAVA => links.iter().position(|link| link.arguments.is_some()).filter(|_| is_after_new(self.source, first.start)),
            _ => links.iter().position(|link| !is_type(link) || link.arguments.is_some()).filter(|at| is_type(&links[*at])),
        };
        if let Some(at) = created {
            let path: Vec<&str> = links[..=at].iter().map(|link| link.name).collect();
            let mut created = in_package(&path.join("."));
            if let Some(arguments) = type_arguments_at(self.source, links[at].start + links[at].name.len()) {
                created = self.type_named(&self.type_around(byte).unwrap_or_default(), &(created + arguments));
            }
            let mut created = self.receiver(created, MemberView::Outside);
            created.steps.extend(self.creation(&links[at], &created));
            return then(created, &links[at + 1..]);
        }
        if is_type(&links[0]) && links[0].arguments.is_none() {
            return then(self.receiver(in_package(links[0].name), self.by_name()), &links[1..]);
        }
        let steps = links.iter().flat_map(|link| self.steps(link, values_left)).collect();
        Some(unqualified(self.owner_of(&links[0], byte, values_left)?, steps))
    }

    /// What `steps` lead to from what the function named `name`, called on
    /// nothing, is a member of. `None` when `name` is no function's: a type as
    /// written, `Reply<Line>`. One with what it is called on, `Dialog.Button`,
    /// is a member of that.
    fn of_function(&self, name: Node<'a>, steps: Vec<MemberStep>, values_left: usize) -> Option<ReceiverType> {
        if name.kind() == "navigation_expression" {
            let mut found = self.value_type(name.named_child(0)?, values_left)?;
            found.follow_with(&steps);
            return Some(found);
        }
        if name.kind() != "identifier" {
            return None;
        }
        let called = Link { name: &self.source[name.byte_range()], start: name.start_byte(), arguments: Some(0), given: Vec::new() };
        Some(unqualified(self.owner_of(&called, name.start_byte(), values_left.checked_sub(1)?)?, steps))
    }

    /// What `steps`, the first to what a function is given, lead to from the
    /// constructor of the type `name`. `None` for the name of no type.
    fn of_creation(&self, name: Node, steps: &[MemberStep]) -> Option<ReceiverType> {
        // `super(..)` calls the one that is a class of those in the header.
        let is_in_header = name.parent().filter(|parent| parent.kind() == "delegation_specifier");
        if let Some(header) = is_in_header.and_then(|specifier| specifier.parent()) {
            let mut cursor = header.walk();
            let all = header.named_children(&mut cursor).filter_map(|specifier| child_by_kind(specifier, "user_type"));
            let is_interface = |name: &Node| {
                let declaration = self.types.find(self.tree, self.source, &type_path(&self.source[name.byte_range()]));
                declaration.is_some_and(|declaration| child_by_kind(declaration, "interface").is_some())
            };
            let all = all.filter(|name| !is_interface(name));
            return ReceiverType::first_of(all.filter_map(|name| self.of_creation_of(name, steps)).collect());
        }
        self.of_creation_of(name, steps)
    }

    fn of_creation_of(&self, name: Node, steps: &[MemberStep]) -> Option<ReceiverType> {
        let written = &self.source[name.byte_range()];
        let (first, others) = steps.split_first().filter(|(first, _)| first.kind.is_of_function_given())?;
        if !type_path(written).starts_with(char::is_uppercase) {
            return None;
        }
        let written = match self.language_id {
            // `new Box<>(..)` leaves them to the values it is given.
            JAVA => written.strip_suffix('>').and_then(|open| open.trim_end().strip_suffix('<')).unwrap_or(written).to_string(),
            _ => written.to_string() + type_arguments_at(self.source, name.end_byte()).unwrap_or_default(),
        };
        let around = self.type_around(name.start_byte()).unwrap_or_default();
        let mut created = self.receiver(self.type_named(&around, &written), MemberView::Outside);
        let arguments = name_and_arguments(&created.type_name).map(|(_, arguments)| arguments).unwrap_or_default();
        let type_arguments = arguments.into_iter().map(str::to_string).collect();
        created.follow_with(&[MemberStep { name: CONSTRUCTOR.to_string(), type_arguments, ..first.clone() }]);
        created.follow_with(others);
        Some(created)
    }

    /// What the member `link`, written alone at `byte`, is a member of: what
    /// `this` is there, `order` in `order.apply { }`, else what it is around
    /// that, and last the type around. A function that nothing here declares is
    /// one the file imports, by its own name or with others.
    pub fn owner_of(&self, link: &Link, byte: usize, values_left: usize) -> Option<ReceiverType> {
        let is_declared_around = || self.types_around(byte).iter().any(|type_name| {
            let members = type_members(self.language_id, self.tree, self.source, type_name, MemberView::Inside);
            members.iter().any(|member| member.name == link.name)
        });
        let imports = imported_paths(self.tree.root_node(), self.source, self.language_id);
        if let Some(type_name) = type_imported_for(link.name, &imports)
            && !is_declared_around()
        {
            return Some(self.receiver(type_name.to_string(), MemberView::Static));
        }
        let named = |around: &TypeAround| self.types.name_of(around.type_node, self.source);
        let mut owners = self.around(byte, values_left, |around| {
            named(around).map(|name| self.receiver(name, MemberView::Inside)).into_iter().collect()
        });
        let is_in_a_type = self.type_around(byte).is_some();
        let functions = type_of_imported_functions(&imports, self.language_id);
        if let Some(functions) = functions.filter(|_| link.arguments.is_some() || (!is_in_a_type && self.language_id == KOTLIN)) {
            // With the last of the types, whose members come first.
            match owners.last_mut().filter(|last| is_in_a_type && last.in_this_file && last.library_names.is_empty()) {
                Some(last) => last.library_names.push(functions),
                None => owners.push(only(functions)),
            }
        }
        ReceiverType::first_of(owners)
    }

    /// What a name written alone at `byte` may be a member of, the nearest
    /// first: what `this` is there, then the type around, then the same around
    /// that type. Of a type that no value is there of, what it has without one.
    pub fn implicit_receivers(&self, byte: usize) -> Vec<ReceiverType> {
        let named = |around: &TypeAround, view| Some(self.receiver(self.types.name_of(around.type_node, self.source)?, view));
        self.around(byte, MAX_VALUES, |around| {
            let of_value = around.has_value.then(|| named(around, MemberView::Inside)).flatten();
            of_value.into_iter().chain(named(around, MemberView::StaticInside)).collect()
        })
    }

    /// What `this` is at `byte` and around it, the nearest first, with what
    /// `of_type` gives for each type around in its place.
    fn around(&self, byte: usize, values_left: usize, of_type: impl Fn(&TypeAround) -> Vec<ReceiverType>) -> Vec<ReceiverType> {
        let Some(node) = self.tree.root_node().named_descendant_for_byte_range(byte, byte) else { return Vec::new() };
        let types = types_around(self.language_id, self.types, node, self.source);
        let mut all = Vec::new();
        for around in &types {
            all.extend(self.receivers(around.seen_from, values_left).into_iter().map(|(this, _)| this));
            all.extend(of_type(around));
        }
        // An extension's or a lambda's outside of any type.
        let outermost = types.last().map_or(Some(node), |around| around.type_node.parent());
        let outermost = outermost.map(|node| self.receivers(node, values_left)).unwrap_or_default();
        all.extend(outermost.into_iter().map(|(this, _)| this));
        all
    }

    /// What `this` may be at `node` before it is the type around, the nearest
    /// first, and whether each is one for certain.
    fn receivers(&self, node: Node<'a>, values_left: usize) -> Vec<(ReceiverType, bool)> {
        let mut receivers = Vec::new();
        let all = if self.language_id == KOTLIN { this_kotlin(node, self.source) } else { Vec::new() };
        for this in all.into_iter().take(MAX_LAMBDAS) {
            let is_certain = !matches!(this, This::Given(_));
            receivers.extend(self.type_of_this(this, values_left).map(|found| (found, is_certain)));
        }
        receivers
    }

    fn type_of_this(&self, this: This<'a>, values_left: usize) -> Option<ReceiverType> {
        match this {
            This::Extended(extended) => {
                let extended = self.type_named("", &self.source[extended.byte_range()]);
                Some(self.receiver(extended, MemberView::Outside))
            }
            This::Value(value) => self.value_type(value, values_left),
            // Found when it is asked for: `this_in_function`.
            This::Given(call) => {
                let step = MemberStep { arguments: None, kind: StepKind::This { at: call.lambda }, ..library_types::call("") };
                Some(ReceiverType { library_names: Vec::new(), steps: vec![step], ..only(String::new()) })
            }
        }
    }

    /// What `this@label` is at `byte`: what it is in the lambda given to a
    /// function of that name, or labelled so, and in an extension of that name,
    /// else the type.
    fn this_named(&self, label: &str, byte: usize, values_left: usize) -> ReceiverType {
        let node = self.tree.root_node().named_descendant_for_byte_range(byte, byte);
        let around = std::iter::successors(node, |node| node.parent());
        // A type of that name may be nearer.
        let is_it = |node: &Node| declared_name(*node, self.source).as_deref() == Some(label);
        let mut around = around.take_while(|node| !(matches!(node.kind(), "class_declaration" | "object_declaration") && is_it(node)));
        let this = around.find_map(|node| this_labelled(node, self.source, label));
        let found = this.and_then(|this| self.type_of_this(this, values_left));
        found.unwrap_or_else(|| self.receiver(label.to_string(), MemberView::Inside))
    }

    /// What a name may be a member of at `byte` before it is one of the type
    /// `type_node` around it.
    fn nearer_than(&self, type_node: Node<'a>, byte: usize, values_left: usize) -> Vec<ReceiverType> {
        let Some(node) = self.tree.root_node().named_descendant_for_byte_range(byte, byte) else { return Vec::new() };
        let mut nearer = Vec::new();
        for around in types_around(self.language_id, self.types, node, self.source) {
            nearer.extend(self.receivers(around.seen_from, values_left).into_iter().map(|(this, _)| this));
            if around.type_node == type_node {
                break;
            }
            nearer.extend(self.types.name_of(around.type_node, self.source).map(|name| self.receiver(name, MemberView::Inside)));
        }
        nearer
    }

    /// What `buildList`, `buildSet` or `buildMap`, called without type
    /// arguments, gives, told by what `lambda` puts in: what `listOf` gives for
    /// the same values. With `is_open`, what `this` is in the lambda.
    fn built(&self, function: &str, lambda: Node<'a>, is_open: bool, values_left: usize) -> Option<ReceiverType> {
        let values_left = values_left.checked_sub(1)?;
        let (made, copied) = match (function, is_open) {
            ("buildList", false) => ("listOf", "toList"),
            ("buildList", true) => ("mutableListOf", "toMutableList"),
            ("buildSet", false) => ("setOf", "toSet"),
            ("buildSet", true) => ("mutableSetOf", "toMutableSet"),
            ("buildMap", false) => ("", "toMap"),
            ("buildMap", true) => ("", "toMutableMap"),
            _ => return None,
        };
        let (added, copies) = self.put_in(lambda);
        // One is enough for a map, whose keys are of one type as a rule.
        let (owner, name, added) = match added.first() {
            Some(first) if first.len() == 1 && !made.is_empty() => {
                let link = Link { name: made, start: lambda.start_byte(), arguments: Some(1), given: Vec::new() };
                (self.owner_of(&link, lambda.start_byte(), values_left)?, made, added.concat())
            }
            Some(entry) if made.is_empty() && entry.len() == 2 => {
                (self.receiver("java.util.Collections".to_string(), MemberView::Static), "singletonMap", entry.clone())
            }
            _ => {
                let mut copied_from = self.value_type(*copies.first()?, values_left)?;
                copied_from.follow_with(&[call(copied)]);
                return Some(copied_from);
            }
        };
        let step = MemberStep {
            arguments: Some(added.len()),
            given: added.iter().map(|value| self.given(value.byte_range())).collect(),
            ..call(name)
        };
        if made.is_empty() {
            let mut map = owner;
            map.follow_with(&[step, call(copied)]);
            return Some(map);
        }
        Some(unqualified(owner, vec![step]))
    }

    /// What the function `lambda`, whose `this` is a collection, adds to that:
    /// the values of each call for one or, of a map, an entry, and those that
    /// all of another collection's are taken from.
    fn put_in(&self, lambda: Node<'a>) -> (Vec<Vec<Node<'a>>>, Vec<Node<'a>>) {
        let (mut added, mut copied) = (Vec::new(), Vec::new());
        walk_tree(lambda, |node, _| {
            if node.kind() == "lambda_literal" && node != lambda && this_of_lambda(node, self.source).is_some_and(|this| self.changes_this(&this)) {
                return Walk::Skip;
            }
            if matches!(node.kind(), "class_body" | "function_declaration") {
                return Walk::Skip;
            }
            if node.kind() == "assignment"
                && let Some(entry) = node.named_child(0).filter(|entry| entry.kind() == "index_expression")
                && let (Some(collection), Some(key), Some(value)) = (entry.named_child(0), entry.named_child(1), last_child(node))
                && &self.source[collection.byte_range()] == "this"
            {
                added.push(vec![key, value]);
            }
            if node.kind() != "call_expression" {
                return Walk::Descend;
            }
            let (Some(callee), Some(list)) = (node.named_child(0), child_by_kind(node, "value_arguments")) else { return Walk::Descend };
            let callee = &self.source[callee.byte_range()];
            let mut cursor = list.walk();
            let values: Vec<Node> = list.named_children(&mut cursor).filter(|value| value.kind() == "value_argument").filter_map(last_child).collect();
            match (callee.strip_prefix("this.").unwrap_or(callee), &values[..]) {
                // At a place, or last.
                ("add" | "addFirst" | "addLast", [.., value]) => added.push(vec![*value]),
                ("put" | "set", [key, value]) => added.push(vec![*key, *value]),
                ("addAll" | "putAll", [.., value]) => copied.push(*value),
                _ => {}
            }
            Walk::Descend
        });
        (added, copied)
    }

    /// Whether `this` is not what it is around the lambda, as far as the name
    /// of the function tells that is given it.
    fn changes_this(&self, this: &This) -> bool {
        match this {
            This::Given(call) => call.function.starts_with("build") || call.function == "run",
            _ => true,
        }
    }

    /// What `call` makes `this` in the lambda it is given.
    fn this_given_by(&self, call: &LambdaCall<'a, 'a>, values_left: usize) -> Option<ReceiverType> {
        let link = Link { name: call.function, start: call.name.start_byte(), arguments: Some(call.given.len()), given: Vec::new() };
        if call.value.is_none()
            && self.type_arguments_after(&link).is_empty()
            && let Some(lambda) = self.value_at(&call.given[call.at])
            && let Some(built) = self.built(call.function, lambda, true, values_left)
        {
            return Some(built);
        }
        let step = MemberStep {
            arguments: link.arguments,
            given: call.given.iter().map(|range| self.given(range.clone())).collect(),
            type_arguments: self.written_type_arguments(&link),
            kind: StepKind::LambdaReceiver { function: call.at },
            ..library_types::call(call.function)
        };
        let created = call.created(self.source).and_then(|name| self.of_creation(name, std::slice::from_ref(&step)));
        match call.value {
            Some(value) => {
                let found = self.value_type(value, values_left).map(|mut found| {
                    found.follow_with(&[step]);
                    found
                });
                ReceiverType::first_of(created.into_iter().chain(found).collect())
            }
            None if call.name.kind() == "identifier" => {
                // `http { }` calls the `invoke` of a value of that name.
                let is_value = declared_kotlin(self.tree, self.source, call.name.start_byte(), call.function).is_some();
                let value = if is_value { self.value_type(call.name, values_left) } else { None };
                let invoked = value.map(|mut value| {
                    value.follow_with(&[MemberStep { name: "invoke".to_string(), ..step.clone() }]);
                    value
                });
                let of_function = self.of_function(call.name, vec![step], values_left);
                ReceiverType::first_of(created.into_iter().chain(of_function).chain(invoked).collect())
            }
            None => created,
        }
    }

    /// The members `link` stands for: more than one for some collectors, none
    /// for a call that gives what it is called on.
    fn steps(&self, link: &Link, values_left: usize) -> Vec<MemberStep> {
        let function = self.function_given(link);
        if self.language_id == KOTLIN && function.is_some() && is_its_receiver(link.name) {
            return Vec::new();
        }
        if link.name == "collect"
            && let Some(steps) = self.collected(link, values_left)
        {
            return steps;
        }
        let returns = function
            .filter(|_| is_made_of_what_is_returned(link.name))
            .and_then(|function| self.returned_by(function, values_left));
        vec![MemberStep {
            name: link.name.to_string(),
            arguments: link.arguments,
            returns: returns.map(Box::new),
            given: link.given.iter().map(|range| self.given(range.clone())).collect(),
            type_arguments: self.written_type_arguments(link),
            ..call(link.name)
        }]
    }

    /// `step`, which may only tell where the values are that it is given.
    fn with_given(&self, mut step: MemberStep) -> MemberStep {
        step.given = step.given.into_iter().map(|given| self.given(given.range)).collect();
        step
    }

    fn given(&self, range: Range<usize>) -> GivenValue {
        let value = self.value_at(&range);
        let is_function = value.is_some_and(|value| is_function(value, self.source));
        let before = value.and_then(|value| self.source.get(range.start..value.start_byte())).unwrap_or_default();
        let name = before.trim_end().strip_suffix('=').map(|name| name.trim_end().to_string());
        GivenValue { supertypes: Vec::new(), range, is_function, name, type_: None }
    }

    /// The step that tells the type arguments of `created`, which `link`
    /// creates, by the values it is given. `None` where they are written, or the
    /// type has none; Java's `new Foo(1)` without `<>` does without them.
    fn creation(&self, link: &Link, created: &ReceiverType) -> Option<MemberStep> {
        let after = &self.source[link.start + link.name.len()..];
        let is_open = match self.language_id {
            JAVA => after.trim_start().strip_prefix('<').is_some_and(|after| after.trim_start().starts_with('>')),
            _ => !after.trim_start().starts_with('<'),
        };
        let is_generic = || !created.in_this_file || !self.constructors(&created.type_name).is_empty();
        (is_open && !link.given.is_empty() && is_generic()).then(|| MemberStep {
            arguments: link.arguments,
            given: link.given.iter().map(|range| self.given(range.clone())).collect(),
            kind: StepKind::Creation,
            ..call(link.name)
        })
    }

    /// The type arguments that the call `link` is written with, by their names
    /// in full: after its name in Kotlin, before it in Java.
    fn written_type_arguments(&self, link: &Link) -> Vec<String> {
        let is_name = self.source.get(link.start..).is_some_and(|rest| !link.name.is_empty() && rest.starts_with(link.name));
        if link.arguments.is_none() || !is_name {
            return Vec::new();
        }
        let written = match self.language_id {
            JAVA => {
                let before = self.source[..link.start].trim_end();
                &before[before_type_arguments(before)..]
            }
            _ => self.type_arguments_after(link),
        };
        let around = self.type_around(link.start).unwrap_or_default();
        let imports = imported_paths(self.tree.root_node(), self.source, self.language_id);
        let arguments = name_and_arguments(written).map(|(_, arguments)| arguments).unwrap_or_default();
        arguments.into_iter().map(|argument| self.in_full(&self.type_named(&around, argument), &imports)).collect()
    }

    /// What `step`, a call of a member of `type_name` or of its constructor, may
    /// be of, the type being given `arguments`.
    fn signatures_of(&self, type_name: &str, arguments: &TypeArguments, step: &MemberStep) -> Vec<Signature> {
        if step.name != CONSTRUCTOR {
            let methods = members_named(self.language_id, self.tree, self.source, type_name, step);
            return self.signatures(type_name, arguments, &methods);
        }
        // Those that are not written are told by the other values.
        let declaration = self.types.find(self.tree, self.source, type_name).filter(|_| arguments.is_empty());
        let parameters = declaration.map(|declaration| type_parameters(declaration, self.source)).unwrap_or_default();
        let all = constructors(self.language_id, self.tree, self.source, type_name).into_iter();
        all.map(|created| Signature { parameters: parameters.clone(), takes: created.params, returns: String::new() }).collect()
    }

    /// What creates a value of the type `type_name` of this source, none when
    /// it takes no type arguments.
    fn constructors(&self, type_name: &str) -> Vec<Signature> {
        let declaration = self.types.find(self.tree, self.source, type_name);
        let parameters = declaration.map(|declaration| type_parameters(declaration, self.source)).unwrap_or_default();
        if parameters.is_empty() {
            return Vec::new();
        }
        let names: Vec<&str> = parameters.iter().map(|(name, _)| name.as_str()).collect();
        let returns = format!("{type_name}<{}>", names.join(", "));
        let all = constructors(self.language_id, self.tree, self.source, type_name).into_iter();
        all.map(|created| Signature { parameters: parameters.clone(), takes: created.params, returns: returns.clone() }).collect()
    }

    /// The type of `parameter`, of a function given to a member of `type_name`,
    /// from what the member's declaration tells of it.
    pub fn taken(&self, type_name: &str, arguments: &TypeArguments, taken: Taken, parameter: &LambdaParameter) -> Option<ReceiverType> {
        let of = |written: &str| self.seen_in(type_name, arguments, written);
        Some(match taken {
            Taken::Value(written) => of(&written),
            Taken::By(function) => {
                let kind = StepKind::ValueTaken { index: parameter.index, count: parameter.count };
                let mut function = of(&function);
                function.steps.push(MemberStep { arguments: None, kind, ..call("") });
                function
            }
        })
    }

    /// What `this` is in a function given to a member of `type_name`, from what
    /// the member's declaration tells of it.
    pub fn receiver_taken(&self, type_name: &str, arguments: &TypeArguments, taken: Taken) -> ReceiverType {
        match taken {
            Taken::Value(written) => self.seen_in(type_name, arguments, &written),
            Taken::By(function) => {
                let mut function = self.seen_in(type_name, arguments, &function);
                function.steps.push(MemberStep { arguments: None, kind: StepKind::LambdaReceiver { function: 0 }, ..call("") });
                function
            }
        }
    }

    /// The type `written` in the body of `type_name`, given `arguments`.
    fn seen_in(&self, type_name: &str, arguments: &TypeArguments, written: &str) -> ReceiverType {
        let written = self.standing_for(type_name, arguments, written);
        self.receiver(self.type_named(type_name, &written), MemberView::Outside)
    }

    /// The `index`th of the `count` values that a function takes which stands
    /// for a value of `type_name`: those of the one method it has to implement.
    fn value_taken(&self, type_name: &str, arguments: &TypeArguments, index: usize, count: usize) -> Option<ReceiverType> {
        let values = values_to_implement(self.language_id, self.types.find(self.tree, self.source, type_name)?, self.source)?;
        let (_, written) = values.get(index).filter(|_| values.len() == count)?;
        let written = self.standing_for(type_name, arguments, written);
        Some(self.receiver(self.type_named(type_name, &written), MemberView::Outside))
    }

    /// `methods`, which `type_name` declares, for one that is given `arguments`.
    fn signatures(&self, type_name: &str, arguments: &TypeArguments, methods: &[TypeMember]) -> Vec<Signature> {
        let signature = |method: &TypeMember| {
            let parameters = self.parameters_of(type_name, method);
            let is_own = |name: &str| parameters.iter().any(|(own, _)| own == name);
            // Its own hide the type's of the same name.
            let arguments: TypeArguments = arguments.iter().filter(|(name, _)| !is_own(name)).cloned().collect();
            let returns = if is_own(method.type_text.trim_end_matches('?')) {
                method.type_text.clone()
            } else {
                self.standing_for(type_name, &arguments, &method.type_text)
            };
            let given = |type_: &String| match type_.strip_suffix("...") {
                Some(repeated) => with_arguments(repeated, &arguments) + "...",
                None => with_arguments(type_, &arguments),
            };
            let takes = method.params.iter().map(|(type_, name)| (given(type_), name.clone())).collect();
            Signature { parameters, takes, returns }
        };
        methods.iter().map(signature).collect()
    }

    /// The type parameters that `method` of `type_name` has of its own.
    fn parameters_of(&self, type_name: &str, method: &TypeMember) -> Vec<(String, Option<String>)> {
        let is_it = |found: &MethodSignature| found.name == method.name && found.params == method.params;
        if let Some((written, _)) = self.methods_named(type_name, &method.name).into_iter().find(|(_, found)| is_it(found)) {
            return type_parameters(written, self.source);
        }
        // A static one that Lombok adds has the type's: `<T> Reply<T> of(T data)`.
        let is_static = || self.language_id == JAVA && static_members(self.tree, self.source, type_name, false).1.iter().any(is_it);
        let declaration = self.types.find(self.tree, self.source, type_name).filter(|_| is_static());
        declaration.map(|declaration| type_parameters(declaration, self.source)).unwrap_or_default()
    }

    /// The methods `name` written in the body of `type_name`, or in that of its
    /// companion.
    fn methods_named(&self, type_name: &str, name: &str) -> Vec<(Node<'a>, MethodSignature)> {
        let Some(declaration) = self.types.find(self.tree, self.source, type_name) else {
            return Vec::new();
        };
        let is_named = |member: &Node| member.child_by_field_name("name").is_some_and(|found| &self.source[found.byte_range()] == name);
        if self.language_id == JAVA {
            let members = type_body_java(declaration).map(body_members).unwrap_or_default().into_iter().filter(is_named);
            return members.filter_map(|member| Some((member, method_signature(member, self.source)?))).collect();
        }
        let children = |body: Node<'a>| body.named_children(&mut body.walk()).collect::<Vec<_>>();
        let own = type_body_kotlin(declaration).map(children).unwrap_or_default();
        let companions = own.iter().filter(|member| member.kind() == "companion_object").filter_map(|companion| type_body_kotlin(*companion));
        let of_companions: Vec<Node> = companions.flat_map(children).collect();
        let functions = own.into_iter().chain(of_companions).filter(|member| is_named(member) && receiver_type_node(*member).is_none());
        functions.filter_map(|member| Some((member, kotlin_function_signature(member, self.source, true)?))).collect()
    }

    /// The members that give what `collect(Collectors.toList())` and its like
    /// do, by their Kotlin names. `None` for a collector that is not known.
    fn collected(&self, link: &Link, values_left: usize) -> Option<Vec<MemberStep>> {
        let collector = self.last_argument(link)?;
        let name = self.tree.root_node().descendant_for_byte_range(link.start, link.start + link.name.len())?;
        let stream = name.parent().and_then(|call| self.value_type(call.child_by_field_name("object")?, values_left));
        self.collected_by(collector, stream, values_left)
    }

    /// What the function given to `collector` takes as the `index`th of `count`
    /// values.
    fn taken_by_collector(&self, collector: Node<'a>, (index, count): (usize, usize), values_left: usize) -> Option<ReceiverType> {
        let mut stream = self.stream_collected_by(collector, values_left)?;
        let name = &self.source[collector.child_by_field_name("name")?.byte_range()];
        let steps = match name {
            // What the others made of it.
            "collectingAndThen" | "teeing" => {
                let made = collector.child_by_field_name("arguments")?.named_children(&mut collector.walk()).filter(|made| !made.is_extra()).nth(index)?;
                self.collected_by(made, Some(stream.clone()), values_left)?
            }
            _ => steps_to_lambda_parameter(name, index, count)?,
        };
        stream.follow_with(&steps);
        Some(stream)
    }

    /// The values that `collector` is given, as a stream of them.
    fn stream_collected_by(&self, collector: Node<'a>, values_left: usize) -> Option<ReceiverType> {
        let values_left = values_left.checked_sub(1)?;
        let list = collector.parent()?;
        let call = list.parent().filter(|call| call.kind() == "method_invocation")?;
        let name = &self.source[call.child_by_field_name("name")?.byte_range()];
        let first = list.named_children(&mut list.walk()).find(|value| !value.is_extra())?;
        let changed = match name {
            "collect" => return self.value_type(call.child_by_field_name("object")?, values_left),
            "mapping" => Some("map"),
            "flatMapping" => Some("flatMap"),
            _ => None,
        };
        let mut stream = self.stream_collected_by(call, values_left)?;
        if let Some(changed) = changed {
            let returns = self.returned_by(first, values_left).map(Box::new);
            stream.follow_with(&[MemberStep { arguments: Some(1), returns, ..library_types::call(changed) }]);
        }
        Some(stream)
    }

    /// `collected`, for what `collector` makes of the values of `stream`.
    fn collected_by(&self, collector: Node<'a>, stream: Option<ReceiverType>, values_left: usize) -> Option<Vec<MemberStep>> {
        let values_left = values_left.checked_sub(1)?;
        let list = Some(collector).filter(|collector| collector.kind() == "method_invocation")?.child_by_field_name("arguments")?;
        let mut cursor = list.walk();
        let arguments: Vec<Node> = list.named_children(&mut cursor).filter(|argument| !argument.is_extra()).collect();
        let giving = |name: &str, returns: Option<ReceiverType>| MemberStep { arguments: Some(1), returns: returns.map(Box::new), ..call(name) };
        let made = |name: &str, function: Node| giving(name, self.returned_by(function, values_left));
        // `fold` gives what its function returns, whatever it is called on.
        let a = |type_name: &str| Some(vec![giving("fold", Some(self.receiver(type_name.to_string(), MemberView::Outside)))]);
        // What `collector` makes of the values once `first` has changed them.
        let after = |first: Vec<MemberStep>, collector: Node<'a>| {
            let mut stream = stream.clone();
            stream.iter_mut().for_each(|stream| stream.follow_with(&first));
            let then = self.collected_by(collector, stream, values_left)?;
            Some([first, then].concat())
        };
        Some(match (&self.source[collector.child_by_field_name("name")?.byte_range()], &arguments[..]) {
            ("toList" | "toUnmodifiableList" | "toCollection", _) => vec![call("toList")],
            ("toSet" | "toUnmodifiableSet", _) => vec![call("toSet")],
            ("groupingBy" | "groupingByConcurrent" | "partitioningBy", [key]) => vec![made("groupBy", *key)],
            ("groupingBy" | "groupingByConcurrent" | "partitioningBy", [key, .., each]) => {
                let mut value = stream.clone()?;
                value.follow_with(&self.collected_by(*each, stream, values_left)?);
                vec![made("groupBy", *key), giving("mapValues", Some(value))]
            }
            ("mapping", [function, each]) => return after(vec![made("map", *function)], *each),
            ("flatMapping", [function, each]) => return after(vec![made("flatMap", *function)], *each),
            ("filtering", [_, each]) => return after(Vec::new(), *each),
            ("collectingAndThen", [each, function]) => {
                let written = &self.source[function.byte_range()];
                let (owner, name) = written.split_once("::").unwrap_or_default();
                // `Collections::unmodifiableList` and `List::copyOf`.
                if ["unmodifiable", "synchronized", "copyOf"].iter().any(|copies| name.trim_start().starts_with(copies)) {
                    return after(Vec::new(), *each);
                }
                // `Optional::get`, of what the other made.
                let is_of_library = starts_with_a_capital(owner) && name.trim() != "new" && self.types.find(self.tree, self.source, owner.trim()).is_none();
                if is_of_library {
                    return Some([after(Vec::new(), *each)?, vec![call(name.trim())]].concat());
                }
                vec![giving("fold", Some(self.returned_by(*function, values_left)?))]
            }
            ("teeing", [_, _, function]) => vec![giving("fold", Some(self.returned_by(*function, values_left)?))],
            ("counting" | "summingLong", _) => return a("Long"),
            ("summingInt", _) => return a("Integer"),
            ("summingDouble" | "averagingInt" | "averagingLong" | "averagingDouble", _) => return a("Double"),
            ("joining", _) => return a("String"),
            ("minBy" | "maxBy", _) | ("reducing", [_]) => vec![call("max")],
            ("reducing", [first, _]) => vec![giving("fold", Some(self.value_type(*first, values_left)?))],
            ("toMap" | "toUnmodifiableMap" | "toConcurrentMap", [key, value, ..]) if is_function(*value, self.source) => {
                vec![made("associateBy", *key), made("mapValues", *value)]
            }
            // `Function.identity()`
            ("toMap" | "toUnmodifiableMap" | "toConcurrentMap", [key, ..]) => vec![made("associateBy", *key)],
            _ => return None,
        })
    }

    /// The function `link` is called with, as its last argument.
    fn function_given(&self, link: &Link) -> Option<Node<'a>> {
        self.last_argument(link).filter(|argument| is_function(*argument, self.source))
    }

    fn last_argument(&self, link: &Link) -> Option<Node<'a>> {
        self.value_at(link.given.last()?)
    }

    /// The value given to a call at `range`.
    fn value_at(&self, range: &Range<usize>) -> Option<Node<'a>> {
        let start = range.start;
        let mut node = self.tree.root_node().descendant_for_byte_range(start, start + 1)?;
        while let Some(parent) = node.parent().filter(|parent| parent.start_byte() == start && parent.end_byte() <= range.end)
            && !matches!(parent.kind(), "value_argument" | "annotated_lambda")
        {
            node = parent;
        }
        // `order` of Kotlin's `find(id = order)`.
        let argument = node.parent().filter(|parent| parent.kind() == "value_argument" && parent.named_child_count() > 1);
        match argument.filter(|argument| argument.start_byte() == start && argument.end_byte() <= range.end) {
            Some(argument) => last_child(argument),
            None => Some(node),
        }
    }

    /// The type `function`, a lambda or a reference (`Order::getCustomer`),
    /// returns.
    fn returned_by(&self, function: Node, values_left: usize) -> Option<ReceiverType> {
        if !matches!(function.kind(), "lambda_expression" | "lambda_literal") {
            return self.returned_by_reference(function, values_left);
        }
        let returned = self.type_of_all(&returned_values(function, self.source), values_left)?;
        // `Integer` for `x -> 1`: it is told as a type argument.
        match boxed(&returned.type_name) {
            class if class == returned.type_name || self.language_id == KOTLIN => Some(returned),
            class => Some(self.receiver(class, MemberView::Outside)),
        }
    }

    fn returned_by_reference(&self, reference: Node, values_left: usize) -> Option<ReceiverType> {
        let (owner, name) = self.source[reference.byte_range()].split_once("::")?;
        let (owner, name) = (owner.trim_end(), name.trim_start());
        // `Order::new`, and Kotlin's `::Order`.
        let created = if name == "new" { Some(owner) } else { Some(name).filter(|name| owner.is_empty() && starts_with_a_capital(name)) };
        if let Some(created) = created {
            let around = self.type_around(reference.start_byte()).unwrap_or_default();
            return Some(self.receiver(self.type_named(&around, created), MemberView::Outside));
        }
        let mut links = match owner {
            "" => Vec::new(),
            _ => chain_before(self.tree, self.source, reference.start_byte() + owner.len())?,
        };
        // A type's own member is called on what the function is given, else
        // that is its argument.
        let is_of_type = links.last().is_some_and(|link| link.arguments.is_none() && starts_with_a_capital(link.name));
        let arguments = match self.language_id {
            KOTLIN if is_of_type => None,
            _ => Some(usize::from(!is_of_type)),
        };
        links.push(Link { name, start: reference.end_byte() - name.len(), arguments, given: Vec::new() });
        self.follow(&links, reference.start_byte(), values_left.checked_sub(1)?)
    }

    /// The type of the expression `value`, when it is a chain, a cast or an
    /// object created there; Kotlin's `value ?: other` and `value!!` are
    /// `value`'s.
    pub fn value_type(&self, value: Node, values_left: usize) -> Option<ReceiverType> {
        let values_left = values_left.checked_sub(1)?;
        let around = || self.type_around(value.start_byte()).unwrap_or_default();
        let written = |node: Node| self.type_named(&around(), &self.source[node.byte_range()]);
        if self.language_id == KOTLIN
            && !is_open_creation(value)
            && let Some(told) = expression_type_kotlin(value, self.source)
        {
            return Some(self.receiver(self.type_named(&around(), &told), MemberView::Outside));
        }
        if self.language_id == KOTLIN
            && let Some((name, class)) = self.source[value.byte_range()].split_once("::class")
            && value.kind() == "navigation_expression"
            && matches!(class, "" | ".java" | ".javaObjectType")
        {
            let class = if class.is_empty() { "kotlin.reflect.KClass" } else { "java.lang.Class" };
            return Some(self.receiver(self.type_named(&around(), &format!("{class}<{name}>")), MemberView::Outside));
        }
        match value.kind() {
            "in_expression" | "is_expression" => Some(self.receiver("Boolean".to_string(), MemberView::Outside)),
            "parenthesized_expression" => self.value_type(value.named_child(0)?, values_left),
            // One of the values, which is what the parameter takes.
            "spread_expression" => {
                let mut values = self.value_type(value.named_child(0)?, values_left)?;
                values.follow_with(&steps_to_element());
                Some(values)
            }
            "cast_expression" => Some(self.receiver(written(value.child_by_field_name("type")?), MemberView::Outside)),
            "as_expression" => Some(self.receiver(written(value.child_by_field_name("right")?), MemberView::Outside)),
            "binary_expression" | "unary_expression" | "range_expression" | "infix_expression" => self.operation_type(value, values_left),
            "ternary_expression" | "if_expression" | "when_expression" | "try_expression" | "switch_expression" => {
                self.type_of_all(&values_of_branches(value, self.source)?, values_left)
            }
            // `new Box<Foo>()`, but not `new Box<>()`.
            "object_creation_expression"
                if value.child_by_field_name("type").is_some_and(|type_| self.is_with_arguments(type_)) =>
            {
                Some(self.receiver(written(value.child_by_field_name("type")?), MemberView::Outside))
            }
            "identifier" | "this" | "this_expression" | "field_access" | "method_invocation"
            | "object_creation_expression" | "navigation_expression" | "call_expression" | "array_access"
            | "index_expression" => {
                // From its start: a lambda's scope may end where its value does.
                self.follow(&chain_before(self.tree, self.source, value.end_byte())?, value.start_byte(), values_left)
            }
            _ => {
                let type_name = literal_type_java(value, self.source).filter(|_| self.language_id == JAVA)?;
                Some(self.receiver(self.type_named(&around(), &type_name), MemberView::Outside))
            }
        }
    }

    fn is_with_arguments(&self, type_: Node) -> bool {
        name_and_arguments(&self.source[type_.byte_range()]).is_some_and(|(_, arguments)| arguments != [""])
    }

    /// The type that each of `values` is of: one that they all extend where they
    /// differ. Those of a type that is not known are left out.
    fn type_of_all(&self, values: &[Node], values_left: usize) -> Option<ReceiverType> {
        let mut types: Vec<ReceiverType> = Vec::new();
        for type_ in values.iter().take(MAX_BRANCHES).filter_map(|value| self.value_type(*value, values_left)) {
            // Two of a type that are given other values may have other type
            // arguments.
            let same = types.iter_mut().find(|known| without_creation(known) == without_creation(&type_));
            match same {
                Some(known) if *known != type_ => *known = without_creation(known),
                Some(_) => {}
                None => types.push(type_),
            }
        }
        let others = types.split_off(types.len().min(1));
        let mut first = types.pop()?;
        if !others.is_empty() {
            first.follow_with(&[MemberStep { arguments: None, kind: StepKind::Common { others }, ..call("") }]);
        }
        Some(first)
    }

    /// The type of `a + b`, `!a`, `a to b` and the like. In Kotlin most are
    /// calls of a function of `a`'s type.
    fn operation_type(&self, operation: Node, values_left: usize) -> Option<ReceiverType> {
        let known = |type_name: &str| Some(self.receiver(type_name.to_string(), MemberView::Outside));
        let is_kotlin = self.language_id == KOTLIN;
        let mut cursor = operation.walk();
        let parts: Vec<Node> = operation.children(&mut cursor).filter(|part| !part.is_extra()).collect();
        let written = |part: Node| &self.source[part.byte_range()];
        let (left, operator, right) = match parts[..] {
            [left, operator, right] => (left, written(operator), right),
            [value, operator] if written(operator) == "!!" => return self.value_type(value, values_left),
            [operator, value] => {
                return match written(operator) {
                    "!" => known(if is_kotlin { "Boolean" } else { "boolean" }),
                    "-" | "+" if !is_kotlin => self.value_type(value, values_left),
                    _ => None,
                };
            }
            _ => return None,
        };
        match operator {
            "?:" => {
                let is_given = right.kind() != "return_expression" && right.kind() != "throw_expression";
                return self.type_of_all(&[left, right][..1 + usize::from(is_given)], values_left);
            }
            "==" | "!=" | "===" | "!==" | "<" | ">" | "<=" | ">=" | "&&" | "||" => {
                return known(if is_kotlin { "Boolean" } else { "boolean" });
            }
            "+" if !is_kotlin => {
                let is_text = |value: Node| self.value_type(value, values_left).is_some_and(|type_| type_.type_name == "String" && type_.steps.is_empty());
                return if is_text(left) || is_text(right) { known("String") } else { None };
            }
            _ if !is_kotlin => return None,
            _ => {}
        }
        let function = match operator {
            "+" => "plus",
            "-" => "minus",
            "*" => "times",
            "/" => "div",
            "%" => "rem",
            ".." => "rangeTo",
            "..<" => "rangeUntil",
            _ if operation.kind() == "infix_expression" => operator,
            _ => return None,
        };
        // `to` extends every type, one that no library knows too.
        let is_to = function == "to";
        let mut found = if is_to { only(type_of_imported_functions(&[], KOTLIN)?) } else { self.value_type(left, values_left)? };
        let given: Vec<GivenValue> = [left, right][usize::from(!is_to)..].iter().map(|value| self.given(value.byte_range())).collect();
        found.follow_with(&[MemberStep { arguments: Some(given.len()), given, ..call(function) }]);
        Some(found)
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

    /// The type `byte` sits in and those around it, the nearest first.
    pub fn types_around(&self, byte: usize) -> Vec<String> {
        let node = self.tree.root_node().named_descendant_for_byte_range(byte, byte);
        let all = node.map(|node| types_around(self.language_id, self.types, node, self.source)).unwrap_or_default();
        all.into_iter().filter_map(|around| self.types.name_of(around.type_node, self.source)).collect()
    }

    /// The type arguments written after the name of `link`, none for `<>`.
    pub fn type_arguments_after(&self, link: &Link) -> &'a str {
        type_arguments_at(self.source, link.start + link.name.len()).unwrap_or_default()
    }

    /// What `this` is at `byte`.
    fn this(&self, byte: usize, values_left: usize) -> Option<ReceiverType> {
        let mut all = Vec::new();
        let node = self.tree.root_node().named_descendant_for_byte_range(byte, byte)?;
        for (this, is_certain) in self.receivers(node, values_left) {
            all.push(this);
            if is_certain {
                return ReceiverType::first_of(all);
            }
        }
        all.extend(self.type_around(byte).map(|around| self.receiver(around, MemberView::Inside)));
        ReceiverType::first_of(all)
    }

    /// The type of `((Foo) bar)`, of any other expression in parentheses or of
    /// a string, which starts at `start`.
    fn group_type(&self, start: usize, values_left: usize) -> Option<ReceiverType> {
        if self.source[start..].starts_with('"') {
            return Some(self.receiver("String".to_string(), MemberView::Outside));
        }
        let group = self.tree.root_node().descendant_for_byte_range(start, start + 1)?.parent()?;
        self.value_type(Some(group).filter(|group| group.kind() == "parenthesized_expression")?, values_left)
    }

    /// Whether `method` of the Java type `type_name` returns what it is called
    /// on, be it of a type that extends this one: `B` of
    /// `Builder<B extends Builder<B>>`, as the builders of Lombok's
    /// `@SuperBuilder` do too.
    fn returns_its_receiver(&self, type_name: &str, method: &TypeMember) -> bool {
        if self.language_id != JAVA {
            return false;
        }
        let of_itself = || {
            let declaration = self.types.find(self.tree, self.source, type_name)?;
            let own_name = declared_name(declaration, self.source)?;
            let parameters = type_parameters(declaration, self.source);
            let (_, bound) = parameters.into_iter().find(|(name, _)| *name == method.type_text)?;
            Some(type_path(&bound?) == own_name)
        };
        of_itself() == Some(true) || returns_its_builder(self.tree, self.source, type_name, &method.type_text)
    }

    /// `type_name`, which may be named with type arguments (`receiver`), without
    /// them, and what each parameter of its declaration here stands for. A
    /// library's type stays as it is.
    pub fn with_its_arguments<'n>(&self, type_name: &'n str) -> (&'n str, TypeArguments) {
        let Some((path, arguments)) = name_and_arguments(type_name).filter(|(path, _)| self.declared(path).is_some()) else {
            return (type_name, Vec::new());
        };
        // One that Lombok adds has those of the type it is in.
        let outer = || self.types.find(self.tree, self.source, path.rsplit_once('.')?.0);
        let declaration = self.types.find(self.tree, self.source, path).or_else(outer);
        let parameters = declaration.map(|declaration| type_parameters(declaration, self.source)).unwrap_or_default();
        let known = parameters.into_iter().zip(arguments).filter(|(_, argument)| *argument != UNKNOWN);
        (path, known.map(|((name, _), argument)| (name, argument.to_string())).collect())
    }

    /// `written` in the body of `type_name`, given `arguments`. A parameter that
    /// nothing is given for is its bound.
    fn standing_for(&self, type_name: &str, arguments: &TypeArguments, written: &str) -> String {
        if arguments.iter().any(|(name, _)| name == written.trim_end_matches('?')) {
            return with_arguments(written, arguments);
        }
        let declaration = self.types.find(self.tree, self.source, type_name);
        let parameters = declaration.map(|declaration| type_parameters(declaration, self.source)).unwrap_or_default();
        let bound = parameters.into_iter().find(|(name, _)| name == written.trim_end_matches('?')).and_then(|(_, bound)| bound);
        bound.unwrap_or_else(|| with_arguments(written, arguments))
    }

    /// The type arguments `written` (`<Order, List<Long>>`), by names that any
    /// other file of the project understands. Empty when none is known, or they
    /// are too long: a type may be given to itself again and again.
    fn arguments_in_full(&self, written: &str, imports: &[String]) -> String {
        let Some((_, arguments)) = name_and_arguments(written).filter(|_| written.len() <= MAX_ARGUMENTS) else {
            return String::new();
        };
        let arguments: Vec<String> = arguments.into_iter().map(|argument| self.in_full(argument, imports)).collect();
        if arguments.iter().all(|argument| argument == UNKNOWN) {
            return String::new();
        }
        format!("<{}>", arguments.join(", "))
    }

    fn in_full(&self, written: &str, imports: &[String]) -> String {
        let written = without_wildcard(written).trim_end_matches('?');
        if written.is_empty() || written == "*" || written.contains("->") {
            return UNKNOWN.to_string();
        }
        let Some((name, arguments)) = name_and_arguments(written) else {
            return self.name_in_full(written, imports);
        };
        if self.language_id == JAVA && name == "Array" {
            return self.in_full(arguments[0], imports) + "[]";
        }
        self.name_in_full(name, imports) + &self.arguments_in_full(written, imports)
    }

    fn name_in_full(&self, name: &str, imports: &[String]) -> String {
        if type_path(name) != name {
            return name.to_string();
        }
        if let Some(path) = self.declared(name) {
            let package = package_of(self.tree.root_node(), self.source).unwrap_or_default();
            return if package.is_empty() { path } else { format!("{package}.{path}") };
        }
        let first = name.split('.').next();
        if imports.iter().any(|path| path.rsplit(['.', ' ']).next() == first) {
            return names_in_library(name, imports, self.language_id).swap_remove(0);
        }
        // Not told by the file: a type of its package, or one of `java.util.*`.
        let is_kotlin = self.language_id == KOTLIN;
        let of_jdk = library_types::package_of(name).filter(|_| !is_kotlin && is_holder(name, imports));
        known_everywhere(name, is_kotlin)
            .or_else(|| Some(format!("{}.{name}", of_jdk?)))
            .unwrap_or_else(|| name.to_string())
    }

    /// The type `written` in the body of `type_name` stands for. One written
    /// with arguments keeps them, `List<Shop.Order>`, an array being one too:
    /// `Array<Order>`. A package before it stays.
    pub fn type_named(&self, type_name: &str, written: &str) -> String {
        let written = without_wildcard(written);
        if written == UNKNOWN {
            return written.to_string();
        }
        if let Some(element) = written.strip_suffix("[]") {
            return format!("Array<{}>", self.type_named(type_name, element));
        }
        if let Some((name, arguments)) = name_and_arguments(written) {
            let nearest = self.nearest_type(type_name, name);
            let arguments: Vec<String> = arguments.iter().map(|written| self.type_named(type_name, written)).collect();
            return format!("{nearest}<{}>", arguments.join(", "));
        }
        self.nearest_type(type_name, written.replace(['(', ')'], "").trim_end_matches('?'))
    }

    /// `written` in the body of `type_name`: a type declared there or in one
    /// around it, else just what it says.
    fn nearest_type(&self, type_name: &str, written: &str) -> String {
        let types = type_path(written);
        // One with its package is none of those.
        let mut outer = (types == written).then_some(type_name);
        while let Some(path) = outer {
            let nested = format!("{path}.{types}");
            if self.declared(&nested).is_some() {
                return nested;
            }
            outer = path.rsplit_once('.').map(|(outer, _)| outer);
        }
        written.to_string()
    }

    /// The whole name of `type_name` when this source has it, be it a builder
    /// that Lombok adds.
    fn declared(&self, type_name: &str) -> Option<String> {
        if let Some(node) = self.types.find(self.tree, self.source, type_name) {
            return self.types.name_of(node, self.source);
        }
        (self.language_id == JAVA).then(|| generated_type(self.tree, self.source, type_name))?
    }

    /// The type `written`, as `type_named` names it. The answer has its type
    /// arguments in `type_name`, by their names in full: `Box<com.example.Order>`.
    pub fn receiver(&self, written: String, view: MemberView) -> ReceiverType {
        self.receiver_among(written, view, false)
    }

    /// `receiver`, where `written` may be known to be one of the library's
    /// types that hold others.
    fn receiver_among(&self, written: String, view: MemberView, is_known_holder: bool) -> ReceiverType {
        let imports = || imported_paths(self.tree.root_node(), self.source, self.language_id);
        let (name, arguments) = written.split_at(written.find('<').unwrap_or(written.len()));
        let path = type_path(name);
        let declared = self.declared(&path);
        if declared.is_none() && name_and_arguments(&written).is_some() && (is_known_holder || is_holder(name, &imports())) {
            // Its arguments are names of this file.
            let library_names = self.library_names(name, arguments, &imports());
            return ReceiverType {
                type_name: written,
                source_name: path,
                view,
                in_this_file: true,
                library_names,
                steps: Vec::new(),
                is_the_receivers: false,
                otherwise: None,
                excluded: Vec::new(),
            };
        }
        let in_this_file = declared.is_some();
        let mut library_names = if in_this_file { Vec::new() } else { self.library_names(name, arguments, &imports()) };
        let mut type_name = declared.unwrap_or_else(|| if path == name { self.imported(&path) } else { path });
        let mut steps = Vec::new();
        // A constant can be imported by its own name as well as a type.
        if is_by_name(view)
            && !in_this_file
            && let Some((first, rest)) = type_name.split_once('.')
        {
            steps.extend(rest.split('.').map(|name| MemberStep { arguments: None, ..call(name) }));
            for name in &mut library_names {
                name.truncate(name.len() - name.strip_suffix(rest).map_or(0, |_| rest.len() + 1));
            }
            type_name = first.to_string();
        }
        let source_name = type_name.split('.').next().unwrap_or_default().to_string();
        if !arguments.is_empty() {
            type_name += &self.arguments_in_full(arguments, &imports());
        }
        ReceiverType {
            source_name,
            type_name,
            view,
            in_this_file,
            library_names,
            steps,
            is_the_receivers: false,
            otherwise: None,
            excluded: Vec::new(),
        }
    }

    /// What the library may know the type `name<arguments>` by.
    fn library_names(&self, name: &str, arguments: &str, imports: &[String]) -> Vec<String> {
        let names = names_in_library(name, imports, self.language_id).into_iter();
        names.map(|name| name + arguments).collect()
    }

    /// `type_name` with the types its first one is imported through:
    /// `Foo.Builder` for `Builder` after `import com.example.Foo.Builder`.
    fn imported(&self, type_name: &str) -> String {
        let (first, rest) = type_name.split_at(type_name.find('.').unwrap_or(type_name.len()));
        let paths = imported_paths(self.tree.root_node(), self.source, self.language_id);
        let import = paths.iter().map(|path| path.split_once(" as ").unwrap_or((path, path))).find(|(_, called)| {
            called.trim().rsplit('.').next() == Some(first)
        });
        import.map_or_else(|| type_name.to_string(), |(path, _)| type_path(path.trim()) + rest)
    }

    /// `found` with the members to follow by the names they are declared with,
    /// where the file imports them under others.
    pub fn by_own_names(&self, mut found: ReceiverType) -> ReceiverType {
        let aliases = import_aliases(self.tree.root_node(), self.source, self.language_id);
        if !aliases.is_empty() {
            rename_steps(&mut found, &aliases);
        }
        found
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

/// The type Java's `value` has by its form alone.
fn literal_type_java(value: Node, source: &str) -> Option<String> {
    let text = &source[value.byte_range()];
    Some(match value.kind() {
        "string_literal" => "String".to_string(),
        "character_literal" => "char".to_string(),
        "true" | "false" | "instanceof_expression" => "boolean".to_string(),
        "decimal_integer_literal" | "hex_integer_literal" | "octal_integer_literal" | "binary_integer_literal" => {
            if text.ends_with(['l', 'L']) { "long" } else { "int" }.to_string()
        }
        "decimal_floating_point_literal" | "hex_floating_point_literal" => {
            if text.ends_with(['f', 'F']) { "float" } else { "double" }.to_string()
        }
        "class_literal" => format!("Class<{}>", &source[value.named_child(0)?.byte_range()]),
        "array_creation_expression" => {
            let mut cursor = value.walk();
            let dimensions = value.children_by_field_name("dimensions", &mut cursor);
            let count: usize = dimensions.map(|dimensions| source[dimensions.byte_range()].matches("[").count()).sum();
            source[value.child_by_field_name("type")?.byte_range()].to_string() + &"[]".repeat(count)
        }
        _ => return None,
    })
}

/// Whether `node` is a lambda or a reference to a function. The grammar takes
/// Kotlin's `Order::customer` for a member of `Order`.
fn is_function(node: Node, source: &str) -> bool {
    match node.kind() {
        "lambda_expression" | "lambda_literal" | "method_reference" | "callable_reference" => true,
        "navigation_expression" => node.child(1).is_some_and(|joint| &source[joint.byte_range()] == "::"),
        _ => false,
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
        is_common: false,
        lambda: None,
    }
}

fn type_member((name, keyword): (String, &str)) -> TypeMember {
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

fn method_member(method: MethodSignature) -> TypeMember {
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

#[cfg(test)]
#[path = "code_model_test.rs"]
mod code_model_test;
