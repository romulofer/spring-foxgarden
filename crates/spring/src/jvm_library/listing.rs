//! Lists members, those that are inherited after those that are not.

use std::collections::HashSet;

use fg_extension::{MemberKind, MemberView, TypeMember};

use super::types::{Method, Type, is_seen, is_written};
use super::{JvmLibrary, shown};
use crate::class_file::{FINAL, Member, STATIC, VARARGS};
use crate::library_types::{name_and_arguments, without_wildcard};
use crate::type_names::starts_with_a_capital;
use crate::type_signature::{MethodType, field_type};

/// The members of a type and its supertypes, those of a subtype added first. Of
/// those that would read the same in a list, and of a method and the ones it
/// overrides, one is kept.
#[derive(Default)]
pub(crate) struct Listed {
    pub members: Vec<TypeMember>,
    /// Of the methods so far, each with its arguments' types.
    signatures: HashSet<(String, Vec<String>)>,
    /// Whether each is a method, its name and number of parameters.
    added: HashSet<(bool, String, usize)>,
    /// Of those that every type has.
    pub(super) common: Vec<(String, Vec<String>)>,
}

impl Listed {
    /// The fields `owner` declares, `is_own` when it is the type itself.
    pub fn add_fields(&mut self, owner: &Type, is_own: bool, view: MemberView, is_kotlin: bool) {
        for field in &owner.class.fields {
            if !is_written(field) || !is_seen(field.access, false, owner, is_own, view) {
                continue;
            }
            let Some(type_text) = field_type(&field.signature, &owner.arguments) else { continue };
            if !self.members.iter().any(|known| known.kind == MemberKind::Field && known.name == field.name) {
                self.members.push(TypeMember {
                    name: field.name.clone(),
                    kind: MemberKind::Field,
                    type_text: shown(&type_text, is_kotlin),
                    params: Vec::new(),
                    read_only: field.access & FINAL != 0,
                    is_common: false,
                    lambda: None,
                });
            }
        }
    }

    /// The same, for the methods that `is_wanted`.
    pub fn add_methods(
        &mut self,
        library: &JvmLibrary,
        owner: &Type,
        is_own: bool,
        view: MemberView,
        is_kotlin: bool,
        is_wanted: impl Fn(&Method) -> bool,
    ) {
        let owner = &library.with_names(owner);
        for method in owner.methods().filter(is_wanted) {
            let signature = (method.member.name.clone(), method.type_.arguments.clone());
            let is_common = self.common.contains(&signature);
            if is_seen(method.member.access, true, owner, is_own, view) && self.signatures.insert(signature) {
                if view == MemberView::Overridable {
                    self.add(written_out(method));
                    continue;
                }
                let lambda = if is_kotlin { library.taken_lambda(&method.type_.arguments) } else { None };
                self.add(TypeMember { is_common, lambda, ..listed(method, is_kotlin) });
            }
        }
    }

    /// Whether one like `member`, by its name and number of parameters, was
    /// added.
    pub fn has(&self, member: &TypeMember) -> bool {
        self.added.contains(&(member.kind == MemberKind::Method, member.name.clone(), member.params.len()))
    }

    pub fn add(&mut self, member: TypeMember) {
        self.added.insert((member.kind == MemberKind::Method, member.name.clone(), member.params.len()));
        let alike = self.members.iter_mut().find(|known| {
            (known.kind, &known.name, &known.type_text, &known.lambda)
                == (member.kind, &member.name, &member.type_text, &member.lambda)
        });
        match alike {
            // The caret goes between the parentheses of either.
            Some(known) if known.params.is_empty() => known.params = member.params,
            Some(_) => {}
            None => self.members.push(member),
        }
    }
}

/// `method` as an override in Java writes it, which may lack the imports of its
/// types.
fn written_out(method: Method) -> TypeMember {
    let method = with_repeated(method);
    // `java.lang.reflect` is no part of `java.lang`.
    let known = |written: &str| {
        let mut parts = written.split("java.lang.");
        let first = parts.next().unwrap_or_default().to_string();
        parts.fold(first, |short, part| short + if starts_with_a_capital(part) { "" } else { "java.lang." } + part)
    };
    let types: Vec<String> = method.type_.arguments.iter().map(|argument| known(argument)).collect();
    let type_text = known(&method.type_.returns);
    let member = listed(method, false);
    let params = types.into_iter().zip(member.params).map(|(type_, (_, name))| (type_, name)).collect();
    TypeMember { type_text, params, ..member }
}

/// `method` with `...` for the array it can be given one by one.
pub(super) fn with_repeated(mut method: Method) -> Method {
    if method.member.access & VARARGS != 0
        && let Some(last) = method.type_.arguments.last_mut()
        && let Some(repeated) = last.strip_suffix("[]")
    {
        *last = format!("{repeated}...");
    }
    method
}

/// `method` as a list shows it. To Kotlin a getter is a property, and a
/// `suspend` function has no `Continuation`.
pub(super) fn listed(method: Method, is_kotlin: bool) -> TypeMember {
    let mut name = method.member.name.clone();
    let names = &method.member.parameters;
    let MethodType { mut arguments, mut returns, .. } = method.type_;
    let has_names = names.len() == arguments.len();
    let mut kind = MemberKind::Method;
    if is_kotlin {
        if let Some(result) = suspended(&arguments) {
            returns = result;
            arguments.pop();
        }
        if let Some(property) = kotlin_property(&name).filter(|_| arguments.is_empty() && returns != "void" && !is_static(method.member)) {
            (name, kind) = (property, MemberKind::Field);
        }
    }
    // Kotlin's compiler names what it adds itself with a `$`.
    let name_of = |at: usize| names.get(at).filter(|name| has_names && !name.contains('$')).cloned().unwrap_or_default();
    TypeMember {
        name,
        kind,
        type_text: shown(&returns, is_kotlin),
        params: arguments.iter().enumerate().map(|(at, argument)| (shown(argument, is_kotlin), name_of(at))).collect(),
        read_only: kind == MemberKind::Field,
        is_common: false,
        lambda: None,
    }
}

pub(super) fn is_object(owner: &Type) -> bool {
    owner.class.name == "java/lang/Object"
}

pub(super) fn is_static(member: &Member) -> bool {
    member.access & STATIC != 0
}

/// What a `suspend` function with these `arguments` gives.
pub(super) fn suspended(arguments: &[String]) -> Option<String> {
    let (name, result) = name_and_arguments(arguments.last()?)?;
    let result = without_wildcard(result.first()?);
    (name == "kotlin.coroutines.Continuation").then(|| result.to_string())
}

/// The property Kotlin sees in the getter `method`: `year` for `getYear`, and
/// `isEmpty` for itself.
pub(crate) fn kotlin_property(method: &str) -> Option<String> {
    let after = |prefix| method.strip_prefix(prefix).filter(|rest: &&str| rest.starts_with(|c: char| !c.is_lowercase()));
    if after("is").is_some() {
        return Some(method.to_string());
    }
    // `getURLPath` is `urlPath`.
    let name = after("get")?;
    let capitals = name.chars().take_while(|c| c.is_uppercase()).count();
    let lowered = if capitals > 1 && capitals < name.chars().count() { capitals - 1 } else { capitals };
    let start: String = name.chars().take(lowered).flat_map(char::to_lowercase).collect();
    Some(start + &name.chars().skip(lowered).collect::<String>())
}
