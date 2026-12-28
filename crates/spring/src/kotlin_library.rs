//! What Kotlin's libraries declare that a class file does not tell: from the
//! project's `kotlin-stdlib` the types and functions every file has without an
//! import, `String` or `List` and those that extend a type
//! (`orders.filter { }`), and from every jar the functions a file has to import
//! (`http.invoke { }`) and Kotlin's own view of a class.

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use fg_extension::{match_name, split_name};

use crate::class_file::{KotlinFile, parse_kotlin};
use crate::jar_index::JarIndex;
use crate::jvm_library::JvmLibrary;
use crate::kotlin_view::KotlinView;
use crate::kotlin_metadata::{Callable, Class, builtins, class, module, package, type_aliases};
use crate::type_names::starts_with_a_capital;

/// Whose declarations a file has without an import.
pub(crate) const PACKAGES: &[&str] = &[
    "kotlin", "kotlin.annotation", "kotlin.collections", "kotlin.comparisons", "kotlin.io", "kotlin.jvm", "kotlin.ranges",
    "kotlin.sequences", "kotlin.text",
];

pub(crate) struct KotlinLibrary {
    /// Those without a class file, by their names in full.
    classes: HashMap<String, Class>,
    /// What a file has without an import.
    everywhere: Declarations,
    /// What it has to import.
    imported: Declarations,
    /// The names it gives to other types, in full.
    aliases: HashSet<String>,
    /// The classes Kotlin made that were asked for so far, by the names of
    /// their files.
    known: Mutex<HashMap<String, Option<Arc<Class>>>>,
}

/// Functions and properties declared outside of any class.
#[derive(Default)]
struct Declarations {
    /// By the type they extend, without its arguments. Those of any type are
    /// under "".
    extensions: HashMap<String, Vec<Declaration>>,
    /// The functions that extend none, by their names.
    functions: HashMap<String, Vec<Declaration>>,
    /// The names in full of the properties that extend no type.
    properties: HashSet<String>,
}

pub(crate) struct Declaration {
    pub callable: Callable,
    pub package: Arc<str>,
    pub is_deprecated: bool,
}

impl Declaration {
    /// What a file imports it by.
    pub fn qualified_name(&self) -> String {
        format!("{}.{}", self.package, self.callable.name)
    }
}

impl KotlinLibrary {
    /// What `jars` declare, `index` being of the same. `None` when none of them
    /// is the standard library.
    pub fn open(jars: &[PathBuf], index: &JarIndex) -> Option<Self> {
        let mut library = Self {
            classes: HashMap::new(),
            everywhere: Declarations::default(),
            imported: Declarations::default(),
            aliases: HashSet::new(),
            known: Mutex::default(),
        };
        for jar in jars.iter().filter(|jar| is_standard_library(jar)) {
            library.read(jar);
        }
        if library.classes.is_empty() {
            return None;
        }
        let mut classes: Vec<String> = index.kotlin_modules().filter_map(|file| module(&file)).flatten().collect();
        classes.retain(|name| is_to_be_imported(&name.rsplit_once('/').map_or("", |(package, _)| package).replace('/', ".")));
        // A module may be in two versions.
        classes.sort_unstable();
        classes.dedup();
        for file in classes.iter().filter_map(|name| parse_kotlin(&index.class(name)?)) {
            if is_to_be_imported(&file.package) {
                library.imported.add(&file);
                library.aliases.extend(aliases_of(&file));
            }
        }
        library.everywhere.shrink_to_fit();
        library.imported.shrink_to_fit();
        Some(library)
    }

    pub fn class(&self, name: &str) -> Option<&Class> {
        self.classes.get(name)
    }

    /// Whether `name`, in full, is another name for a type.
    pub fn is_alias(&self, name: &str) -> bool {
        self.aliases.contains(name)
    }

    /// Whether every file has another type by the name `name` without a package.
    pub fn is_alias_everywhere(&self, name: &str) -> bool {
        PACKAGES.iter().any(|package| self.is_alias(&format!("{package}.{name}")))
    }

    /// The functions and properties that extend `receiver`, named in full
    /// without arguments, or any type for "".
    pub fn extensions(&self, receiver: &str) -> &[Declaration] {
        self.everywhere.extensions.get(receiver).map_or(&[], Vec::as_slice)
    }

    /// The same, of those a file has to import.
    pub fn imported_extensions(&self, receiver: &str) -> &[Declaration] {
        self.imported.extensions.get(receiver).map_or(&[], Vec::as_slice)
    }

    /// The functions called `name` that extend no type.
    pub fn functions(&self, name: &str) -> &[Declaration] {
        self.everywhere.functions.get(name).map_or(&[], Vec::as_slice)
    }

    /// The same, of those a file has to import.
    pub fn imported_functions(&self, name: &str) -> &[Declaration] {
        self.imported.functions.get(name).map_or(&[], Vec::as_slice)
    }

    /// The class whose file is `class_name`, `read` when it is first asked for,
    /// with what Kotlin's compiler tells of it.
    pub fn class_of_file(&self, class_name: &str, read: impl FnOnce() -> Option<Vec<u8>>) -> Option<Arc<Class>> {
        let mut known = self.known.lock().ok()?;
        let class = known.entry(class_name.to_string()).or_insert_with(|| {
            let file = parse_kotlin(&read()?).filter(|file| file.is_class)?;
            let mut class = class(&file.data, &file.strings)?;
            // One that extends another type is for those inside the class.
            class.members.retain(|member| file.deprecation(member) != Some(false));
            (class.extensions, class.members) = class.members.into_iter().partition(|member| member.receiver.is_some());
            Some(Arc::new(class))
        });
        class.clone()
    }

    /// The types that no class file declares, not those inside another, the other
    /// names of types, and the
    /// functions that extend none, whose names fit `typed` (`match_name`), its
    /// first letter as it is. The functions of the same name are together.
    pub fn fitting(&self, typed: &str) -> (Vec<&str>, Vec<&[Declaration]>) {
        let fits = |name: &str| name.chars().next() == typed.chars().next() && match_name(name, typed).is_some();
        let is_outer = |name: &str| PACKAGES.contains(&split_name(name).0);
        let classes = self.classes.keys().map(String::as_str).filter(|name| fits(split_name(name).1) && is_outer(name));
        let aliases = self.aliases.iter().map(String::as_str).filter(|name| fits(split_name(name).1));
        // `String(chars)` and `List(3) { }` read like the types they make.
        let functions = self.everywhere.functions.iter().filter(|(name, _)| fits(name) && !starts_with_a_capital(name));
        // In others some have no type of their name, as Compose's `Text`.
        let imported = self.imported.functions.iter().filter(|(name, _)| fits(name));
        let functions = functions.chain(imported).map(|(_, functions)| functions.as_slice());
        (classes.chain(aliases).collect(), functions.collect())
    }

    /// The names in full of the types that no class file declares, of the other
    /// names of types, and those of the functions and properties outside of any,
    /// each of these with its package.
    pub fn declared(&self) -> (impl Iterator<Item = &str>, impl Iterator<Item = (&str, &str)>) {
        let types = self.classes.keys().chain(&self.aliases).map(String::as_str);
        let all = [&self.everywhere, &self.imported].into_iter();
        let functions = all.flat_map(|all| all.functions.values().chain(all.extensions.values())).flatten();
        (types, functions.filter(|function| !function.is_deprecated).map(|function| (&*function.package, function.callable.name.as_str())))
    }

    /// Whether there is a function or a property `name` of `package` outside of any
    /// type, a deprecated one too.
    pub fn has_function(&self, package: &str, name: &str) -> bool {
        let mut all = [&self.everywhere, &self.imported].into_iter();
        all.any(|all| {
            if all.properties.contains(&format!("{package}.{name}")) {
                return true;
            }
            let mut functions = all.functions.values().chain(all.extensions.values()).flatten();
            functions.any(|function| function.callable.name == name && *function.package == *package)
        })
    }

    /// The types of `jvm` as a Kotlin file sees them.
    pub fn view<'a>(&'a self, jvm: &'a JvmLibrary) -> KotlinView<'a> {
        KotlinView::new(jvm, self)
    }

    /// Adds what `jar` declares, as far as it can be read.
    fn read(&mut self, jar: &Path) -> Option<()> {
        let mut jar = zip::ZipArchive::new(File::open(jar).ok()?).ok()?;
        let is_read = |name: &str| {
            let is_file = name.ends_with("Kt.class") || name.ends_with(".kotlin_builtins");
            is_file && PACKAGES.contains(&name.split('/').take(2).filter(|part| !part.contains('.')).collect::<Vec<_>>().join(".").as_str())
        };
        let names: Vec<String> = jar.file_names().filter(|name| is_read(name)).map(str::to_string).collect();
        for name in names {
            let mut content = Vec::new();
            let read = jar.by_name(&name).ok().and_then(|mut file| file.read_to_end(&mut content).ok());
            if read.is_none() {
                continue;
            }
            if name.ends_with(".class") {
                let file = parse_kotlin(&content).filter(|file| PACKAGES.contains(&file.package.as_str()));
                if let Some(file) = file {
                    self.everywhere.add(&file);
                    self.aliases.extend(aliases_of(&file));
                }
            } else {
                let (classes, callables) = builtins(&content).unwrap_or_default();
                self.classes.extend(classes.into_iter().map(|class| (class.name.clone(), class)));
                let package: Arc<str> = name.rsplit_once('/').map_or("", |(folder, _)| folder).replace('/', ".").into();
                callables.into_iter().for_each(|callable| self.everywhere.add_callable(callable, &package, false));
            }
        }
        Some(())
    }
}

impl Declarations {
    /// Adds what `file` declares, but for what source code can no longer call.
    fn add(&mut self, file: &KotlinFile) -> Option<()> {
        if file.is_class {
            return None;
        }
        let in_package: Arc<str> = file.package.as_str().into();
        for callable in package(&file.data, &file.strings)? {
            let deprecation = file.deprecation(&callable);
            if deprecation == Some(false) {
                continue;
            }
            self.add_callable(callable, &in_package, deprecation.is_some());
        }
        Some(())
    }

    fn add_callable(&mut self, callable: Callable, package: &Arc<str>, is_deprecated: bool) {
        let receiver = callable.receiver.as_deref().map(|receiver| {
            let receiver = receiver.trim_end_matches('?').split('<').next().unwrap_or_default();
            let is_any = callable.parameters.iter().any(|(name, _)| name == receiver);
            if is_any { String::new() } else { receiver.to_string() }
        });
        let declarations = match receiver {
            Some(receiver) => self.extensions.entry(receiver).or_default(),
            None if callable.is_function => self.functions.entry(callable.name.clone()).or_default(),
            None => {
                self.properties.insert(format!("{package}.{}", callable.name));
                return;
            }
        };
        declarations.push(Declaration { callable, package: package.clone(), is_deprecated });
    }

    fn shrink_to_fit(&mut self) {
        self.extensions.values_mut().chain(self.functions.values_mut()).for_each(Vec::shrink_to_fit);
    }
}

impl KotlinFile {
    /// Whether source code can still call `callable`, when it is deprecated.
    fn deprecation(&self, callable: &Callable) -> Option<bool> {
        let (method, descriptor) = &callable.method;
        self.deprecated.iter().find(|(name, known, _)| name == method && known == descriptor).map(|(.., can_be_called)| *can_be_called)
    }
}

/// The names in full of the type aliases that `file` declares.
fn aliases_of(file: &KotlinFile) -> Vec<String> {
    let names = if file.is_class { Vec::new() } else { type_aliases(&file.data, &file.strings) };
    names.into_iter().map(|name| format!("{}.{name}", file.package)).collect()
}

/// Whether what `package` declares is for a file to import: not what every
/// file has, nor a library's own business.
fn is_to_be_imported(package: &str) -> bool {
    !package.is_empty() && !PACKAGES.contains(&package) && !package.split('.').any(|part| matches!(part, "internal" | "impl"))
}

/// `kotlin-stdlib-2.0.21.jar`, and `kotlin-stdlib-jdk8` with what that had of
/// its own before Kotlin 1.8.
fn is_standard_library(jar: &Path) -> bool {
    let name = jar.file_name().and_then(|name| name.to_str()).unwrap_or_default();
    name.starts_with("kotlin-stdlib") && name.ends_with(".jar") && jar.is_file()
}

#[cfg(test)]
#[path = "kotlin_library_test.rs"]
mod kotlin_library_test;
