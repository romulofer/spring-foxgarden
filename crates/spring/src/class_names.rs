//! The classes of the project's libraries by their simple names, for the types
//! completion offers with their import. Only what the names tell is kept:
//! whether a class is `public` is in its file.

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};

use fg_extension::{match_name, may_skip_letters};

use crate::type_names::starts_with_a_capital;

/// The packages of the JDK that are not its own business.
const JDK_PACKAGES: &[&str] = &["java/", "javax/", "org/w3c/", "org/xml/"];
/// What a server's program hardly means.
const UNLIKELY: &[&str] = &[
    "java/applet", "java/awt", "java/beans", "java/rmi", "javax/accessibility", "javax/imageio", "javax/management", "javax/naming",
    "javax/print", "javax/rmi", "javax/smartcardio", "javax/sound", "javax/swing", "org/w3c", "/internal/", "/shaded/",
    "/repackaged/", "/cglib/", "/asm/",
];
const UNLIKELY_RANK: u8 = 3;
/// What it most likely does.
const LIKELY: &[&str] = &["java/lang", "java/util", "java/time", "java/math", "java/io", "java/nio/file", "java/net"];

#[derive(Default)]
pub(crate) struct ClassNames {
    /// `java/util/` and `java/util/Map$`, each with how likely what is in it is
    /// to be meant, the most likely 0.
    packages: Vec<(Box<str>, u8)>,
    /// By name, whatever its case.
    classes: Vec<ClassName>,
    /// `java/util`, those with nothing to offer too.
    packages_with_any: HashSet<Box<str>>,
}

struct ClassName {
    name: Box<str>,
    package: u32,
}

/// Whether `class_name`, `java/util/Map$Entry`, is one a file may import. Not
/// what the compiler or Kotlin's functions left.
pub(crate) fn is_offered(class_name: &str) -> bool {
    let (package, name) = class_name.rsplit_once('/').unwrap_or(("", class_name));
    !package.is_empty()
        && !class_name.contains('-')
        && !name.ends_with("Kt")
        && name.split('$').all(|name| starts_with_a_capital(name) && name != "Companion" && name != "DefaultImpls")
}

/// What `class_name` is declared in, a package or another class, and its own
/// name. The two of a pair as `fitting` gives them, put together, are the
/// `class_name`: `java/util/` and `Map`, `java/util/Map$` and `Entry`.
fn split(class_name: &str) -> Option<(&str, &str)> {
    let at = class_name.rfind(['/', '$'])? + 1;
    Some(class_name.split_at(at))
}

impl ClassNames {
    /// Those of the JDK, then those of the jars. The first of a name in full
    /// counts. `packages` are those of the jars with any class at all.
    pub fn new(of_jdk: Vec<String>, of_jars: Vec<String>, packages: HashSet<Box<str>>) -> Self {
        let mut packages_with_any = packages;
        for (package, _) in of_jdk.iter().filter_map(|name| name.rsplit_once('/')) {
            if !packages_with_any.contains(package) {
                packages_with_any.insert(package.into());
            }
        }
        let of_jdk = of_jdk.into_iter().filter(|name| JDK_PACKAGES.iter().any(|package| name.starts_with(package)));
        let mut names = Self { packages_with_any, ..Self::default() };
        let mut numbers: HashMap<Box<str>, u32> = HashMap::new();
        for (class_name, is_jdk) in of_jdk.map(|name| (name, true)).chain(of_jars.into_iter().map(|name| (name, false))) {
            let Some((package, name)) = split(&class_name).filter(|_| is_offered(&class_name)) else { continue };
            let number = numbers.get(package).copied().unwrap_or_else(|| {
                let number = names.packages.len() as u32;
                names.packages.push((package.into(), rank(&class_name, is_jdk)));
                numbers.insert(package.into(), number);
                number
            });
            names.classes.push(ClassName { name: name.into(), package: number });
        }
        names.classes.sort_unstable_by(|a, b| order(&a.name, &b.name).then_with(|| (&a.name, a.package).cmp(&(&b.name, b.package))));
        names.classes.dedup_by(|a, b| a.package == b.package && a.name == b.name);
        names.classes.shrink_to_fit();
        names
    }

    /// Whether any class is of the package `name`, `java.util`.
    pub fn has_package(&self, name: &str) -> bool {
        self.packages_with_any.contains(name.replace('.', "/").as_str())
    }

    /// What is declared right in `within`, a package or a class, `java/util`, or
    /// outermost for "": the packages, then the classes as in `fitting`.
    pub fn declared_in(&self, within: &str) -> (Vec<&str>, Vec<(&str, &str)>) {
        // A class in a class is `Map$Entry`, which is written as `Map.Entry`.
        let same = |a: u8, b: u8| a == b || (a == b'$' && b == b'/');
        let rest_of = |package: &'_ str| -> Option<usize> {
            if within.is_empty() {
                return Some(0);
            }
            let starts = package.len() > within.len() && package.bytes().zip(within.bytes()).all(|(a, b)| same(a, b));
            (starts && matches!(package.as_bytes()[within.len()], b'/' | b'$')).then_some(within.len() + 1)
        };
        let mut packages = Vec::new();
        let mut is_it = vec![false; self.packages.len()];
        for ((package, _), is_it) in self.packages.iter().zip(&mut is_it) {
            let Some(rest) = rest_of(package).map(|at| &package[at..]) else { continue };
            *is_it = rest.is_empty();
            // Another class's own are no package.
            if let Some((name, _)) = rest.split_once('/').filter(|(name, _)| !name.contains('$')) {
                packages.push(name);
            }
        }
        packages.sort_unstable();
        packages.dedup();
        let classes = self.classes.iter().filter(|class| is_it[class.package as usize]);
        (packages, classes.map(|class| (&*self.packages[class.package as usize].0, &*class.name)).collect())
    }

    /// The package, or the class it is declared in, and the name of each that fits `typed` (`match_name`), its first
    /// letter as it is. The best come first, those hardly meant, marked by
    /// `true`, last unless they are called just that.
    pub fn fitting(&self, typed: &str) -> Vec<(&str, &str, bool)> {
        // How all of them start, whatever the case.
        let start = match typed.chars().next() {
            Some(first) if may_skip_letters(typed) => &typed[..first.len_utf8()],
            _ => typed,
        };
        let first = self.classes.partition_point(|class| order(&class.name, start) == Ordering::Less);
        let starts = |class: &&ClassName| lowercase(&class.name).take(start.len()).eq(lowercase(start));
        let mut found: Vec<_> = self.classes[first..]
            .iter()
            .take_while(starts)
            .filter(|class| class.name.as_bytes().first() == typed.as_bytes().first())
            .filter_map(|class| Some((match_name(&class.name, typed)?, class)))
            .collect();
        let package = |class: &ClassName| &self.packages[class.package as usize];
        let is_unlikely = |class: &ClassName| package(class).1 >= UNLIKELY_RANK;
        found.sort_by_key(|(fit, class)| {
            (is_unlikely(class) && &*class.name != typed, *fit, class.name.len(), &class.name, package(class).1)
        });
        found.into_iter().map(|(_, class)| (&*package(class).0, &*class.name, is_unlikely(class))).collect()
    }
}

fn rank(class_name: &str, is_jdk: bool) -> u8 {
    let is_in = |packages: &[&str]| packages.iter().any(|package| class_name.contains(package));
    let of_package = match is_jdk {
        _ if is_in(UNLIKELY) => UNLIKELY_RANK,
        true if is_in(LIKELY) => 0,
        true => 2,
        false => 1,
    };
    // Every other library has some `Builder`.
    if class_name.contains('$') { UNLIKELY_RANK + of_package } else { of_package }
}

fn order(name: &str, other: &str) -> Ordering {
    lowercase(name).cmp(lowercase(other))
}

fn lowercase(name: &str) -> impl Iterator<Item = u8> {
    name.bytes().map(|byte| byte.to_ascii_lowercase())
}

#[cfg(test)]
#[path = "class_names_test.rs"]
mod class_names_test;
