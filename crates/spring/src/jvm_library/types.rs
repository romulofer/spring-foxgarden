//! A type of the library and its methods, as its class file tells them.

use std::sync::Arc;

use fg_extension::{MemberKind, MemberView, TypeMember};

use super::listing::{listed, with_repeated};
use crate::call_types;
use crate::class_file::{ABSTRACT, ClassFile, FINAL, INTERFACE, Member, PROTECTED, PUBLIC, STATIC, SYNTHETIC};
use crate::library_types::UNKNOWN;
use crate::type_signature::{MethodType, TypeArguments, class_signature, dotted, method_type};

/// A class with what its type parameters stand for.
#[derive(Clone)]
pub(crate) struct Type {
    pub class: Arc<ClassFile>,
    pub(super) arguments: TypeArguments,
}

/// A method as it is with those.
pub(crate) struct Method<'a> {
    pub member: &'a Member,
    pub type_: MethodType,
}

/// `class` with `arguments` for its type parameters. Without them each is its
/// bound.
pub(super) fn type_with(class: Arc<ClassFile>, arguments: Vec<String>) -> Type {
    let parameters = class
        .signature
        .as_deref()
        .and_then(|signature| class_signature(signature, &Vec::new()))
        .map(|signature| signature.parameters)
        .unwrap_or_default();
    let has_all = arguments.len() == parameters.len();
    let mut arguments = arguments.into_iter();
    // `Assert<?>` for the bound `Assert<SELF>` of `SELF`: a chain can go
    // through any number of those.
    let bound = |bound: &str| call_types::with_parameters(bound, &parameters, &Vec::new());
    let arguments = parameters
        .iter()
        .map(|(name, of)| {
            let argument = arguments.next().filter(|argument| has_all && argument != UNKNOWN);
            (name.clone(), argument.unwrap_or_else(|| bound(of)))
        })
        .collect();
    Type { class, arguments }
}

impl Type {
    pub fn supertypes(&self) -> Vec<String> {
        let signature = self.class.signature.as_deref().and_then(|signature| class_signature(signature, &self.arguments));
        signature.map_or_else(|| self.class.supertypes.iter().map(|name| dotted(name)).collect(), |found| found.supertypes)
    }

    /// `java.util.Map.Entry<Long, Order>`
    pub(super) fn written(&self) -> String {
        let name = dotted(&self.class.name);
        let arguments: Vec<&str> = self.arguments.iter().map(|(_, argument)| argument.as_str()).collect();
        if arguments.is_empty() { name } else { format!("{name}<{}>", arguments.join(", ")) }
    }

    /// Whether a type called `name` is declared inside.
    pub fn has_nested(&self, name: &str) -> bool {
        self.class.nested.iter().any(|(nested, _)| nested == name)
    }

    /// The methods `name` it declares itself, as `view` shows them to a type
    /// that inherits them.
    pub fn overloads(&self, view: MemberView, name: &str, is_kotlin: bool) -> impl Iterator<Item = TypeMember> {
        self.overloads_as(false, view, name, is_kotlin)
    }

    pub(super) fn overloads_as(&self, is_own: bool, view: MemberView, name: &str, is_kotlin: bool) -> impl Iterator<Item = TypeMember> {
        let methods = self.methods_that(move |method| method.name == name && is_seen(method.access, true, self, is_own, view));
        methods.map(move |method| listed(with_repeated(method), is_kotlin)).filter(|member| member.kind == MemberKind::Method)
    }

    /// What creates a value of it: of an abstract class, for a subclass to
    /// call.
    pub(super) fn constructors(&self, is_kotlin: bool) -> Vec<TypeMember> {
        let wanted = if self.is(ABSTRACT) { PUBLIC | PROTECTED } else { PUBLIC };
        let name = self.class.name.rsplit(['/', '$']).next().unwrap_or_default();
        let constructors = self.class.methods.iter().filter(|method| {
            method.name == "<init>" && method.access & wanted != 0 && method.access & SYNTHETIC == 0
        });
        let created = constructors.filter_map(|member| {
            let type_ = method_type(&member.signature, &self.arguments)?;
            let member = listed(with_repeated(Method { member, type_ }), is_kotlin);
            Some(TypeMember { name: name.to_string(), type_text: String::new(), ..member })
        });
        created.collect()
    }

    pub fn is_interface(&self) -> bool {
        self.is(INTERFACE)
    }

    pub(super) fn is(&self, flag: u16) -> bool {
        self.class.access & flag != 0
    }

    pub fn methods(&self) -> impl Iterator<Item = Method<'_>> {
        self.methods_that(|_| true)
    }

    /// Those that `is_wanted`: reading what a method takes and gives costs far
    /// more than its name.
    pub(super) fn methods_that(&self, is_wanted: impl Fn(&Member) -> bool) -> impl Iterator<Item = Method<'_>> {
        self.class
            .methods
            .iter()
            .filter(move |method| is_written(method) && is_wanted(method))
            .filter_map(|member| Some(Method { member, type_: method_type(&member.signature, &self.arguments)? }))
    }
}

/// Whether an interface leaves `method` to be implemented. `Comparator`
/// declares `equals` again.
pub(super) fn is_open(method: &Member) -> bool {
    method.access & ABSTRACT != 0 && !matches!(method.name.as_str(), "equals" | "hashCode" | "toString")
}

/// Whether source code can name `member`: constructors, bridges and Kotlin's
/// mangled names it cannot.
pub(super) fn is_written(member: &Member) -> bool {
    member.access & SYNTHETIC == 0 && !member.name.contains(['<', '-', '$'])
}

/// Whether `view` is of what a type has without a value of it.
pub(crate) fn is_by_name(view: MemberView) -> bool {
    crate::code_model::is_by_name(view)
}

/// Whether `view` shows a method or a field with `access` that `owner`, the type
/// itself or one of its supertypes, declares.
pub(super) fn is_seen(access: u16, is_method: bool, owner: &Type, is_own: bool, view: MemberView) -> bool {
    let is_static = access & STATIC != 0;
    // An interface's static methods are not handed down.
    let is_kept = is_method && owner.is(INTERFACE);
    match view {
        MemberView::Outside => access & PUBLIC != 0 && !is_static,
        MemberView::Static | MemberView::StaticInside | MemberView::StaticWithInherited => access & PUBLIC != 0 && is_static && (is_own || !is_kept),
        MemberView::InheritedStatic => access & (PUBLIC | PROTECTED) != 0 && is_static && !is_kept,
        MemberView::Inside | MemberView::Inherited => access & (PUBLIC | PROTECTED) != 0 && !(is_static && is_kept),
        // `Type::constructors`
        MemberView::Constructors => false,
        MemberView::Overridable => access & (PUBLIC | PROTECTED) != 0 && access & (STATIC | FINAL) == 0,
    }
}
