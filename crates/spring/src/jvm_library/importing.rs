//! What the path of an `import` may go on with.

use fg_extension::{Importable, ImportableKind, split_name};

use super::JvmLibrary;

impl JvmLibrary {
    /// The packages, the types and, for a Kotlin file, the functions declared
    /// right in `within`, a package or a type in full.
    pub(super) fn importable_from(&self, is_kotlin: bool, within: &str) -> Vec<Importable> {
        let of = |kind: ImportableKind| move |name: &str| Importable { name: name.to_string(), kind };
        let (packages, classes) = self.names.declared_in(&within.replace('.', "/"));
        let mut found: Vec<Importable> = packages.into_iter().map(of(ImportableKind::Package)).collect();
        let is_seen = |(package, name): &(&str, &str)| {
            !(is_kotlin && self.is_another_in_kotlin(package, name)) && self.is_public(&format!("{package}{name}"))
        };
        found.extend(classes.into_iter().filter(is_seen).map(|(_, name)| of(ImportableKind::Type)(name)));
        if let Some(kotlin) = self.kotlin.as_ref().filter(|_| is_kotlin) {
            let (types, functions) = kotlin.declared();
            found.extend(types.map(split_name).filter(|(package, _)| *package == within).map(|(_, name)| of(ImportableKind::Type)(name)));
            for (package, name) in functions {
                if package == within {
                    found.push(of(ImportableKind::Function)(name));
                } else if let Some(next) = next_package(package, within) {
                    found.push(of(ImportableKind::Package)(next));
                }
            }
        }
        // Of a type and what creates it, the type.
        found.sort_unstable();
        found.dedup_by(|a, b| a.name == b.name);
        found
    }
}

/// The package right in `within` that `package` is or is in.
fn next_package<'a>(package: &'a str, within: &str) -> Option<&'a str> {
    let rest = if within.is_empty() { package } else { package.strip_prefix(within)?.strip_prefix('.')? };
    rest.split('.').next().filter(|name| !name.is_empty())
}
