//! The JVM's library types, for completion without a language server: the
//! JDK's and those in the project's jars, read from their class files
//! (`class_file`) when asked for.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use fg_extension::{MemberKind, MemberStep, MemberView, TypeLibrary, TypeMember};

use crate::KOTLIN;
use crate::class_file::{
    self, ANNOTATION, ClassFile, ENUM, FINAL, INTERFACE, Member, PROTECTED, PUBLIC, STATIC, SYNTHETIC, VARARGS,
};
use crate::jar_index::JarIndex;
use crate::java_settings::{JavaSettings, jdk_major};
use crate::jimage::JImage;
use crate::library_types::{name_and_arguments, name_in_full, without_wildcard};
use crate::type_names::starts_with_a_capital;
use crate::type_signature::{
    MethodType, OBJECT, TypeArguments, class_signature, dotted, field_type, match_parameters, method_type,
    without_packages,
};

/// How many types a type's members are gathered from.
const MAX_SUPERTYPES: usize = 64;

/// The JDK's own classes.
enum Jdk {
    Image(JImage),
    /// `rt.jar` of a JDK 8, or `ct.sym` for a release before the JDK's.
    Jar(JarIndex),
    /// No JDK was found.
    Missing,
}

pub(crate) struct JvmLibrary {
    jdk: Jdk,
    jars: JarIndex,
    /// The classes asked for so far, by their files' names.
    known: Mutex<HashMap<String, Option<Arc<ClassFile>>>>,
}

/// A class with what its type parameters stand for.
#[derive(Clone)]
struct Type {
    class: Arc<ClassFile>,
    arguments: TypeArguments,
}

/// A method as it is with those.
struct Method<'a> {
    member: &'a Member,
    type_: MethodType,
}

impl JvmLibrary {
    /// The library types of the project at `project_root`, those of its
    /// dependencies in `classpath`. `None` when there would be none at all.
    pub fn open(project_root: &Path, classpath: &[PathBuf], jdk_homes: impl Fn() -> Vec<PathBuf>) -> Option<Self> {
        let settings = JavaSettings::load(project_root);
        let release = settings.level.or_else(|| crate::java_release::detect(project_root).map(|release| release.major));
        let homes: Vec<PathBuf> = match settings.jdk {
            Some(home) => vec![home],
            None => jdk_homes(),
        };
        let jdk = open_jdk(&homes, release);
        let jars = JarIndex::of_jars(classpath.iter().filter(|entry| entry.is_file()).cloned());
        if matches!(jdk, Jdk::Missing) && classpath.is_empty() {
            return None;
        }
        Some(Self { jdk, jars, known: Mutex::default() })
    }

    /// The class of `class_name`, `java/util/Map$Entry`.
    fn class(&self, class_name: &str) -> Option<Arc<ClassFile>> {
        let mut known = self.known.lock().ok()?;
        if let Some(class) = known.get(class_name) {
            return class.clone();
        }
        let in_jdk = match &self.jdk {
            Jdk::Image(image) => image.class(class_name),
            Jdk::Jar(jar) => jar.class(class_name),
            Jdk::Missing => None,
        };
        let class = in_jdk
            .or_else(|| self.jars.class(class_name))
            .and_then(|bytes| class_file::parse(&bytes))
            .filter(|class| class.name == class_name)
            .map(Arc::new);
        known.insert(class_name.to_string(), class.clone());
        class
    }

    /// The type `written` in full: `java.util.Map.Entry<Long, Order>`.
    fn find(&self, written: &str) -> Option<Type> {
        let (name, arguments) = name_and_arguments(written).unwrap_or((written.trim_end_matches('?'), Vec::new()));
        // Of the names a path may stand for, the one with the fewest types
        // around it: `a/B/C`, then `a/B$C`.
        let mut class_name = name.replace('.', "/");
        let class = loop {
            if let Some(class) = self.class(&class_name) {
                break class;
            }
            let (outer, _) = class_name.rsplit_once('/')?;
            if !outer.rsplit('/').next().is_some_and(starts_with_a_capital) {
                return None;
            }
            class_name.replace_range(outer.len()..outer.len() + 1, "$");
        };
        Some(type_with(class, arguments.into_iter().map(str::to_string).collect()))
    }

    /// `found`, then every type it extends or implements, the nearest first and
    /// `Object`, which an interface's values are too, last.
    fn with_supertypes(&self, found: Type) -> Vec<Type> {
        let mut seen = HashSet::from([found.class.name.clone()]);
        let mut all = Vec::new();
        let mut next = VecDeque::from([found]);
        while let Some(type_) = next.pop_front().filter(|_| all.len() < MAX_SUPERTYPES) {
            for supertype in type_.supertypes() {
                if supertype != OBJECT
                    && let Some(supertype) = self.find(&supertype)
                    && seen.insert(supertype.class.name.clone())
                {
                    next.push_back(supertype);
                }
            }
            all.push(type_);
        }
        if !is_object(&all[0]) {
            all.extend(self.find(OBJECT));
        }
        all
    }

    /// The type whose members Kotlin lists after `found`'s name: its companion,
    /// or the `object` it is.
    fn kotlin_object(&self, found: &Type) -> Option<Type> {
        let class = &found.class;
        let is_object = class.fields.iter().any(|field| {
            field.name == "INSTANCE" && field.access & STATIC != 0 && field.signature == format!("L{};", class.name)
        });
        if is_object {
            return Some(found.clone());
        }
        let companion = self.class(&format!("{}$Companion", class.name))?;
        Some(type_with(companion, Vec::new()))
    }
}

/// The first of `homes` that has the classes of `release`, else those of any
/// release: the first JDK of that release, then one after it that still knows
/// it.
fn open_jdk(homes: &[PathBuf], release: Option<u32>) -> Jdk {
    let own = |home: &PathBuf| {
        if let Some(image) = JImage::open(&home.join("lib").join("modules")) {
            return Some(Jdk::Image(image));
        }
        let jar = [home.join("jre").join("lib").join("rt.jar"), home.join("lib").join("rt.jar")];
        jar.into_iter().find(|jar| jar.is_file()).map(|jar| Jdk::Jar(JarIndex::of_jars([jar])))
    };
    let majors: Vec<(&PathBuf, u32)> = homes.iter().filter_map(|home| Some((home, jdk_major(home)?))).collect();
    let exact = majors.iter().filter(|(_, major)| Some(*major) == release).find_map(|(home, _)| own(home));
    let older = || {
        let release = release?;
        majors.iter().filter(|(_, major)| *major > release).find_map(|(home, _)| {
            let index = JarIndex::of_older_release(home.join("lib").join("ct.sym"), release);
            index.class("java/lang/Object").map(|_| Jdk::Jar(index))
        })
    };
    exact.or_else(older).or_else(|| majors.iter().find_map(|(home, _)| own(home))).unwrap_or(Jdk::Missing)
}

/// `class` with `arguments` for its type parameters. Without them each is its
/// bound.
fn type_with(class: Arc<ClassFile>, arguments: Vec<String>) -> Type {
    let parameters = class
        .signature
        .as_deref()
        .and_then(|signature| class_signature(signature, &Vec::new()))
        .map(|signature| signature.parameters)
        .unwrap_or_default();
    let has_all = arguments.len() == parameters.len();
    let mut arguments = arguments.into_iter();
    let arguments = parameters
        .into_iter()
        .map(|(name, bound)| {
            let argument = arguments.next().filter(|argument| has_all && argument != "?");
            (name, argument.unwrap_or(bound))
        })
        .collect();
    Type { class, arguments }
}

impl Type {
    fn supertypes(&self) -> Vec<String> {
        let signature = self.class.signature.as_deref().and_then(|signature| class_signature(signature, &self.arguments));
        signature.map_or_else(|| self.class.supertypes.iter().map(|name| dotted(name)).collect(), |found| found.supertypes)
    }

    fn is(&self, flag: u16) -> bool {
        self.class.access & flag != 0
    }

    fn methods(&self) -> impl Iterator<Item = Method<'_>> {
        self.class
            .methods
            .iter()
            .filter(|method| is_written(method))
            .filter_map(|member| Some(Method { member, type_: method_type(&member.signature, &self.arguments)? }))
    }
}

/// Whether source code can name `member`: constructors, bridges and Kotlin's
/// mangled names it cannot.
fn is_written(member: &Member) -> bool {
    member.access & SYNTHETIC == 0 && !member.name.contains(['<', '-', '$'])
}

/// Whether `view` shows a member with `access` that `owner`, the type itself or
/// one of its supertypes, declares.
fn is_seen(access: u16, owner: &Type, is_own: bool, view: MemberView) -> bool {
    let is_static = access & STATIC != 0;
    match view {
        MemberView::Outside => access & PUBLIC != 0 && !is_static,
        // An interface's static methods are not handed down.
        MemberView::Static => access & PUBLIC != 0 && is_static && (is_own || !owner.is(INTERFACE)),
        MemberView::Inside | MemberView::Inherited => {
            access & (PUBLIC | PROTECTED) != 0 && !(is_static && owner.is(INTERFACE))
        }
        MemberView::Overridable => access & (PUBLIC | PROTECTED) != 0 && access & (STATIC | FINAL) == 0,
    }
}

impl TypeLibrary for JvmLibrary {
    fn has_type(&self, type_name: &str) -> bool {
        self.find(type_name).is_some()
    }

    fn members(&self, language_id: &str, type_name: &str, view: MemberView) -> Option<Vec<TypeMember>> {
        let found = self.find(type_name)?;
        let is_kotlin = language_id == KOTLIN;
        let mut members = Vec::new();
        if view == MemberView::Static {
            if is_kotlin && let Some(object) = self.kotlin_object(&found) {
                members.extend(self.members_seen(object, MemberView::Outside, is_kotlin));
            }
            for (name, access) in found.class.nested.iter().filter(|(_, access)| access & PUBLIC != 0) {
                members.push(TypeMember {
                    name: name.clone(),
                    kind: MemberKind::Type,
                    type_text: type_keyword(*access).to_string(),
                    params: Vec::new(),
                    read_only: false,
                    is_common: false,
                });
            }
        }
        members.extend(self.members_seen(found, view, is_kotlin));
        Some(members)
    }

    fn member_type(&self, language_id: &str, type_name: &str, step: &MemberStep) -> Option<(String, MemberView)> {
        let found = self.find(type_name)?;
        let is_kotlin = language_id == KOTLIN;
        let nested = format!("{}${}", found.class.name, step.name);
        if step.arguments.is_none() && found.class.nested.iter().any(|(name, _)| *name == step.name) {
            return Some((dotted(&nested), MemberView::Static));
        }
        let object = if is_kotlin { self.kotlin_object(&found) } else { None };
        let types = [Some(found), object].into_iter().flatten().flat_map(|found| self.with_supertypes(found));
        let told = types.into_iter().find_map(|owner| told_by(&owner, step, is_kotlin))?;
        Some((told.filter(|told| told != "void")?, MemberView::Outside))
    }
}

impl JvmLibrary {
    /// The members of `found` and its supertypes as `view` shows them. Of those
    /// that would read the same in a list, and of a method and the ones it
    /// overrides, one is kept.
    fn members_seen(&self, found: Type, view: MemberView, is_kotlin: bool) -> Vec<TypeMember> {
        let mut members: Vec<TypeMember> = Vec::new();
        let mut signatures: HashSet<(String, Vec<String>)> = HashSet::new();
        let owners = self.with_supertypes(found);
        let everyones: Vec<(String, Vec<String>)> = owners
            .last()
            .filter(|object| is_object(object))
            .map(|object| object.methods().map(|method| (method.member.name.clone(), method.type_.arguments)).collect())
            .unwrap_or_default();
        for (at, owner) in owners.into_iter().enumerate() {
            if is_object(&owner) && (view == MemberView::Static || (is_kotlin && at > 0)) {
                continue;
            }
            for field in &owner.class.fields {
                if !is_written(field) || !is_seen(field.access, &owner, at == 0, view) {
                    continue;
                }
                let Some(type_text) = field_type(&field.signature, &owner.arguments) else { continue };
                if !members.iter().any(|known| known.kind == MemberKind::Field && known.name == field.name) {
                    members.push(TypeMember {
                        name: field.name.clone(),
                        kind: MemberKind::Field,
                        type_text: shown(&type_text, is_kotlin),
                        params: Vec::new(),
                        read_only: field.access & FINAL != 0,
                        is_common: false,
                    });
                }
            }
            for method in owner.methods() {
                let signature = (method.member.name.clone(), method.type_.arguments.clone());
                let is_common = everyones.contains(&signature);
                if !is_seen(method.member.access, &owner, at == 0, view) || !signatures.insert(signature) {
                    continue;
                }
                let member = TypeMember { is_common, ..listed(method, is_kotlin) };
                let alike = members.iter_mut().find(|known| {
                    (known.kind, &known.name, &known.type_text) == (member.kind, &member.name, &member.type_text)
                });
                match alike {
                    // The caret goes between the parentheses of either.
                    Some(known) if known.params.is_empty() => known.params = member.params,
                    Some(_) => {}
                    None => members.push(member),
                }
            }
        }
        members
    }
}

/// `method` as a list shows it. To Kotlin a getter is a property, and a
/// `suspend` function has no `Continuation`.
fn listed(method: Method, is_kotlin: bool) -> TypeMember {
    let mut name = method.member.name.clone();
    let MethodType { mut arguments, mut returns, .. } = method.type_;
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
    TypeMember {
        name,
        kind,
        type_text: shown(&returns, is_kotlin),
        params: arguments.iter().map(|argument| (shown(argument, is_kotlin), String::new())).collect(),
        read_only: kind == MemberKind::Field,
        is_common: false,
    }
}

fn is_object(owner: &Type) -> bool {
    owner.class.name == "java/lang/Object"
}

fn is_static(member: &Member) -> bool {
    member.access & STATIC != 0
}

/// What a `suspend` function with these `arguments` gives.
fn suspended(arguments: &[String]) -> Option<String> {
    let (name, result) = name_and_arguments(arguments.last()?)?;
    let result = without_wildcard(result.first()?);
    (name == "kotlin.coroutines.Continuation").then(|| result.to_string())
}

/// The property Kotlin sees in the getter `method`: `year` for `getYear`, and
/// `isEmpty` for itself.
fn kotlin_property(method: &str) -> Option<String> {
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

/// The type of the member `step` that `owner` itself declares: `None` when it
/// has none, `Some(None)` when it does not tell its type.
fn told_by(owner: &Type, step: &MemberStep, is_kotlin: bool) -> Option<Option<String>> {
    let Some(count) = step.arguments else {
        let field = owner.class.fields.iter().find(|field| field.name == step.name && is_written(field));
        if let Some(field) = field {
            return Some(field_type(&field.signature, &owner.arguments));
        }
        let getter = owner.methods().filter(|_| is_kotlin).find(|method| {
            method.type_.arguments.is_empty() && kotlin_property(&method.member.name).as_deref() == Some(&step.name)
        });
        return getter.map(|getter| Some(getter.type_.returns));
    };
    let mut told = None;
    for method in owner.methods().filter(|method| method.member.name == step.name) {
        let mut type_ = method.type_;
        if is_kotlin && let Some(result) = suspended(&type_.arguments) {
            type_.returns = result;
            type_.arguments.pop();
        }
        let is_variadic = method.member.access & VARARGS != 0;
        if type_.arguments.len() != count && !(is_variadic && count + 1 >= type_.arguments.len()) {
            continue;
        }
        let returns = returned(type_, step);
        match &told {
            None => told = Some(returns),
            // Overloads that differ: which one it is, the number of arguments
            // does not say.
            Some(other) if *other != returns => return Some(None),
            Some(_) => {}
        }
    }
    told
}

/// What a method of `type_` gives in `step`. Its own type parameters are known
/// by what the function it is given returns: `R` of `map` in
/// `orders.stream().map(Order::getCustomer)`.
fn returned(type_: MethodType, step: &MemberStep) -> Option<String> {
    let MethodType { parameters, arguments, returns } = type_;
    let parameters = &parameters;
    let mut found = Vec::new();
    if let Some(given) = &step.returns
        && let Some((_, of_function)) = arguments.last().and_then(|function| name_and_arguments(function))
        && let Some(result) = of_function.last()
    {
        match_parameters(result, name_in_full(given), parameters, &mut found);
    }
    if let Some((_, known)) = found.iter().find(|(name, _)| *name == returns) {
        return Some(known.clone());
    }
    if let Some((_, bound)) = parameters.iter().find(|(name, _)| *name == returns) {
        return Some(bound.clone()).filter(|bound| bound != OBJECT);
    }
    let Some((name, inside)) = name_and_arguments(&returns) else {
        return Some(returns);
    };
    let inside: Vec<String> = inside.into_iter().map(|argument| with_parameters(argument, parameters, &found)).collect();
    Some(format!("{name}<{}>", inside.join(", ")))
}

/// `written` with those of `parameters` in it replaced: by what was `found`,
/// else by `?`.
fn with_parameters(written: &str, parameters: &TypeArguments, found: &TypeArguments) -> String {
    let written = without_wildcard(written);
    if parameters.iter().any(|(name, _)| name == written) {
        return found.iter().find(|(name, _)| name == written).map_or("?".to_string(), |(_, known)| known.clone());
    }
    match name_and_arguments(written) {
        Some((name, inside)) => {
            let inside: Vec<String> = inside.into_iter().map(|argument| with_parameters(argument, parameters, found)).collect();
            format!("{name}<{}>", inside.join(", "))
        }
        None => written.to_string(),
    }
}

fn type_keyword(access: u16) -> &'static str {
    match access {
        _ if access & ANNOTATION != 0 => "@interface",
        _ if access & INTERFACE != 0 => "interface",
        _ if access & ENUM != 0 => "enum",
        _ => "class",
    }
}

/// `written` as a list shows it: without packages, and in Kotlin's own names.
fn shown(written: &str, is_kotlin: bool) -> String {
    let short = without_packages(written);
    if !is_kotlin {
        return short;
    }
    match short.as_str() {
        "void" => String::new(),
        "Object" => "Any".to_string(),
        "Integer" => "Int".to_string(),
        "Character" => "Char".to_string(),
        "boolean" | "byte" | "char" | "double" | "float" | "int" | "long" | "short" => {
            short[..1].to_uppercase() + &short[1..]
        }
        _ => short,
    }
}

#[cfg(test)]
#[path = "jvm_library_test.rs"]
mod jvm_library_test;
