//! The library's types as a Kotlin file sees them: those Kotlin has of its own
//! instead of the JDK's (`kotlin_names`), those of another library as Kotlin's
//! compiler tells them, and with every type the functions that extend it. Every
//! type here is written as Kotlin writes it, in full.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::rc::Rc;
use std::sync::Arc;

use fg_extension::{FreeMember, MemberKind, MemberStep, MemberView, StepKind, TakenLambda, TypeMember, Visibility, split_name};

use crate::call_types::{Callee, Types};
use crate::class_file::{PUBLIC, STATIC};
use crate::imported_functions::imports_function;
use crate::jvm_library::{Found, JvmLibrary, Listed, MAX_SUPERTYPES, Type, created, found_in, is_by_name, kotlin_property};
use crate::kotlin_library::{Declaration, KotlinLibrary};
use crate::kotlin_metadata::{ANY, Argument, Callable, Class, SUSPEND_FUNCTION};
use crate::kotlin_names::{in_kotlin, java_name, shown_in_kotlin};
use crate::lambda_names::names_of_values;
use crate::library_types::{CONSTRUCTOR, THIS, UNKNOWN, name_and_arguments, without_wildcard};
use crate::type_names::{starts_with_a_capital, type_path};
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
    /// With the same of the class that Kotlin's compiler made it from, if it
    /// did.
    ClassFile(Type, Option<(Arc<Class>, TypeArguments)>),
}

impl Owner<'_> {
    /// What Kotlin's compiler tells of it, and what its type parameters stand
    /// for.
    fn class(&self) -> Option<(&Class, &TypeArguments)> {
        match &self.declared {
            Declared::Kotlin(class, arguments) => Some((class, arguments)),
            Declared::ClassFile(_, class) => class.as_ref().map(|(class, arguments)| (&**class, arguments)),
        }
    }

    fn class_arguments(&self) -> &TypeArguments {
        const NONE: &TypeArguments = &Vec::new();
        self.class().map_or(NONE, |(_, arguments)| arguments)
    }

    /// Its members that extend another type.
    fn extensions(&self) -> impl Iterator<Item = &Callable> {
        self.class().into_iter().flat_map(|(class, _)| &class.extensions)
    }
}

impl<'a> KotlinView<'a> {
    pub fn new(jvm: &'a JvmLibrary, kotlin: &'a KotlinLibrary) -> Self {
        Self { jvm, kotlin, known: RefCell::default() }
    }

    /// `TypeLibrary::members`
    pub fn members(&self, asked: &str, view: MemberView) -> Option<Vec<TypeMember>> {
        let type_name = in_kotlin(asked);
        let owners = self.owners(&type_name);
        let first = owners.first()?;
        if !is_by_name(view) {
            return Some(self.listed(&type_name, view).members);
        }
        let mut members = Vec::new();
        let companions = self.companions(&owners, view);
        for companion in &companions {
            members.extend(self.listed(companion, MemberView::Outside).members);
        }
        let of_java = self.named_in_java(asked);
        if let Some(found) = of_java.as_ref().or(match &first.declared {
            Declared::ClassFile(found, _) => Some(found),
            Declared::Kotlin(..) => None,
        }) {
            members.extend(self.jvm.statics(found, view, true));
        }
        if view == MemberView::InheritedStatic {
            members.retain(|member| !companions.iter().any(|companion| companion.rsplit('.').next() == Some(&member.name)));
        }
        Some(members)
    }

    /// `TypeLibrary::overloads`
    pub fn overloads(&self, asked: &str, view: MemberView, name: &str) -> Vec<TypeMember> {
        let type_name = in_kotlin(asked);
        let owners = self.owners(&type_name);
        let Some(first) = owners.first() else { return Vec::new() };
        if is_by_name(view) || view == MemberView::Constructors {
            let companions = if is_by_name(view) { self.companions(&owners, view) } else { Vec::new() };
            let mut found: Vec<TypeMember> =
                companions.iter().flat_map(|companion| self.overloads(companion, MemberView::Outside, name)).collect();
            if let Declared::ClassFile(type_, _) = &first.declared {
                found.extend(self.jvm.overloads_of(type_, view, name, true));
            }
            if let Some(type_) = self.named_in_java(asked) {
                found.extend(self.jvm.overloads_of(&type_, view, name, true));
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
            match (&owner.declared, owner.kotlin(view)) {
                (Declared::ClassFile(type_, _), None) => self.jvm.with_names(type_).overloads(view, name, true).for_each(&mut add),
                (_, Some((class, arguments))) => {
                    class.members.iter().filter(|member| is_it(member)).for_each(|member| add(self.member_of(member, arguments, false)));
                    if SEEN_OF_JAVAS.iter().any(|(of, seen)| *of == owner.name && seen.contains(&name))
                        && let Some(java) = self.of_java(owner)
                    {
                        self.jvm.with_names(&java).overloads(MemberView::Outside, name, true).for_each(&mut add);
                    }
                }
                (Declared::Kotlin(..), None) => {}
            }
        }
        if view == MemberView::Outside {
            let is_wanted = |extension: &Declaration| !extension.is_deprecated && is_it(&extension.callable);
            for (extension, arguments, _) in self.extensions(&owners, |receiver| self.kotlin.extensions(receiver), is_wanted) {
                add(self.member_of(&extension.callable, &arguments, false));
            }
        }
        found
    }

    /// `TypeLibrary::member_type`
    pub fn member_type(&self, asked: &str, step: &MemberStep) -> Option<(String, MemberView)> {
        let type_name = in_kotlin(asked);
        let owners = self.owners(&type_name);
        let first = owners.first()?;
        if step.arguments.is_none() {
            let nested = format!("{}.{}", first.name, step.name);
            let is_nested = match &first.declared {
                Declared::Kotlin(..) => self.kotlin.class(&nested).is_some(),
                Declared::ClassFile(found, _) => found.has_nested(&step.name),
            };
            if is_nested {
                return Some((nested, MemberView::Static));
            }
        }
        seen_outside(self.found_in_any(asked, step)?.told(step, self)?)
    }

    /// The JDK's type of the name `asked`, one that Kotlin has its own instead
    /// of: `java.util.List.of(order)`.
    fn named_in_java(&self, asked: &str) -> Option<Type> {
        let is_other = in_kotlin(asked) != asked && !asked.starts_with("kotlin.");
        is_other.then(|| self.jvm.find(asked))?
    }

    /// `found_with_companion`, for a type that may be named as Java does.
    fn found_in_any(&self, asked: &str, step: &MemberStep) -> Option<Found> {
        let of_java = || found_in(&self.named_in_java(asked)?, step, true).map(as_kotlin);
        self.found_with_companion(&in_kotlin(asked), step).or_else(of_java)
    }

    /// `TypeLibrary::depends_on_arguments`
    pub fn depends_on_arguments(&self, type_name: &str, step: &MemberStep) -> bool {
        self.found_in_any(type_name, step).is_some_and(|found| found.depends_on_arguments(step))
    }

    /// `TypeLibrary::extending`
    pub fn extending(&self, type_name: &str, name: Option<&str>) -> Vec<FreeMember> {
        let owners = self.owners(&in_kotlin(type_name));
        let is_wanted = |extension: &Declaration| {
            !extension.is_deprecated && name.map_or(!is_component(&extension.callable.name), |name| extension.callable.name == name)
        };
        let found = self.extensions(&owners, |receiver| self.kotlin.imported_extensions(receiver), is_wanted).into_iter();
        let free = |(extension, arguments, is_common): (&Declaration, TypeArguments, bool)| FreeMember {
            member: self.member_of(&extension.callable, &arguments, is_common),
            extends: vec![extended(extension).to_string()],
            receiver: String::new(),
            type_parameters: Vec::new(),
            qualified_name: extension.qualified_name(),
            visibility: Visibility::Everywhere,
            holder: None,
        };
        found.map(free).collect()
    }

    /// `TypeLibrary::member_extensions`
    pub fn member_extensions(&self, declaring: &str, type_name: &str, name: Option<&str>) -> Vec<FreeMember> {
        let extended = self.owners(&in_kotlin(type_name));
        let declaring = self.owners(&in_kotlin(declaring));
        let mut found: Vec<FreeMember> = Vec::new();
        for owner in declaring.iter() {
            let is_wanted = |callable: &&Callable| name.is_none_or(|name| callable.name == name);
            for callable in owner.extensions().filter(is_wanted) {
                let Some(arguments) = self.extends_one_of(callable, owner, &extended) else { continue };
                found.push(FreeMember {
                    member: self.member_of(callable, &arguments, false),
                    extends: vec![without_arguments(callable.receiver.as_deref().unwrap_or_default()).to_string()],
                    receiver: String::new(),
                    type_parameters: Vec::new(),
                    qualified_name: format!("{}.{}", owner.written, callable.name),
                    visibility: Visibility::Everywhere,
                    holder: None,
                });
            }
        }
        found
    }

    /// What the type parameters in `callable`, of `owner`, stand for where it
    /// extends one of the types `extended`, `None` where it does not.
    fn extends_one_of(&self, callable: &Callable, owner: &Owner, extended: &[Owner]) -> Option<TypeArguments> {
        let of_owner = owner.class_arguments();
        let receiver = with_arguments(callable.receiver.as_deref()?, of_owner);
        extended.iter().find_map(|type_| {
            let mut arguments = Vec::new();
            let fits = self.fits(&type_.written, &receiver, &callable.parameters, &mut arguments, 0);
            fits.then(|| arguments.into_iter().chain(of_owner.iter().cloned()).collect())
        })
    }

    /// The functions `name` that a file calls on nothing, `imports` being the
    /// name of what it imports: those it names itself come first.
    pub fn functions(&self, imports: &str, name: &str) -> Vec<&'a Callable> {
        let is_imported = |function: &&Declaration| imports_function(imports, &function.package, name);
        let imported = self.kotlin.imported_functions(name).iter().filter(is_imported);
        imported.chain(self.kotlin.functions(name)).map(|function| &function.callable).collect()
    }

    /// The type of `step`, a call on nothing, in a file with `imports`:
    /// `listOf(order)`.
    pub fn function_type(&self, imports: &str, step: &MemberStep) -> Option<(String, MemberView)> {
        seen_outside(self.function(imports, step)?.told(step, self)?)
    }

    pub fn function_depends_on_arguments(&self, imports: &str, step: &MemberStep) -> bool {
        self.function(imports, step).is_some_and(|found| found.depends_on_arguments(step))
    }

    /// The functions `step` may be, among those that are called on nothing.
    /// One that extends any type takes that value first: `a to b` is `to(a, b)`,
    /// whatever `a` is.
    fn function(&self, imports: &str, step: &MemberStep) -> Option<Found> {
        let functions = self.functions(imports, &step.name).into_iter().filter(|function| is_called(function, step));
        let mut callees: Vec<Callee> = functions.map(|function| callee(function, &Vec::new())).collect();
        if callees.is_empty() {
            let of_any = self.kotlin.extensions("").iter().map(|extension| &extension.callable);
            callees.extend(of_any.filter(|callable| callable.name == step.name && callable.is_function).filter_map(|callable| {
                let mut callee = callee(callable, &Vec::new());
                callee.type_.arguments.insert(0, callable.receiver.clone()?);
                callee.names.insert(0, String::new());
                (step.arguments == Some(callee.type_.arguments.len())).then_some(callee)
            }));
        }
        (!callees.is_empty()).then_some(Found::Functions(callees))
    }

    /// The member `step` of `written`, or of its companion, or the function of
    /// that name in full that extends it.
    fn found_with_companion(&self, written: &str, step: &MemberStep) -> Option<Found> {
        if let (package, name) = split_name(&step.name)
            && !package.is_empty()
        {
            let step = MemberStep { name: name.to_string(), ..step.clone() };
            if starts_with_a_capital(&type_path(without_arguments(package))) {
                let (owner, extended) = (self.owner(package)?, self.owners(written));
                let called = owner.extensions().filter(|callable| is_called(callable, &step));
                let callees = called.filter_map(|callable| Some(callee(callable, &self.extends_one_of(callable, &owner, &extended)?)));
                return found_among(callees);
            }
            let is_wanted = |extension: &Declaration| *extension.package == *package && is_called(&extension.callable, &step);
            let extensions = self.extensions(&self.owners(written), |receiver| self.kotlin.imported_extensions(receiver), is_wanted);
            return of_nearest(extensions).filter(|found| found.can_be(&step, self));
        }
        if step.kind == StepKind::Creation || step.name == CONSTRUCTOR {
            let owner = self.owner(written)?;
            if let Some((class, _)) = owner.class().filter(|(class, _)| !class.constructors.is_empty()) {
                let is_wanted = step.name == CONSTRUCTOR || !class.parameters.is_empty();
                let callees = class.constructors.iter().filter(|constructor| is_wanted && is_created(constructor, step));
                let callees: Vec<Callee> = callees.map(|constructor| callee(constructor, &Vec::new())).collect();
                return (!callees.is_empty()).then_some(Found::Functions(callees));
            }
            return created(&self.jvm.find(java_name(written).unwrap_or(written))?, step).map(as_kotlin);
        }
        self.found(written, step).or_else(|| self.found(&self.companion(self.owners(written).first()?)?, step))
    }

    /// Those whose members `view` shows of the first of `owners`: a subtype has
    /// what the companions of the classes above it have, those of interfaces
    /// left out.
    fn companions(&self, owners: &[Owner], view: MemberView) -> Vec<String> {
        if view != MemberView::InheritedStatic {
            return owners.first().and_then(|first| self.companion(first)).into_iter().collect();
        }
        let is_interface = |owner: &&Owner| matches!(&owner.declared, Declared::ClassFile(found, _) if found.is_interface());
        owners.iter().filter(|owner| !is_interface(owner)).filter_map(|owner| self.companion(owner)).collect()
    }

    /// The type whose members come after `owner`'s name: its companion, or the
    /// `object` it is.
    fn companion(&self, owner: &Owner) -> Option<String> {
        match &owner.declared {
            Declared::Kotlin(class, _) => Some(format!("{}.Companion", class.name)).filter(|name| self.kotlin.class(name).is_some()),
            Declared::ClassFile(found, _) => Some(dotted(&self.jvm.kotlin_object(found)?.class.name)),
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
            let class = self.jvm.kotlin_class(&found.class).map(|class| {
                let arguments = standing_for(&class.parameters, &arguments);
                (class, arguments)
            });
            return Some(Owner { name: dotted(&found.class.name), written: written.to_string(), declared: Declared::ClassFile(found, class) });
        };
        let arguments = standing_for(&class.parameters, &arguments);
        Some(Owner { name: name.to_string(), written: written.to_string(), declared: Declared::Kotlin(class, arguments) })
    }

    /// The JDK's type that `owner`, one of Kotlin's own, is when it runs.
    fn of_java(&self, owner: &Owner) -> Option<Type> {
        let Declared::Kotlin(class, arguments) = &owner.declared else { return None };
        let arguments: Vec<&str> = arguments.iter().map(|(_, argument)| argument.as_str()).collect();
        let name = java_name(&class.name)?;
        self.jvm.find(&if arguments.is_empty() { name.to_string() } else { format!("{name}<{}>", arguments.join(", ")) })
    }

    /// `callable` as a list shows it, `arguments` in place of its type's
    /// parameters.
    pub(crate) fn member_of(&self, callable: &Callable, arguments: &TypeArguments, is_common: bool) -> TypeMember {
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
            lambda: self.taken_lambda(&callable.arguments, arguments),
        }
    }

    /// The function that has to be given for the last of `arguments`:
    /// `launch { }`. `known` is what stands for the type parameters in them.
    fn taken_lambda(&self, arguments: &[Argument], known: &TypeArguments) -> Option<TakenLambda> {
        let (last, others) = arguments.split_last()?;
        let type_ = last.type_.trim_end_matches('?');
        if last.is_optional || last.is_variadic {
            return None;
        }
        let shown = |written: &str| shown_in_kotlin(&with_arguments(written, known));
        let types: Vec<String> = if is_kotlins_function(type_) {
            values_of_kotlins(type_)?.into_iter().map(shown).collect()
        } else {
            // A type parameter, or one of Kotlin's own, is no interface.
            let is_other = type_.contains('.') && !type_.starts_with("kotlin.");
            self.jvm.values_of_interface(type_).filter(|_| is_other)?.iter().map(|value| shown(value)).collect()
        };
        let types: Vec<&str> = types.iter().map(String::as_str).collect();
        let written: Vec<&str> = last.names.iter().map(String::as_str).collect();
        let after_others = !others.iter().all(|argument| argument.is_optional || argument.is_variadic);
        Some(TakenLambda { names: names_of_values(&written, &types), after_others, told_by: String::new() })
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
            match (&owner.declared, owner.kotlin(view)) {
                (Declared::ClassFile(found, _), None) => {
                    listed.add_fields(found, at == 0, view, true);
                    listed.add_methods(self.jvm, found, at == 0, view, true, |method| {
                        !renamed.contains(&(method.member.name.clone(), method.type_.arguments.len()))
                    });
                }
                (_, Some((class, arguments))) => {
                    for member in class.members.iter().filter(|member| !is_component(&member.name)) {
                        add_new(&mut listed, self.member_of(member, arguments, owner.name == KOTLIN_ANY));
                    }
                    let seen = SEEN_OF_JAVAS.iter().find(|(name, _)| *name == owner.name).map_or(&[][..], |(_, seen)| *seen);
                    if !seen.is_empty()
                        && let Some(java) = self.of_java(owner)
                    {
                        let known = listed.members.len();
                        listed.add_methods(self.jvm, &java, false, MemberView::Outside, true, |method| seen.contains(&method.member.name.as_str()));
                        for member in &mut listed.members[known..] {
                            let gives_a_value = !matches!(member.type_text.as_str(), "" | "Boolean");
                            if gives_a_value && MAY_GIVE_NULL.contains(&member.name.as_str()) {
                                member.type_text.push('?');
                            }
                        }
                    }
                }
                (Declared::Kotlin(..), None) => {}
            }
        }
        // `toString` of `String` too.
        let any = self.kotlin.class(KOTLIN_ANY);
        let everyones = |member: &TypeMember| {
            any.is_some_and(|any| any.members.iter().any(|of_any| of_any.name == member.name && of_any.arguments.len() == member.params.len()))
        };
        listed.members.iter_mut().for_each(|member| member.is_common |= everyones(member));
        if view == MemberView::Outside {
            let is_wanted = |extension: &Declaration| !extension.is_deprecated && !is_component(&extension.callable.name);
            for (extension, found, is_common) in self.extensions(&owners, |receiver| self.kotlin.extensions(receiver), is_wanted) {
                // `also` of `Any` gives `T`: the project's types are asked for
                // by that name, and it is not one they give back.
                let is_any = owners.len() == 1 && owners[0].name == KOTLIN_ANY;
                let found = if is_any { Vec::new() } else { found };
                add_new(&mut listed, self.member_of(&extension.callable, &found, is_common));
            }
        }
        listed
    }

    /// Those `extending` one of `owners`, asked for by its name, with what their
    /// type parameters stand for as far as `owners` tell, and whether every type
    /// has them. The nearest type's come first.
    fn extensions(
        &self,
        owners: &[Owner],
        extending: impl Fn(&str) -> &'a [Declaration],
        is_wanted: impl Fn(&Declaration) -> bool,
    ) -> Vec<(&'a Declaration, TypeArguments, bool)> {
        let mut found = Vec::new();
        let of_any = owners.first().map(|first| (first, "")).into_iter();
        for (owner, receiver) in owners.iter().map(|owner| (owner, owner.name.as_str())).chain(of_any) {
            for extension in extending(receiver).iter().filter(|extension| is_wanted(extension)) {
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
        let owners = self.owners(written);
        let of_class = |class: &Class, arguments: &TypeArguments| {
            let called = class.members.iter().filter(|member| is_called(member, step));
            found_among(called.map(|member| callee(member, arguments)))
        };
        let of_owner = |owner: &Owner| match &owner.declared {
            Declared::ClassFile(found, class) => {
                let of_kotlin = class.as_ref().and_then(|(class, arguments)| of_class(class, arguments));
                of_kotlin.or_else(|| found_in(found, step, true).map(as_kotlin))
            }
            Declared::Kotlin(class, arguments) => {
                of_class(class, arguments).or_else(|| {
                    let (_, seen) = SEEN_OF_JAVAS.iter().find(|(name, _)| *name == owner.name)?;
                    let java = self.of_java(owner)?;
                    let is_seen = |name: &str| seen.iter().any(|seen| kotlin_property(seen).as_deref() == Some(name));
                    let is_seen = seen.contains(&step.name.as_str()) || (step.arguments.is_none() && is_seen(&step.name));
                    is_seen.then(|| found_in(&java, step, true).map(as_kotlin))?
                })
            }
        };
        owners.iter().find_map(|owner| of_owner(owner).filter(|found| found.can_be(step, self))).or_else(|| {
            let is_wanted = |extension: &Declaration| is_called(&extension.callable, step);
            of_nearest(self.extensions(&owners, |receiver| self.kotlin.extensions(receiver), is_wanted))
        })
    }
}

/// What a call may be of. A property is told as a function without parameters
/// is.
fn found_among(callees: impl Iterator<Item = Callee>) -> Option<Found> {
    Some(callees.collect::<Vec<_>>()).filter(|callees| !callees.is_empty()).map(Found::Functions)
}

/// Of overloads, those that extend the nearest type.
fn of_nearest(found: Vec<(&Declaration, TypeArguments, bool)>) -> Option<Found> {
    let nearest = extended(found.first()?.0);
    let nearest = found.iter().take_while(|(extension, ..)| extended(extension) == nearest);
    found_among(nearest.map(|(extension, arguments, _)| callee(&extension.callable, arguments)))
}

/// What each of a class's `parameters` stands for in one written with
/// `arguments`: its bound when these are not all of them.
fn standing_for(parameters: &TypeArguments, arguments: &[&str]) -> TypeArguments {
    let has_all = arguments.len() == parameters.len();
    let unknown: TypeArguments = parameters.iter().map(|(name, _)| (name.clone(), UNKNOWN.to_string())).collect();
    let bound = |bound: &str| if bound == ANY { UNKNOWN.to_string() } else { with_arguments(bound, &unknown) };
    let argument = |(at, (name, of)): (usize, &(String, String))| {
        (name.clone(), if has_all { without_wildcard(arguments[at]).to_string() } else { bound(of) })
    };
    parameters.iter().enumerate().map(argument).collect()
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
            return Some(values_of_kotlins(written)?.into_iter().map(str::to_string).collect());
        }
        Some(self.jvm.values_of_function(written)?.iter().map(|value| in_kotlin(value)).collect())
    }

    fn receiver_of_function(&self, written: &str) -> Option<String> {
        let (_, arguments) = name_and_arguments(written).filter(|_| is_kotlins_function(written))?;
        arguments.first()?.strip_prefix(THIS).map(str::to_string)
    }
}

impl Owner<'_> {
    /// What Kotlin itself tells of its members as `view` shows them. Only of
    /// the public ones: a type that extends it goes by the class file.
    fn kotlin(&self, view: MemberView) -> Option<(&Class, &TypeArguments)> {
        match &self.declared {
            Declared::Kotlin(class, arguments) => Some((class, arguments)),
            Declared::ClassFile(_, class) => class.as_ref().filter(|_| view == MemberView::Outside).map(|(class, arguments)| (&**class, arguments)),
        }
    }

    fn supertypes(&self) -> Vec<String> {
        let kotlin = match &self.declared {
            Declared::Kotlin(class, arguments) => Ok((*class, arguments)),
            Declared::ClassFile(_, Some((class, arguments))) => Ok((&**class, arguments)),
            Declared::ClassFile(found, None) => Err(found),
        };
        match kotlin {
            Ok((class, arguments)) => {
                let mut supertypes: Vec<String> = class.supertypes.iter().map(|supertype| with_arguments(supertype, arguments)).collect();
                // The `iterator()` of a `MutableList` is a `MutableCollection`'s
                // before it is a `List`'s.
                supertypes.sort_by_key(|supertype| !supertype.starts_with("kotlin.collections.Mutable"));
                supertypes
            }
            Err(found) => found.supertypes().iter().map(|supertype| in_kotlin(supertype)).collect(),
        }
    }
}

/// Whether `written` is the class of a Kotlin function's type.
fn is_kotlins_function(written: &str) -> bool {
    let name = written.split('<').next().unwrap_or(written);
    let is_of = |prefix: &str| name.strip_prefix(prefix).is_some_and(|count| count.parse::<u8>().is_ok());
    is_of("kotlin.Function") || is_of(SUSPEND_FUNCTION)
}

/// Of two functions that take as many values the nearest type's is listed.
fn add_new(listed: &mut Listed, member: TypeMember) {
    if !listed.has(&member) {
        listed.add(member);
    }
}

/// The type `extension` extends, without its arguments.
fn extended(extension: &Declaration) -> &str {
    without_arguments(extension.callable.receiver.as_deref().unwrap_or_default())
}

fn without_arguments(written: &str) -> &str {
    written.split('<').next().unwrap_or_default().trim_end_matches('?')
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

/// The types of the values given to a function of the type `written`, one of
/// Kotlin's. What is `this` in it is none of them.
fn values_of_kotlins(written: &str) -> Option<Vec<&str>> {
    let (_, mut arguments) = name_and_arguments(written)?;
    arguments.pop();
    arguments.retain(|value| !value.starts_with(THIS));
    Some(arguments)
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

/// Whether `step` can be a call of `constructor`.
fn is_created(constructor: &Callable, step: &MemberStep) -> bool {
    is_called(constructor, &MemberStep { name: String::new(), ..step.clone() })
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
    Callee {
        type_,
        variadic: callable.arguments.iter().position(|argument| argument.is_variadic),
        names: callable.arguments.iter().map(|argument| argument.name.clone()).collect(),
    }
}

#[cfg(test)]
#[path = "kotlin_view_test.rs"]
mod kotlin_view_test;
