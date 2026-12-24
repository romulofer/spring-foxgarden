//! The library's types as a Kotlin file sees them: those Kotlin has of its own
//! instead of the JDK's (`kotlin_names`), and with every type the standard
//! library's functions that extend it. Every type here is written as Kotlin
//! writes it, in full.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::rc::Rc;

use fg_extension::{MemberKind, MemberStep, MemberView, StepKind, TypeMember};

use crate::call_types::{Callee, Types};
use crate::class_file::{PUBLIC, STATIC};
use crate::jvm_library::{Found, JvmLibrary, Listed, MAX_SUPERTYPES, Type, created, found_in, kotlin_property};
use crate::kotlin_library::{Extension, KotlinLibrary};
use crate::kotlin_metadata::{ANY, Callable, Class};
use crate::kotlin_names::{in_kotlin, java_name, shown_in_kotlin};
use crate::library_types::{THIS, UNKNOWN, name_and_arguments, without_wildcard};
use crate::type_signature::{MethodType, OBJECT, TypeArguments, dotted};

const KOTLIN_ANY: &str = "kotlin.Any";

/// The methods Kotlin shows of the JDK's types that it has its own instead of.
const SEEN_OF_JAVAS: &[(&str, &[&str])] = &[
    ("kotlin.CharSequence", &["chars", "codePoints"]),
    ("kotlin.collections.Iterable", &["forEach", "spliterator"]),
    ("kotlin.collections.Iterator", &["forEachRemaining"]),
    ("kotlin.collections.Collection", &["parallelStream", "stream"]),
    ("kotlin.collections.MutableCollection", &["removeIf"]),
    ("kotlin.collections.MutableList", &["addFirst", "addLast", "removeFirst", "removeLast", "replaceAll"]),
    ("kotlin.collections.Map", &["forEach", "getOrDefault"]),
    (
        "kotlin.collections.MutableMap",
        &["compute", "computeIfAbsent", "computeIfPresent", "merge", "putIfAbsent", "replace", "replaceAll"],
    ),
    (
        "kotlin.Throwable",
        &[
            "addSuppressed", "fillInStackTrace", "getLocalizedMessage", "getStackTrace", "getSuppressed", "initCause",
            "printStackTrace", "setStackTrace",
        ],
    ),
];

/// Those of them that give nothing for a key that has no value.
const MAY_GIVE_NULL: &[&str] = &["compute", "computeIfPresent", "merge", "putIfAbsent", "replace"];

/// One question about the library.
pub(crate) struct KotlinView<'a> {
    jvm: &'a JvmLibrary,
    kotlin: &'a KotlinLibrary,
    /// The types gone through, each with its supertypes.
    known: RefCell<HashMap<String, Rc<Vec<Owner<'a>>>>>,
}

/// A type that has members of its own.
struct Owner<'a> {
    /// In full, without arguments.
    name: String,
    /// With them.
    written: String,
    declared: Declared<'a>,
}

enum Declared<'a> {
    /// With what its type parameters stand for.
    Kotlin(&'a Class, TypeArguments),
    ClassFile(Type),
}

impl<'a> KotlinView<'a> {
    pub fn new(jvm: &'a JvmLibrary, kotlin: &'a KotlinLibrary) -> Self {
        Self { jvm, kotlin, known: RefCell::default() }
    }

    /// `TypeLibrary::members`
    pub fn members(&self, type_name: &str, view: MemberView) -> Option<Vec<TypeMember>> {
        let type_name = in_kotlin(type_name);
        let owners = self.owners(&type_name);
        let first = owners.first()?;
        if view != MemberView::Static {
            return Some(self.listed(&type_name, view).members);
        }
        let mut members = match self.companion(first) {
            Some(companion) => self.listed(&companion, MemberView::Outside).members,
            None => Vec::new(),
        };
        if let Declared::ClassFile(found) = &first.declared {
            members.extend(self.jvm.statics(found, true));
        }
        Some(members)
    }

    /// `TypeLibrary::overloads`
    pub fn overloads(&self, type_name: &str, view: MemberView, name: &str) -> Vec<TypeMember> {
        let type_name = in_kotlin(type_name);
        let owners = self.owners(&type_name);
        let Some(first) = owners.first() else { return Vec::new() };
        if matches!(view, MemberView::Static | MemberView::Constructors) {
            let companion = self.companion(first).filter(|_| view == MemberView::Static);
            let mut found = companion.map(|companion| self.overloads(&companion, MemberView::Outside, name)).unwrap_or_default();
            if let Declared::ClassFile(type_) = &first.declared {
                found.extend(self.jvm.overloads_of(type_, view, name, true));
            }
            return found;
        }
        let mut found: Vec<TypeMember> = Vec::new();
        let mut add = |member: TypeMember| {
            let is_known = found.iter().any(|known| {
                known.params.iter().map(|(type_, _)| type_).eq(member.params.iter().map(|(type_, _)| type_))
            });
            if !is_known {
                found.push(member);
            }
        };
        let is_it = |callable: &Callable| callable.is_function && callable.name == name;
        for owner in owners.iter() {
            match &owner.declared {
                Declared::ClassFile(type_) => type_.overloads(view, name, true).for_each(&mut add),
                Declared::Kotlin(class, arguments) => {
                    class.members.iter().filter(|member| is_it(member)).for_each(|member| add(member_of(member, arguments, false)));
                    if SEEN_OF_JAVAS.iter().any(|(of, seen)| *of == owner.name && seen.contains(&name))
                        && let Some(java) = self.of_java(owner)
                    {
                        java.overloads(MemberView::Outside, name, true).for_each(&mut add);
                    }
                }
            }
        }
        if view == MemberView::Outside {
            for (extension, arguments, _) in self.extensions(&owners, |extension| !extension.is_deprecated && is_it(&extension.callable)) {
                add(member_of(&extension.callable, &arguments, false));
            }
        }
        found
    }

    /// `TypeLibrary::member_type`
    pub fn member_type(&self, type_name: &str, step: &MemberStep) -> Option<(String, MemberView)> {
        let type_name = in_kotlin(type_name);
        let owners = self.owners(&type_name);
        let first = owners.first()?;
        if step.arguments.is_none() {
            let nested = format!("{}.{}", first.name, step.name);
            let is_nested = match &first.declared {
                Declared::Kotlin(..) => self.kotlin.class(&nested).is_some(),
                Declared::ClassFile(found) => found.has_nested(&step.name),
            };
            if is_nested {
                return Some((nested, MemberView::Static));
            }
        }
        seen_outside(self.found_with_companion(&type_name, step)?.told(step, self)?)
    }

    /// `TypeLibrary::depends_on_arguments`
    pub fn depends_on_arguments(&self, type_name: &str, step: &MemberStep) -> bool {
        self.found_with_companion(&in_kotlin(type_name), step).is_some_and(|found| found.depends_on_arguments(step))
    }

    /// The type of `step`, a call on nothing: `listOf(order)`.
    pub fn function_type(&self, step: &MemberStep) -> Option<(String, MemberView)> {
        seen_outside(self.function(step)?.told(step, self)?)
    }

    pub fn function_depends_on_arguments(&self, step: &MemberStep) -> bool {
        self.function(step).is_some_and(|found| found.depends_on_arguments(step))
    }

    /// The functions `step` may be, among those that are called on nothing.
    /// One that extends any type takes that value first: `a to b` is `to(a, b)`,
    /// whatever `a` is.
    fn function(&self, step: &MemberStep) -> Option<Found> {
        let functions = self.kotlin.functions(&step.name).iter().filter(|function| is_called(function, step));
        let mut callees: Vec<Callee> = functions.map(|function| callee(function, &Vec::new())).collect();
        if callees.is_empty() {
            let of_any = self.kotlin.extensions("").iter().map(|extension| &extension.callable);
            callees.extend(of_any.filter(|callable| callable.name == step.name && callable.is_function).filter_map(|callable| {
                let mut callee = callee(callable, &Vec::new());
                callee.type_.arguments.insert(0, callable.receiver.clone()?);
                (step.arguments == Some(callee.type_.arguments.len())).then_some(callee)
            }));
        }
        (!callees.is_empty()).then_some(Found::Functions(callees))
    }

    /// The member `step` of `written`, or of its companion.
    fn found_with_companion(&self, written: &str, step: &MemberStep) -> Option<Found> {
        if step.kind == StepKind::Creation {
            return created(&self.jvm.find(java_name(written).unwrap_or(written))?, step).map(as_kotlin);
        }
        self.found(written, step).or_else(|| self.found(&self.companion(self.owners(written).first()?)?, step))
    }

    /// The type whose members come after `owner`'s name: its companion, or the
    /// `object` it is.
    fn companion(&self, owner: &Owner) -> Option<String> {
        match &owner.declared {
            Declared::Kotlin(class, _) => Some(format!("{}.Companion", class.name)).filter(|name| self.kotlin.class(name).is_some()),
            Declared::ClassFile(found) => Some(dotted(&self.jvm.kotlin_object(found)?.class.name)),
        }
    }

    /// `written` and every type it extends or implements, the nearest first and
    /// `Any` last. Empty when there is no such type.
    fn owners(&self, written: &str) -> Rc<Vec<Owner<'a>>> {
        if let Some(owners) = self.known.borrow().get(written) {
            return owners.clone();
        }
        let mut owners: Vec<Owner> = Vec::new();
        let mut next = VecDeque::from([written.to_string()]);
        while let Some(written) = next.pop_front().filter(|_| owners.len() < MAX_SUPERTYPES) {
            let Some(owner) = self.owner(&written) else { continue };
            if owners.iter().any(|known| known.name == owner.name) || (owner.name == KOTLIN_ANY && !owners.is_empty()) {
                continue;
            }
            next.extend(owner.supertypes());
            owners.push(owner);
        }
        if owners.first().is_some_and(|first| first.name != KOTLIN_ANY) {
            owners.extend(self.owner(KOTLIN_ANY));
        }
        let owners = Rc::new(owners);
        self.known.borrow_mut().insert(written.to_string(), owners.clone());
        owners
    }

    fn owner(&self, written: &str) -> Option<Owner<'a>> {
        let written = without_wildcard(written).trim_end_matches('?');
        let (name, arguments) = name_and_arguments(written).unwrap_or((written, Vec::new()));
        let Some(class) = self.kotlin.class(name) else {
            let found = self.jvm.find(written)?;
            return Some(Owner { name: dotted(&found.class.name), written: written.to_string(), declared: Declared::ClassFile(found) });
        };
        let has_all = arguments.len() == class.parameters.len();
        let arguments = class.parameters.iter().enumerate().map(|(at, (parameter, _))| {
            let argument = if has_all { without_wildcard(arguments[at]) } else { UNKNOWN };
            (parameter.clone(), argument.to_string())
        });
        Some(Owner { name: name.to_string(), written: written.to_string(), declared: Declared::Kotlin(class, arguments.collect()) })
    }

    /// The JDK's type that `owner`, one of Kotlin's own, is when it runs.
    fn of_java(&self, owner: &Owner) -> Option<Type> {
        let Declared::Kotlin(class, arguments) = &owner.declared else { return None };
        let arguments: Vec<&str> = arguments.iter().map(|(_, argument)| argument.as_str()).collect();
        let name = java_name(&class.name)?;
        self.jvm.find(&if arguments.is_empty() { name.to_string() } else { format!("{name}<{}>", arguments.join(", ")) })
    }

    /// The members a value of the type `written` has, and for `Outside` the
    /// functions that extend it: of `super.` there are none.
    fn listed(&self, written: &str, view: MemberView) -> Listed {
        let owners = self.owners(written);
        // What Kotlin has under another name or not at all: `size()` of
        // `ArrayList`.
        let mut renamed: HashSet<(String, usize)> = HashSet::new();
        for java in owners.iter().filter_map(|owner| self.of_java(owner)) {
            let seen = java.methods().filter(|method| method.member.access & (PUBLIC | STATIC) == PUBLIC);
            renamed.extend(seen.map(|method| (method.member.name.clone(), method.type_.arguments.len())));
        }

        let mut listed = Listed::default();
        for (at, owner) in owners.iter().enumerate() {
            match &owner.declared {
                Declared::ClassFile(found) => {
                    listed.add_fields(found, at == 0, view, true);
                    listed.add_methods(found, at == 0, view, true, |method| {
                        !renamed.contains(&(method.member.name.clone(), method.type_.arguments.len()))
                    });
                }
                Declared::Kotlin(class, arguments) => {
                    for member in class.members.iter().filter(|member| !is_component(&member.name)) {
                        add_new(&mut listed, member_of(member, arguments, owner.name == KOTLIN_ANY));
                    }
                    let seen = SEEN_OF_JAVAS.iter().find(|(name, _)| *name == owner.name).map_or(&[][..], |(_, seen)| *seen);
                    if !seen.is_empty()
                        && let Some(java) = self.of_java(owner)
                    {
                        let known = listed.members.len();
                        listed.add_methods(&java, false, MemberView::Outside, true, |method| seen.contains(&method.member.name.as_str()));
                        for member in &mut listed.members[known..] {
                            let gives_a_value = !matches!(member.type_text.as_str(), "" | "Boolean");
                            if gives_a_value && MAY_GIVE_NULL.contains(&member.name.as_str()) {
                                member.type_text.push('?');
                            }
                        }
                    }
                }
            }
        }
        // `toString` of `String` too.
        let any = self.kotlin.class(KOTLIN_ANY);
        let everyones = |member: &TypeMember| {
            any.is_some_and(|any| any.members.iter().any(|of_any| of_any.name == member.name && of_any.arguments.len() == member.params.len()))
        };
        listed.members.iter_mut().for_each(|member| member.is_common |= everyones(member));
        if view == MemberView::Outside {
            for (extension, found, is_common) in self.extensions(&owners, |extension| {
                !extension.is_deprecated && !is_component(&extension.callable.name)
            }) {
                // `also` of `Any` gives `T`: the project's types are asked for
                // by that name, and it is not one they give back.
                let is_any = owners.len() == 1 && owners[0].name == KOTLIN_ANY;
                let found = if is_any { Vec::new() } else { found };
                add_new(&mut listed, member_of(&extension.callable, &found, is_common));
            }
        }
        listed
    }

    /// Those that extend one of `owners`, with what their type parameters stand
    /// for as far as `owners` tell, and whether every type has them. The
    /// nearest type's come first.
    fn extensions(
        &self,
        owners: &[Owner],
        is_wanted: impl Fn(&Extension) -> bool,
    ) -> Vec<(&'a Extension, TypeArguments, bool)> {
        let mut found = Vec::new();
        let of_any = owners.first().map(|first| (first, "")).into_iter();
        for (owner, receiver) in owners.iter().map(|owner| (owner, owner.name.as_str())).chain(of_any) {
            for extension in self.kotlin.extensions(receiver).iter().filter(|extension| is_wanted(extension)) {
                let callable = &extension.callable;
                let mut arguments = Vec::new();
                let receiver = callable.receiver.as_deref().unwrap_or_default();
                if self.fits(&owner.written, receiver, &callable.parameters, &mut arguments, 0) {
                    let is_common = match callable.parameters.iter().find(|(name, _)| name == receiver.trim_end_matches('?')) {
                        Some((_, bound)) => bound == ANY,
                        None => owner.name == KOTLIN_ANY,
                    };
                    found.push((extension, arguments, is_common));
                }
            }
        }
        found
    }

    /// Whether a value of the type `written` can be one of `pattern`, which
    /// names some of `parameters`. `found` gets what these stand for.
    fn fits(&self, written: &str, pattern: &str, parameters: &TypeArguments, found: &mut TypeArguments, depth: usize) -> bool {
        const MAX_DEPTH: usize = 8;
        let (written, pattern) = (without_wildcard(written), without_wildcard(pattern));
        if pattern == UNKNOWN || depth > MAX_DEPTH {
            return pattern == UNKNOWN;
        }
        let (type_, not_null) = (pattern.trim_end_matches('?'), written.trim_end_matches('?'));
        let is_nullable = pattern.ends_with('?');
        if let Some((name, bound)) = parameters.iter().find(|(name, _)| name == type_) {
            if written == UNKNOWN {
                return true;
            }
            let value = if is_nullable { not_null } else { written };
            if let Some((_, known)) = found.iter().find(|(known, _)| known == name) {
                return known == value;
            }
            found.push((name.clone(), value.to_string()));
            return self.is_within(not_null, bound, parameters, found, depth);
        }
        if written == UNKNOWN || (written.ends_with('?') && !is_nullable) {
            return false;
        }
        let Some((name, patterns)) = name_and_arguments(type_) else {
            return type_ == not_null || self.owners(not_null).iter().any(|owner| owner.name == type_);
        };
        let all_fit = |written: &str, found: &mut TypeArguments| {
            let arguments = name_and_arguments(written).map(|(_, arguments)| arguments).unwrap_or_default();
            let mut argument = arguments.into_iter();
            patterns.iter().all(|pattern| self.fits(argument.next().unwrap_or(UNKNOWN), pattern, parameters, found, depth + 1))
        };
        if name_and_arguments(not_null).map_or(not_null, |(name, _)| name) == name {
            return all_fit(not_null, found);
        }
        self.owners(not_null).iter().find(|owner| owner.name == name).is_some_and(|owner| all_fit(&owner.written, found))
    }

    /// Whether `written` can stand for a type parameter with this `bound`, which
    /// may tell more of them: `T` in `C : Iterable<T>`. Of a type that is not
    /// known here, as the project's are not, that is assumed.
    fn is_within(&self, written: &str, bound: &str, parameters: &TypeArguments, found: &mut TypeArguments, depth: usize) -> bool {
        let name = name_and_arguments(bound).map_or(bound, |(name, _)| name).trim_end_matches('?');
        let owners = self.owners(written);
        if bound == ANY || owners.is_empty() || !name.contains('.') {
            return true;
        }
        let Some(owner) = owners.iter().find(|owner| owner.name == name) else { return false };
        // `LocalDate` is a `Comparable` of a type it extends: that is no
        // reason to turn it down.
        let mut told = found.clone();
        if self.fits(&owner.written, bound, parameters, &mut told, depth + 1) {
            *found = told;
        }
        true
    }

    /// The member `step` of `written`, or the functions that extend it.
    fn found(&self, written: &str, step: &MemberStep) -> Option<Found> {
        // A property is told as a function without parameters is.
        let found_among = |callees: &mut dyn Iterator<Item = Callee>| {
            Some(callees.collect::<Vec<_>>()).filter(|callees| !callees.is_empty()).map(Found::Functions)
        };
        let owners = self.owners(written);
        let of_owner = |owner: &Owner| match &owner.declared {
            Declared::ClassFile(found) => found_in(found, step, true).map(as_kotlin),
            Declared::Kotlin(class, arguments) => {
                let called = class.members.iter().filter(|member| is_called(member, step));
                found_among(&mut called.map(|member| callee(member, arguments))).or_else(|| {
                    let (_, seen) = SEEN_OF_JAVAS.iter().find(|(name, _)| *name == owner.name)?;
                    let java = self.of_java(owner)?;
                    let is_seen = |name: &str| seen.iter().any(|seen| kotlin_property(seen).as_deref() == Some(name));
                    let is_seen = seen.contains(&step.name.as_str()) || (step.arguments.is_none() && is_seen(&step.name));
                    is_seen.then(|| found_in(&java, step, true).map(as_kotlin))?
                })
            }
        };
        owners.iter().find_map(|owner| of_owner(owner).filter(|found| found.can_be(step, self))).or_else(|| {
            let found = self.extensions(&owners, |extension| is_called(&extension.callable, step));
            // Of overloads, those that extend the nearest type.
            let nearest = extended(found.first()?.0);
            let nearest = found.iter().take_while(|(extension, ..)| extended(extension) == nearest);
            found_among(&mut nearest.map(|(extension, arguments, _)| callee(&extension.callable, arguments)))
        })
    }
}

impl Types for KotlinView<'_> {
    fn with_supertypes(&self, written: &str) -> Vec<String> {
        self.owners(&in_kotlin(written)).iter().map(|owner| in_kotlin(&owner.written)).collect()
    }

    fn result_of_function(&self, written: &str) -> Option<String> {
        if is_kotlins_function(written) {
            return name_and_arguments(written)?.1.last().map(|result| result.to_string());
        }
        self.jvm.result_of_function(written).map(|result| in_kotlin(&result))
    }

    fn values_of_function(&self, written: &str) -> Option<Vec<String>> {
        if is_kotlins_function(written) {
            let (_, mut arguments) = name_and_arguments(written)?;
            arguments.pop();
            return Some(arguments.into_iter().filter(|value| !value.starts_with(THIS)).map(str::to_string).collect());
        }
        Some(self.jvm.values_of_function(written)?.iter().map(|value| in_kotlin(value)).collect())
    }

    fn receiver_of_function(&self, written: &str) -> Option<String> {
        let (_, arguments) = name_and_arguments(written).filter(|_| is_kotlins_function(written))?;
        arguments.first()?.strip_prefix(THIS).map(str::to_string)
    }
}

impl Owner<'_> {
    fn supertypes(&self) -> Vec<String> {
        match &self.declared {
            Declared::Kotlin(class, arguments) => {
                let mut supertypes: Vec<String> = class.supertypes.iter().map(|supertype| with_arguments(supertype, arguments)).collect();
                // The `iterator()` of a `MutableList` is a `MutableCollection`'s
                // before it is a `List`'s.
                supertypes.sort_by_key(|supertype| !supertype.starts_with("kotlin.collections.Mutable"));
                supertypes
            }
            Declared::ClassFile(found) => found.supertypes().iter().map(|supertype| in_kotlin(supertype)).collect(),
        }
    }
}

/// Whether `written` is the class of a Kotlin function's type.
fn is_kotlins_function(written: &str) -> bool {
    let name = written.split('<').next().unwrap_or(written);
    let is_of = |prefix: &str| name.strip_prefix(prefix).is_some_and(|count| count.parse::<u8>().is_ok());
    is_of("kotlin.Function") || is_of("kotlin.coroutines.SuspendFunction")
}

/// Of two functions that take as many values the nearest type's is listed.
fn add_new(listed: &mut Listed, member: TypeMember) {
    if !listed.has(&member) {
        listed.add(member);
    }
}

/// The type `extension` extends, without its arguments.
fn extended(extension: &Extension) -> &str {
    let receiver = extension.callable.receiver.as_deref().unwrap_or_default();
    receiver.split('<').next().unwrap_or_default().trim_end_matches('?')
}

/// `component1`, for `val (a, b) = pair` and not to be written.
fn is_component(name: &str) -> bool {
    name.strip_prefix("component").is_some_and(|number| number.parse::<u8>().is_ok())
}

/// A member's type, as the member of a value. `None` for one that gives none.
fn seen_outside(told: String) -> Option<(String, MemberView)> {
    let told = in_kotlin(&told);
    let told = told.trim_end_matches('?');
    (!matches!(told, "" | "void" | "kotlin.Unit")).then(|| (told.to_string(), MemberView::Outside))
}

/// What a class file declares, in Kotlin's names.
fn as_kotlin(found: Found) -> Found {
    let Found::Functions(callees) = found else { return found };
    let as_kotlin = |callee: Callee| {
        let MethodType { parameters, arguments, returns } = callee.type_;
        // What Java is given may be one that cannot be changed.
        let of_given = |argument: &String| {
            in_kotlin(argument).replace("kotlin.collections.Mutable", "kotlin.collections.").replace(".MutableEntry", ".Entry")
        };
        let type_ = MethodType {
            parameters: parameters.into_iter().map(|(name, bound)| (name, in_kotlin(&bound))).collect(),
            arguments: arguments.iter().map(of_given).collect(),
            returns: in_kotlin(&returns),
        };
        Callee { type_, ..callee }
    };
    Found::Functions(callees.into_iter().map(as_kotlin).collect())
}

/// `written` with the type parameters in it that `arguments` has replaced.
pub(crate) fn with_arguments(written: &str, arguments: &TypeArguments) -> String {
    let mut replaced = String::with_capacity(written.len());
    let mut rest = written;
    while let Some(c) = rest.chars().next() {
        let end = rest.find(|c: char| !(c.is_alphanumeric() || matches!(c, '_' | '.'))).unwrap_or(rest.len());
        let (word, after) = rest.split_at(end.max(c.len_utf8()));
        let argument = arguments.iter().find(|(name, _)| name == word).map(|(_, argument)| argument.as_str());
        replaced += argument.unwrap_or(word);
        // `T?` with `Order?` for `T`.
        rest = after.strip_prefix('?').filter(|_| argument.is_some_and(|argument| argument.ends_with('?'))).unwrap_or(after);
    }
    if replaced == UNKNOWN { ANY.to_string() } else { replaced }
}

/// `callable` as a list shows it, `arguments` in place of its type's
/// parameters.
pub(crate) fn member_of(callable: &Callable, arguments: &TypeArguments, is_common: bool) -> TypeMember {
    let shown = |written: &str| shown_in_kotlin(&with_arguments(written, arguments));
    let params = callable.arguments.iter().map(|argument| {
        let type_text = shown(&argument.type_);
        (if argument.is_variadic { type_text + "..." } else { type_text }, argument.name.clone())
    });
    TypeMember {
        name: callable.name.clone(),
        kind: if callable.is_function { MemberKind::Method } else { MemberKind::Field },
        type_text: shown(&callable.returns),
        params: params.collect(),
        read_only: callable.read_only,
        is_common,
    }
}

/// Whether `step` can be `callable`.
fn is_called(callable: &Callable, step: &MemberStep) -> bool {
    let Some(count) = step.arguments else {
        return !callable.is_function && callable.name == step.name;
    };
    let needed = callable.arguments.iter().filter(|argument| !argument.is_optional && !argument.is_variadic).count();
    let takes_any = callable.arguments.iter().any(|argument| argument.is_variadic);
    callable.is_function
        && callable.name == step.name
        && count >= needed
        && (takes_any || count <= callable.arguments.len())
}

/// `callable`, with `arguments` for the type parameters they name.
fn callee(callable: &Callable, arguments: &TypeArguments) -> Callee {
    let left = callable.parameters.iter().filter(|(name, _)| !arguments.iter().any(|(known, _)| known == name));
    let bound = |bound: &str| if bound == ANY { OBJECT.to_string() } else { with_arguments(bound, arguments) };
    let type_ = MethodType {
        parameters: left.map(|(name, of)| (name.clone(), bound(of))).collect(),
        arguments: callable.arguments.iter().map(|argument| with_arguments(&argument.type_, arguments)).collect(),
        returns: with_arguments(callable.returns.trim_end_matches('?'), arguments),
    };
    Callee { type_, variadic: callable.arguments.iter().position(|argument| argument.is_variadic) }
}

#[cfg(test)]
#[path = "kotlin_view_test.rs"]
mod kotlin_view_test;
