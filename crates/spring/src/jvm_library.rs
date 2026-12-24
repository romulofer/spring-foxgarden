//! The JVM's library types, for completion without a language server: the
//! JDK's and those in the project's jars, read from their class files
//! (`class_file`) when asked for.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use fg_extension::{FreeMember, LambdaParameter, NameMatch, MemberKind, MemberStep, MemberView, StepKind, TakenLambda, TypeLibrary, TypeMember, Visibility, match_name, split_name};

use crate::KOTLIN;
use crate::call_types::{self, Callee, Types, boxed};
use crate::class_file::{
    self, ABSTRACT, ANNOTATION, ClassFile, ENUM, FINAL, INTERFACE, Member, PROTECTED, PUBLIC, STATIC, SYNTHETIC, VARARGS,
};
use crate::class_names::ClassNames;
use crate::declared_types::type_named;
use crate::jar_index::JarIndex;
use crate::java_settings::{JavaSettings, jdk_major};
use crate::java_sources::with_names;
use crate::jimage::JImage;
use crate::kotlin_library::{self, Declaration, KotlinLibrary};
use crate::kotlin_metadata::Class;
use crate::kotlin_names::{in_java, in_kotlin, shown_in_kotlin};
use crate::imported_functions::imported_from;
use crate::lambda_names::names_of_values;
use crate::library_types::{CONSTRUCTOR, UNKNOWN, is_kotlins_own, name_and_arguments, without_wildcard};
use crate::type_names::starts_with_a_capital;
use crate::type_signature::{
    MethodType, OBJECT, TypeArguments, class_signature, dotted, field_type, method_type, without_packages,
};

/// How many functions that have to be imported `names` tells, which leaves
/// room for the types.
const MAX_IMPORTED_NAMES: usize = 10;

/// How many static methods `names` tells, after everything else.
const MAX_STATICS: usize = 15;

/// The classes of the JDK that are there for their static methods, which a Java
/// file writes after the class's name.
const UTILITIES: &[&str] = &[
    "java.lang.Math", "java.lang.Thread", "java.nio.file.Files", "java.time.temporal.ChronoUnit", "java.util.Arrays",
    "java.util.Collections", "java.util.Comparator", "java.util.Objects", "java.util.concurrent.CompletableFuture",
    "java.util.concurrent.Executors", "java.util.stream.Collectors", "java.util.stream.IntStream", "java.util.stream.StreamSupport",
];

/// How many types a type's members are gathered from.
pub(crate) const MAX_SUPERTYPES: usize = 64;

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
    /// `None` for a project without Kotlin's standard library.
    kotlin: Option<KotlinLibrary>,
    /// The classes asked for so far, by their files' names.
    known: Mutex<HashMap<String, Option<Arc<ClassFile>>>>,
    /// The JDK's sources, `None` where no JDK has them.
    sources: Option<JarIndex>,
    /// Those of the JDK's classes that were listed so far, with the names of the
    /// parameters.
    named: Mutex<HashMap<String, Arc<ClassFile>>>,
    names: ClassNames,
    /// The static methods of `UTILITIES`, and those of the test libraries that
    /// are written alone.
    statics: OnceLock<Vec<FreeMember>>,
    /// Whether each class asked about can be used from any package.
    public: Mutex<HashMap<String, bool>>,
}

/// A class with what its type parameters stand for.
#[derive(Clone)]
pub(crate) struct Type {
    pub class: Arc<ClassFile>,
    arguments: TypeArguments,
}

/// A method as it is with those.
pub(crate) struct Method<'a> {
    pub member: &'a Member,
    pub type_: MethodType,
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
        let mut jdk = open_jdk(&homes, release);
        let mut jars = JarIndex::of_jars(classpath.iter().filter(|entry| entry.is_file()).cloned());
        if matches!(jdk, Jdk::Missing) && classpath.is_empty() {
            return None;
        }
        let kotlin = KotlinLibrary::open(classpath, &jars);
        let of_jdk = match &mut jdk {
            Jdk::Image(image) => image.names(),
            Jdk::Jar(jar) => jar.take_names(),
            Jdk::Missing => Vec::new(),
        };
        let names = ClassNames::new(of_jdk, jars.take_names(), jars.take_packages());
        // Another release calls its parameters the same.
        let src_zips = homes.iter().flat_map(|home| [home.join("lib").join("src.zip"), home.join("src.zip")]);
        let sources = src_zips.filter(|zip| zip.is_file()).map(JarIndex::of_jdk_sources).find(|sources| !sources.is_empty());
        let (known, named, public) = (Mutex::default(), Mutex::default(), Mutex::default());
        let library = Self { jdk, jars, kotlin, known, sources, named, names, statics: OnceLock::new(), public };
        // Now, on a thread of its own, rather than at the first letter typed.
        library.static_methods();
        Some(library)
    }

    /// `type_` with the names of its methods' parameters, where only the JDK's
    /// sources tell them.
    pub(crate) fn with_names(&self, type_: &Type) -> Type {
        let name = &type_.class.name;
        let sources = self.sources.as_ref().filter(|_| name.starts_with("java/") || name.starts_with("javax/"));
        let Some((sources, mut named)) = sources.zip(self.named.lock().ok()) else { return type_.clone() };
        let class = named.entry(name.clone()).or_insert_with(|| {
            let source = sources.class(name.split('$').next().unwrap_or(name));
            source.map_or_else(|| type_.class.clone(), |source| Arc::new(with_names(&type_.class, &String::from_utf8_lossy(&source))))
        });
        Type { class: class.clone(), arguments: type_.arguments.clone() }
    }

    /// The class of `class_name`, `java/util/Map$Entry`.
    fn class(&self, class_name: &str) -> Option<Arc<ClassFile>> {
        let mut known = self.known.lock().ok()?;
        if let Some(class) = known.get(class_name) {
            return class.clone();
        }
        let class = self
            .class_bytes(class_name)
            .and_then(|bytes| class_file::parse(&bytes))
            .filter(|class| class.name == class_name)
            .map(Arc::new);
        known.insert(class_name.to_string(), class.clone());
        class
    }

    fn class_bytes(&self, class_name: &str) -> Option<Vec<u8>> {
        let in_jdk = match &self.jdk {
            Jdk::Image(image) => image.class(class_name),
            Jdk::Jar(jar) => jar.class(class_name),
            Jdk::Missing => None,
        };
        in_jdk.or_else(|| self.jars.class(class_name))
    }

    /// What Kotlin's compiler tells of `class`, when it made that.
    pub(crate) fn kotlin_class(&self, class: &ClassFile) -> Option<Arc<Class>> {
        let kotlin = self.kotlin.as_ref().filter(|_| class.is_kotlins)?;
        kotlin.class_of_file(&class.name, || self.class_bytes(&class.name))
    }

    fn static_methods(&self) -> &[FreeMember] {
        self.statics.get_or_init(|| {
            let alone = crate::FAVORITE_STATIC_MEMBERS.iter().filter_map(|favorite| favorite.strip_suffix(".*"));
            let classes = UTILITIES.iter().map(|class| (*class, true)).chain(alone.map(|class| (class, false)));
            let mut all: Vec<FreeMember> = Vec::new();
            for (class, has_holder) in classes {
                let Some(found) = self.find(class) else { continue };
                let mut of_class: Vec<FreeMember> = Vec::new();
                let methods = found.methods_that(|method| method.access & (PUBLIC | STATIC) == PUBLIC | STATIC);
                for method in methods {
                    let member = TypeMember { is_common: true, ..listed(with_repeated(method), false) };
                    match of_class.iter_mut().find(|known| known.member.name == member.name) {
                        // Of several, one that is called with something.
                        Some(known) if known.member.params.is_empty() => known.member = member,
                        Some(_) => {}
                        None => {
                            let named = type_named(format!("{class}.{}", member.name), Visibility::Everywhere);
                            of_class.push(FreeMember { member, holder: has_holder.then(|| class.to_string()), ..named });
                        }
                    }
                }
                all.extend(of_class);
            }
            all
        })
    }

    fn is_public(&self, class_name: &str) -> bool {
        let Ok(mut known) = self.public.lock() else { return false };
        if let Some(is_public) = known.get(class_name) {
            return *is_public;
        }
        let access = self.class_bytes(class_name).and_then(|bytes| class_file::access(&bytes));
        let is_public = access.is_some_and(|access| access & PUBLIC != 0 && access & SYNTHETIC == 0);
        known.insert(class_name.to_string(), is_public);
        is_public
    }

    /// What Kotlin's library has in place of a class file's types, and the
    /// functions of the libraries, as `TypeLibrary::names` tells them: at most
    /// `limit`, those every file has first.
    fn kotlin_names(&self, typed: &str, limit: usize) -> Vec<FreeMember> {
        let Some(kotlin) = &self.kotlin else { return Vec::new() };
        let (types, functions) = kotlin.fitting(typed);
        let view = kotlin.view(self);
        let is_everywhere = |name: &str| kotlin_library::PACKAGES.contains(&split_name(name).0);
        // Of several, one that is called with something.
        let shown = |functions: &[&Declaration]| {
            let function = functions.iter().find(|function| !function.callable.arguments.is_empty()).or(functions.first())?;
            let member = view.member_of(&function.callable, &Vec::new(), false);
            Some(FreeMember { member, extends: Vec::new(), receiver: String::new(), type_parameters: Vec::new(), qualified_name: function.qualified_name(), visibility: Visibility::Everywhere, holder: None })
        };
        let functions = functions.into_iter().flat_map(|functions| {
            let mut functions: Vec<&Declaration> = functions.iter().filter(|function| !function.is_deprecated).collect();
            functions.sort_by(|a, b| a.package.cmp(&b.package));
            functions.chunk_by(|a, b| a.package == b.package).filter_map(shown).collect::<Vec<_>>()
        });
        let types = types.into_iter().map(|name| type_named(name.to_string(), Visibility::Everywhere));
        let mut names: Vec<FreeMember> = types.chain(functions).collect();
        names.sort_by(|a, b| {
            let key = |free: &FreeMember| (!is_everywhere(&free.qualified_name), match_name(&free.member.name, typed), free.member.name.len());
            key(a).cmp(&key(b)).then_with(|| a.qualified_name.cmp(&b.qualified_name))
        });
        let mut imported = 0;
        names.retain(|free| {
            imported += usize::from(!is_everywhere(&free.qualified_name));
            imported <= MAX_IMPORTED_NAMES
        });
        // `MutableStateFlow(0)` reads like the type it makes, which is told of
        // by itself.
        let has_type = |free: &FreeMember| {
            free.member.kind == MemberKind::Method
                && starts_with_a_capital(&free.member.name)
                && self.class_bytes(&free.qualified_name.replace('.', "/")).is_some()
        };
        names.retain(|free| !has_type(free));
        names.truncate(limit);
        names
    }

    /// The type `written` in full: `java.util.Map.Entry<Long, Order>`.
    pub(crate) fn find(&self, written: &str) -> Option<Type> {
        let (name, arguments) = name_and_arguments(written).unwrap_or((written.trim_end_matches('?'), Vec::new()));
        Some(type_with(self.class_named(name)?, arguments.into_iter().map(str::to_string).collect()))
    }

    /// The class of `java.util.Map.Entry`: of those the path may stand for, the
    /// one with the fewest types around it, `a/B/C`, then `a/B$C`.
    fn class_named(&self, name: &str) -> Option<Arc<ClassFile>> {
        let mut class_name = name.replace('.', "/");
        loop {
            if let Some(class) = self.class(&class_name) {
                return Some(class);
            }
            let (outer, _) = class_name.rsplit_once('/')?;
            if !outer.rsplit('/').next().is_some_and(starts_with_a_capital) {
                return None;
            }
            class_name.replace_range(outer.len()..outer.len() + 1, "$");
        }
    }

    /// The function Kotlin writes after a call of a method that takes
    /// `arguments`: `csrf { }` for `csrf(Customizer<CsrfConfigurer>)`.
    fn taken_lambda(&self, arguments: &[String]) -> Option<TakenLambda> {
        let (last, others) = arguments.split_last()?;
        let name = last.split('<').next().unwrap_or(last);
        let values = if name.starts_with("kotlin.jvm.functions.Function") {
            let (_, given) = name_and_arguments(last).unwrap_or_default();
            given.iter().rev().skip(1).rev().map(|value| value.to_string()).collect()
        } else {
            self.values_of_interface(last)?
        };
        let values: Vec<String> = values.iter().map(|value| shown_in_kotlin(value)).collect();
        let types: Vec<&str> = values.iter().map(String::as_str).collect();
        Some(TakenLambda { names: names_of_values(&[], &types), after_others: !others.is_empty(), told_by: String::new() })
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
    pub(crate) fn kotlin_object(&self, found: &Type) -> Option<Type> {
        let class = &found.class;
        let holds = |name: &str, type_name: &str| {
            class.fields.iter().any(|field| {
                field.name == name && field.access & STATIC != 0 && field.signature == format!("L{type_name};")
            })
        };
        if holds("INSTANCE", &class.name) {
            return Some(found.clone());
        }
        // The class has it in a field of the companion's own name.
        let named = || class.fields.iter().map(|field| (&field.name, format!("{}${}", class.name, field.name)));
        let named = named().filter(|_| class.is_kotlins).find(|(name, type_name)| holds(name, type_name));
        let companion = named.map_or_else(|| format!("{}$Companion", class.name), |(_, type_name)| type_name);
        Some(type_with(self.class(&companion)?, Vec::new()))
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
    fn written(&self) -> String {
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

    fn overloads_as(&self, is_own: bool, view: MemberView, name: &str, is_kotlin: bool) -> impl Iterator<Item = TypeMember> {
        let methods = self.methods_that(move |method| method.name == name && is_seen(method.access, true, self, is_own, view));
        methods.map(move |method| listed(with_repeated(method), is_kotlin)).filter(|member| member.kind == MemberKind::Method)
    }

    /// What creates a value of it: of an abstract class, for a subclass to
    /// call.
    fn constructors(&self, is_kotlin: bool) -> Vec<TypeMember> {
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

    fn is(&self, flag: u16) -> bool {
        self.class.access & flag != 0
    }

    pub fn methods(&self) -> impl Iterator<Item = Method<'_>> {
        self.methods_that(|_| true)
    }

    /// Those that `is_wanted`: reading what a method takes and gives costs far
    /// more than its name.
    fn methods_that(&self, is_wanted: impl Fn(&Member) -> bool) -> impl Iterator<Item = Method<'_>> {
        self.class
            .methods
            .iter()
            .filter(move |method| is_written(method) && is_wanted(method))
            .filter_map(|member| Some(Method { member, type_: method_type(&member.signature, &self.arguments)? }))
    }
}

/// Whether an interface leaves `method` to be implemented. `Comparator`
/// declares `equals` again.
fn is_open(method: &Member) -> bool {
    method.access & ABSTRACT != 0 && !matches!(method.name.as_str(), "equals" | "hashCode" | "toString")
}

/// Whether source code can name `member`: constructors, bridges and Kotlin's
/// mangled names it cannot.
fn is_written(member: &Member) -> bool {
    member.access & SYNTHETIC == 0 && !member.name.contains(['<', '-', '$'])
}

/// Whether `view` is of what a type has without a value of it.
pub(crate) fn is_by_name(view: MemberView) -> bool {
    crate::code_model::is_by_name(view)
}

/// Whether `view` shows a method or a field with `access` that `owner`, the type
/// itself or one of its supertypes, declares.
fn is_seen(access: u16, is_method: bool, owner: &Type, is_own: bool, view: MemberView) -> bool {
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

impl TypeLibrary for JvmLibrary {
    fn has_type_name(&self, name: &str) -> bool {
        self.has_type(name) || self.kotlin.as_ref().is_some_and(|kotlin| kotlin.is_alias(name))
    }

    fn has_package(&self, name: &str) -> bool {
        self.names.has_package(name)
    }

    fn has_type(&self, type_name: &str) -> bool {
        if imported_from(type_name).is_some() {
            return true;
        }
        let name = type_name.split('<').next().unwrap_or(type_name).trim_end_matches('?');
        self.kotlin.as_ref().is_some_and(|kotlin| kotlin.class(name).is_some()) || self.find(type_name).is_some()
    }

    fn members(&self, language_id: &str, type_name: &str, view: MemberView) -> Option<Vec<TypeMember>> {
        let is_kotlin = language_id == KOTLIN;
        if is_kotlin && let Some(kotlin) = &self.kotlin {
            return kotlin.view(self).members(type_name, view);
        }
        let found = self.find(&in_java(type_name))?;
        if is_kotlin && is_kotlins_own(&dotted(&found.class.name)) {
            return None;
        }
        if !is_by_name(view) {
            return Some(self.members_seen(found, view, is_kotlin));
        }
        let object = if is_kotlin { self.kotlin_object(&found) } else { None };
        let mut members = object.map_or_else(Vec::new, |object| self.members_seen(object, MemberView::Outside, is_kotlin));
        members.extend(self.statics(&found, view, is_kotlin));
        Some(members)
    }

    fn overloads(&self, language_id: &str, type_name: &str, view: MemberView, name: &str) -> Vec<TypeMember> {
        let is_kotlin = language_id == KOTLIN;
        let kotlin = self.kotlin.as_ref().filter(|_| is_kotlin);
        if let Some(types) = imported_from(type_name) {
            let mut found: Vec<TypeMember> =
                types.flat_map(|type_name| self.overloads(language_id, type_name, MemberView::Static, name)).collect();
            if let Some(view) = kotlin.map(|kotlin| kotlin.view(self)) {
                found.extend(view.functions(type_name, name).into_iter().map(|function| view.member_of(function, &Vec::new(), false)));
            }
            return found;
        }
        if let Some(kotlin) = kotlin {
            return kotlin.view(self).overloads(type_name, view, name);
        }
        let Some(mut found) = self.find(&in_java(type_name)) else { return Vec::new() };
        if view == MemberView::Constructors && name_and_arguments(type_name).is_none() {
            // `E`, rather than what any `E` is.
            found.arguments.clear();
        }
        self.overloads_of(&found, view, name, is_kotlin)
    }

    fn member_type(&self, language_id: &str, type_name: &str, step: &MemberStep) -> Option<(String, MemberView)> {
        let is_kotlin = language_id == KOTLIN;
        if let StepKind::ValueTaken { index, count } = step.kind {
            let values = self.values_of_function(&in_java(type_name)).filter(|values| values.len() == count)?;
            let taken = without_wildcard(&values[index]).to_string();
            let taken = if is_kotlin { in_kotlin(&taken) } else { boxed(&taken) };
            return Some((taken, MemberView::Outside)).filter(|(taken, _)| !matches!(taken.as_str(), OBJECT | "kotlin.Any" | UNKNOWN));
        }
        if let Some(taken) = given_to_implement(step) {
            let taken = MemberStep { kind: taken, ..step.clone() };
            if let Some(taken) = self.member_type(language_id, type_name, &taken) {
                return Some(taken);
            }
        }
        if let Some(mut types) = imported_from(type_name) {
            let of_kotlin = || self.kotlin.as_ref().filter(|_| is_kotlin)?.view(self).function_type(type_name, step);
            return types.find_map(|type_name| self.member_type(language_id, type_name, step)).or_else(of_kotlin);
        }
        if is_kotlin && let Some(kotlin) = &self.kotlin {
            return kotlin.view(self).member_type(type_name, step);
        }
        let found = self.find(&in_java(type_name))?;
        if step.arguments.is_none() && found.has_nested(&step.name) {
            return Some((dotted(&format!("{}${}", found.class.name, step.name)), MemberView::Static));
        }
        let told = self.found(found, step, is_kotlin)?.told(step, self);
        Some((told.filter(|told| told != "void")?, MemberView::Outside))
    }

    fn type_and_supertypes(&self, language_id: &str, type_name: &str) -> Vec<String> {
        if imported_from(type_name).is_some() {
            return Vec::new();
        }
        match self.kotlin.as_ref().filter(|_| language_id == KOTLIN) {
            Some(kotlin) => kotlin.view(self).with_supertypes(type_name),
            None => Types::with_supertypes(self, &in_java(type_name)),
        }
    }

    fn member_extensions(&self, language_id: &str, declaring: &str, type_name: &str, name: Option<&str>) -> Vec<FreeMember> {
        match self.kotlin.as_ref().filter(|_| language_id == KOTLIN) {
            Some(kotlin) => kotlin.view(self).member_extensions(declaring, type_name, name),
            None => Vec::new(),
        }
    }

    fn extending(&self, language_id: &str, type_name: &str, name: Option<&str>) -> Vec<FreeMember> {
        match self.kotlin.as_ref().filter(|_| language_id == KOTLIN && imported_from(type_name).is_none()) {
            Some(kotlin) => kotlin.view(self).extending(type_name, name),
            None => Vec::new(),
        }
    }

    fn names(&self, language_id: &str, typed: &str, limit: usize) -> Vec<FreeMember> {
        let is_kotlin = language_id == KOTLIN;
        let mut names = if is_kotlin { self.kotlin_names(typed, limit) } else { Vec::new() };
        let classes = self.names.fitting(typed).into_iter().filter_map(|(package, name, is_unlikely)| {
            let class_name = format!("{package}{name}");
            let qualified_name = dotted(&class_name);
            // `kotlin.Exception` is `java.lang.Exception`, and a file has both.
            let is_twice = |kotlin: &KotlinLibrary| package == "java/lang/" && kotlin.is_alias_everywhere(name);
            let is_another = is_kotlin && (is_kotlins_own(&qualified_name) || self.kotlin.as_ref().is_some_and(is_twice));
            if is_another || !self.is_public(&class_name) {
                return None;
            }
            let mut free = type_named(qualified_name, Visibility::Everywhere);
            free.member.is_common = is_unlikely;
            Some(free)
        });
        names.extend(classes.take(limit - names.len()));
        // Kotlin has functions of its own for what `UTILITIES` do.
        let of_language = self.static_methods().iter().filter(|free| !(is_kotlin && free.holder.is_some()));
        let mut statics: Vec<(NameMatch, &FreeMember)> = of_language
            .filter(|free| free.member.name.chars().next() == typed.chars().next())
            .filter_map(|free| Some((match_name(&free.member.name, typed)?, free)))
            .collect();
        statics.sort_by_key(|(fit, free)| (*fit, free.member.name.len(), &free.member.name));
        names.extend(statics.into_iter().map(|(_, free)| free.clone()).take(MAX_STATICS.min(limit - names.len())));
        names
    }

    fn depends_on_arguments(&self, language_id: &str, type_name: &str, step: &MemberStep) -> bool {
        let is_kotlin = language_id == KOTLIN;
        let kotlin = self.kotlin.as_ref().filter(|_| is_kotlin);
        if let Some(mut types) = imported_from(type_name) {
            return types.any(|type_name| self.depends_on_arguments(language_id, type_name, step))
                || kotlin.is_some_and(|kotlin| kotlin.view(self).function_depends_on_arguments(type_name, step));
        }
        if let Some(kotlin) = kotlin {
            return kotlin.view(self).depends_on_arguments(type_name, step);
        }
        let found = self.find(&in_java(type_name)).and_then(|found| self.found(found, step, is_kotlin));
        found.is_some_and(|found| found.depends_on_arguments(step))
    }
}

impl Types for JvmLibrary {
    fn with_supertypes(&self, written: &str) -> Vec<String> {
        let found = self.find(written).map(|found| self.with_supertypes(found)).unwrap_or_default();
        found.iter().map(Type::written).collect()
    }

    fn result_of_function(&self, written: &str) -> Option<String> {
        self.method_to_implement(written).map(|method| method.returns)
    }

    /// Java has none, and a class file does not say it of Kotlin's.
    fn receiver_of_function(&self, _: &str) -> Option<String> {
        None
    }

    fn values_of_function(&self, written: &str) -> Option<Vec<String>> {
        self.method_to_implement(written).map(|method| method.arguments)
    }
}

impl JvmLibrary {
    /// What a function takes that Kotlin can give for a value of the interface
    /// `written`, `None` when it cannot.
    pub(crate) fn values_of_interface(&self, written: &str) -> Option<Vec<String>> {
        let name = written.split('<').next().unwrap_or(written);
        let class = self.class_named(name)?;
        // The JDK marks those that are meant to be functions.
        let is_wanted = || !["java.", "javax."].iter().any(|of| name.starts_with(of));
        let is_function = match self.kotlin_class(&class) {
            Some(class) => class.is_function,
            None => class.is_function || (is_wanted() && self.has_one_to_implement(written)),
        };
        let mut values = self.values_of_function(written).filter(|_| is_function)?;
        if suspended(&values).is_some() {
            values.pop();
        }
        Some(values)
    }

    /// Whether `written` is an interface of Java's that leaves one method to be
    /// implemented, so that a function may stand for it.
    pub(crate) fn has_one_to_implement(&self, written: &str) -> bool {
        let Some(found) = self.find(written).filter(|found| found.is(INTERFACE) && !found.class.is_kotlins) else { return false };
        let owners = self.with_supertypes(found);
        let open = owners.iter().filter(|owner| !is_object(owner)).flat_map(|owner| owner.class.methods.iter().filter(|method| is_open(method)));
        let mut names: Vec<&str> = open.map(|method| method.name.as_str()).collect();
        names.dedup();
        names.len() == 1
    }

    /// The one that a function which stands for a value of `written`
    /// implements.
    fn method_to_implement(&self, written: &str) -> Option<MethodType> {
        let found = self.find(written).filter(|found| found.is(INTERFACE))?;
        let owners = self.with_supertypes(found);
        owners.iter().filter(|owner| !is_object(owner)).find_map(|owner| Some(owner.methods_that(is_open).next()?.type_))
    }

    /// The member `step` of `found`, declared there or inherited.
    fn found(&self, found: Type, step: &MemberStep, is_kotlin: bool) -> Option<Found> {
        if step.kind == StepKind::Creation || step.name == CONSTRUCTOR {
            return created(&found, step);
        }
        let object = if is_kotlin { self.kotlin_object(&found) } else { None };
        let types = [Some(found), object].into_iter().flatten().flat_map(|found| self.with_supertypes(found));
        types.into_iter().find_map(|owner| found_in(&owner, step, is_kotlin).filter(|found| found.can_be(step, self)))
    }

    /// The members of `found` and its supertypes as `view` shows them.
    fn members_seen(&self, found: Type, view: MemberView, is_kotlin: bool) -> Vec<TypeMember> {
        let mut listed = Listed::default();
        let owners = self.with_supertypes(found);
        let everyones: Vec<(String, Vec<String>)> = owners
            .last()
            .filter(|object| is_object(object))
            .map(|object| object.methods().map(|method| (method.member.name.clone(), method.type_.arguments)).collect())
            .unwrap_or_default();
        listed.common = everyones;
        for (at, owner) in owners.into_iter().enumerate() {
            if is_object(&owner) && (is_by_name(view) || (is_kotlin && at > 0)) {
                continue;
            }
            listed.add_fields(&owner, at == 0, view, is_kotlin);
            listed.add_methods(self, &owner, at == 0, view, is_kotlin, |_| true);
        }
        listed.members
    }

    /// The methods `name` that `found` declares or inherits, or what creates a
    /// value of it.
    pub(crate) fn overloads_of(&self, found: &Type, view: MemberView, name: &str, is_kotlin: bool) -> Vec<TypeMember> {
        if view == MemberView::Constructors {
            return self.with_names(found).constructors(is_kotlin);
        }
        let mut all: Vec<TypeMember> = Vec::new();
        for (at, owner) in self.with_supertypes(found.clone()).iter().enumerate() {
            let types = |member: &TypeMember| member.params.iter().map(|(type_, _)| type_.clone()).collect::<Vec<_>>();
            let is_handed_down = |member: &TypeMember| !all.iter().any(|known| types(known) == types(member));
            let owner = self.with_names(owner);
            let own: Vec<TypeMember> = owner.overloads_as(at == 0, view, name, is_kotlin).filter(is_handed_down).collect();
            all.extend(own);
        }
        all
    }

    /// What `found` has without a value of it: the types declared inside it and
    /// its static members, as `view` shows them.
    pub(crate) fn statics(&self, found: &Type, view: MemberView, is_kotlin: bool) -> Vec<TypeMember> {
        if view == MemberView::InheritedStatic && found.class.name == "java/lang/Enum" {
            // Its `valueOf` is not the one an enum is asked for.
            return Vec::new();
        }
        let nested = found.class.nested.iter().filter(|(_, access)| access & PUBLIC != 0).map(|(name, access)| TypeMember {
            name: name.clone(),
            kind: MemberKind::Type,
            type_text: type_keyword(*access).to_string(),
            params: Vec::new(),
            read_only: false,
            is_common: false,
            lambda: None,
        });
        nested.chain(self.members_seen(found.clone(), view, is_kotlin)).collect()
    }
}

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
    common: Vec<(String, Vec<String>)>,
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
fn with_repeated(mut method: Method) -> Method {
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
fn listed(method: Method, is_kotlin: bool) -> TypeMember {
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

/// What a type has under the name a step says.
pub(crate) enum Found {
    /// A field or a property, `None` when its type is not told.
    Value(Option<String>),
    /// Those of its functions that the call may be of.
    Functions(Vec<Callee>),
}

impl Found {
    /// The type of the member `step`.
    pub fn told(self, step: &MemberStep, types: &dyn Types) -> Option<String> {
        match self {
            Self::Value(written) => written,
            Self::Functions(callees) if let StepKind::LambdaParameter(parameter) = &step.kind => {
                call_types::taken(&callees, step, parameter, types)
            }
            Self::Functions(callees) if let StepKind::LambdaReceiver { function } = step.kind => {
                call_types::receiver(&callees, step, function, types)
            }
            Self::Functions(callees) => call_types::told(callees, step, types)?,
        }
    }

    /// Whether it can be `step`, by the function that is given.
    pub fn can_be(&self, step: &MemberStep, types: &dyn Types) -> bool {
        match (self, &step.kind) {
            (Self::Functions(callees), StepKind::LambdaParameter(parameter)) => call_types::takes_function(callees, step, parameter, types),
            (Self::Functions(callees), StepKind::LambdaReceiver { function }) => call_types::has_receiver(callees, step, *function, types),
            _ => true,
        }
    }

    pub fn depends_on_arguments(&self, step: &MemberStep) -> bool {
        match (self, step.kind.is_of_function_given()) {
            (Self::Value(_), _) => false,
            (Self::Functions(callees), true) => call_types::taken_depends_on_arguments(callees, step),
            (Self::Functions(callees), _) => call_types::depends_on_arguments(callees, step),
        }
    }
}

/// The step to what a function takes that implements the interface itself, if
/// `step` is what the constructor of a type gives one: `Comparator { a, b -> }`.
fn given_to_implement(step: &MemberStep) -> Option<StepKind> {
    let StepKind::LambdaParameter(LambdaParameter { index, count, .. }) = &step.kind else { return None };
    (step.name == CONSTRUCTOR).then_some(StepKind::ValueTaken { index: *index, count: *count })
}

/// The constructors of `owner` that `step` may be of, each as a function of the
/// type's own parameters. `None` for a type that has none, unless what one of
/// them is given is asked for.
pub(crate) fn created(owner: &Type, step: &MemberStep) -> Option<Found> {
    let of_class = owner.class.signature.as_deref().and_then(|signature| class_signature(signature, &Vec::new()));
    let of_class = of_class.map(|class| class.parameters).unwrap_or_default();
    let names: Vec<&str> = of_class.iter().map(|(name, _)| name.as_str()).collect();
    if names.is_empty() && step.name != CONSTRUCTOR {
        return None;
    }
    let returns = format!("{}<{}>", dotted(&owner.class.name), names.join(", "));
    let constructors = owner.class.methods.iter().filter(|method| method.name == "<init>" && method.access & SYNTHETIC == 0);
    let callees = constructors.filter_map(|member| {
        let MethodType { mut parameters, arguments, .. } = method_type(&member.signature, &Vec::new())?;
        parameters.extend(of_class.iter().cloned());
        called(member, MethodType { parameters, arguments, returns: returns.clone() }, step.arguments?)
    });
    Some(callees.collect::<Vec<_>>()).filter(|callees| !callees.is_empty()).map(Found::Functions)
}

/// The member `step` that `owner` itself declares.
pub(crate) fn found_in(owner: &Type, step: &MemberStep, is_kotlin: bool) -> Option<Found> {
    let Some(count) = step.arguments else {
        let field = owner.class.fields.iter().find(|field| field.name == step.name && is_written(field));
        if let Some(field) = field {
            return Some(Found::Value(field_type(&field.signature, &owner.arguments)));
        }
        let is_getter = |method: &Member| is_kotlin && kotlin_property(&method.name).as_deref() == Some(&step.name);
        let getter = owner.methods_that(is_getter).find(|method| method.type_.arguments.is_empty());
        return getter.map(|getter| Found::Value(Some(getter.type_.returns)));
    };
    let callees = owner.methods_that(|method| method.name == step.name).filter_map(|Method { member, mut type_ }| {
        if is_kotlin && let Some(result) = suspended(&type_.arguments) {
            type_.returns = result;
            type_.arguments.pop();
        }
        called(member, type_, count)
    });
    Some(callees.collect::<Vec<_>>()).filter(|callees| !callees.is_empty()).map(Found::Functions)
}

/// `member`, of the type `type_`, when it can be called with `count` values.
fn called(member: &Member, mut type_: MethodType, count: usize) -> Option<Callee> {
    let last = type_.arguments.last_mut().filter(|_| member.access & VARARGS != 0);
    // Of the array, one value.
    let is_variadic = last.is_some_and(|last| last.strip_suffix("[]").map(str::to_string).map(|value| *last = value).is_some());
    let takes = type_.arguments.len();
    let is_called = takes == count || (is_variadic && count + 1 >= takes);
    is_called.then(|| Callee { type_, variadic: is_variadic.then(|| takes - 1), names: Vec::new() })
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
pub(crate) fn shown(written: &str, is_kotlin: bool) -> String {
    if let Some(repeated) = written.strip_suffix("...") {
        return shown(repeated, is_kotlin) + "...";
    }
    if is_kotlin { shown_in_kotlin(written) } else { without_packages(written) }
}

#[cfg(test)]
#[path = "jvm_library_test.rs"]
mod jvm_library_test;
