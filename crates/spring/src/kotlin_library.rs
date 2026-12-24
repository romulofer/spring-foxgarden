//! The types and functions every Kotlin file has without an import, from the
//! project's `kotlin-stdlib`: `String` or `List`, which no class file
//! declares, and the functions that extend a type (`orders.filter { }`).

use std::collections::HashMap;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};

use fg_extension::{match_name, split_name};

use crate::class_file::parse_kotlin_file;
use crate::jvm_library::JvmLibrary;
use crate::kotlin_view::KotlinView;
use crate::kotlin_metadata::{Callable, Class, builtins, package};
use crate::type_names::starts_with_a_capital;

/// Whose declarations a file has without an import.
pub(crate) const PACKAGES: &[&str] = &[
    "kotlin", "kotlin.annotation", "kotlin.collections", "kotlin.comparisons", "kotlin.io", "kotlin.jvm", "kotlin.ranges",
    "kotlin.sequences", "kotlin.text",
];

pub(crate) struct KotlinLibrary {
    /// Those without a class file, by their names in full.
    classes: HashMap<String, Class>,
    /// By the type they extend, without its arguments. Those of any type are
    /// under "".
    extensions: HashMap<String, Vec<Extension>>,
    /// Those that extend none, by their names.
    functions: HashMap<String, Vec<Callable>>,
}

pub(crate) struct Extension {
    pub callable: Callable,
    pub is_deprecated: bool,
}

impl KotlinLibrary {
    /// `None` when none of `jars` is the standard library.
    pub fn open(jars: &[PathBuf]) -> Option<Self> {
        let mut library = Self { classes: HashMap::new(), extensions: HashMap::new(), functions: HashMap::new() };
        for jar in jars.iter().filter(|jar| is_standard_library(jar)) {
            library.read(jar);
        }
        library.extensions.values_mut().for_each(Vec::shrink_to_fit);
        library.functions.values_mut().for_each(Vec::shrink_to_fit);
        (!library.classes.is_empty()).then_some(library)
    }

    pub fn class(&self, name: &str) -> Option<&Class> {
        self.classes.get(name)
    }

    /// The functions and properties that extend `receiver`, named in full
    /// without arguments, or any type for "".
    pub fn extensions(&self, receiver: &str) -> &[Extension] {
        self.extensions.get(receiver).map_or(&[], Vec::as_slice)
    }

    /// The functions called `name` that extend no type.
    pub fn functions(&self, name: &str) -> &[Callable] {
        self.functions.get(name).map_or(&[], Vec::as_slice)
    }

    /// The types that no class file declares, not those inside another, and the
    /// functions that extend none, whose names fit `typed` (`match_name`), its
    /// first letter as it is.
    pub fn fitting(&self, typed: &str) -> (Vec<&str>, Vec<&[Callable]>) {
        let fits = |name: &str| name.chars().next() == typed.chars().next() && match_name(name, typed).is_some();
        let is_outer = |name: &str| PACKAGES.contains(&split_name(name).0);
        let classes = self.classes.keys().map(String::as_str).filter(|name| fits(split_name(name).1) && is_outer(name));
        // `String(chars)` and `List(3) { }` read like the types they make.
        let functions = self.functions.iter().filter(|(name, _)| fits(name) && !starts_with_a_capital(name)).map(|(_, functions)| functions.as_slice());
        (classes.collect(), functions.collect())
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
                self.add_declarations(&content);
            } else {
                let classes = builtins(&content).unwrap_or_default();
                self.classes.extend(classes.into_iter().map(|class| (class.name.clone(), class)));
            }
        }
        Some(())
    }

    fn add_declarations(&mut self, class: &[u8]) -> Option<()> {
        let file = parse_kotlin_file(class).filter(|file| PACKAGES.contains(&file.package.as_str()))?;
        for callable in package(&file.data, &file.strings)? {
            let (method, descriptor) = &callable.method;
            let deprecated = file.deprecated.iter().find(|(name, known, _)| name == method && known == descriptor);
            if deprecated.is_some_and(|(.., can_be_called)| !can_be_called) {
                continue;
            }
            let Some(receiver) = &callable.receiver else {
                if callable.is_function {
                    self.functions.entry(callable.name.clone()).or_default().push(callable);
                }
                continue;
            };
            let receiver = receiver.trim_end_matches('?').split('<').next().unwrap_or_default();
            let is_any = callable.parameters.iter().any(|(name, _)| name == receiver);
            let receiver = if is_any { "" } else { receiver }.to_string();
            self.extensions.entry(receiver).or_default().push(Extension { is_deprecated: deprecated.is_some(), callable });
        }
        Some(())
    }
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
