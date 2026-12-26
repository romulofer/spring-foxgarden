//! A Gradle build's version catalog, `gradle/libs.versions.toml`: what its
//! libraries are called in a build file, and adding one.

use std::path::{Path, PathBuf};

use super::line_ending;

#[derive(Clone)]
pub(super) struct Catalog {
    pub path: PathBuf,
    /// By its alias as the file has it: `group:artifact`.
    libraries: Vec<(String, String)>,
    /// By its alias, those of its libraries.
    bundles: Vec<(String, Vec<String>)>,
}

impl Catalog {
    /// That of the build `module` is in: the nearest one up, no further than the
    /// build's root, which has the settings file and maybe no build file.
    pub fn of(module: &Path) -> Option<Self> {
        let is_root = |dir: &Path| ["settings.gradle", "settings.gradle.kts"].iter().any(|name| dir.join(name).is_file());
        let mut is_past_root = false;
        let within = module.ancestors().take_while(|dir| !std::mem::replace(&mut is_past_root, is_root(dir)));
        let path = within.map(|dir| dir.join("gradle").join("libs.versions.toml")).find(|path| path.is_file())?;
        let text = std::fs::read_to_string(&path).ok()?;
        Some(Self::read(&path, &text))
    }

    pub fn read(path: &Path, text: &str) -> Self {
        let libraries = entries(text, "libraries").filter_map(|(alias, value)| Some((alias, module_of(&value)?))).collect();
        let bundles = entries(text, "bundles").map(|(alias, value)| (alias, quoted(&value).map(str::to_string).collect())).collect();
        Self { path: path.to_path_buf(), libraries, bundles }
    }

    /// The name a build file has for `module` (`group:artifact`): `libs.lombok`.
    pub fn accessor(&self, module: &str) -> Option<String> {
        self.libraries.iter().find(|(_, own)| own == module).map(|(alias, _)| accessor("libs", alias))
    }

    /// Whether the name [`add_library`] would give `artifact` is taken.
    pub fn has_alias(&self, artifact: &str) -> bool {
        let name = new_accessor(artifact);
        self.libraries.iter().any(|(alias, _)| accessor("libs", alias) == name)
    }

    /// Whether `code`, a build file without comments, uses a library called
    /// `artifact`, by itself or in a bundle.
    pub fn is_used(&self, code: &str, artifact: &str) -> bool {
        let is_it = |module: &str| module.rsplit_once(':').is_some_and(|(_, name)| name == artifact);
        self.libraries.iter().filter(|(_, module)| is_it(module)).any(|(alias, _)| {
            let bundles = self.bundles.iter().filter(|(_, aliases)| aliases.contains(alias));
            let mut names = bundles.map(|(bundle, _)| accessor("libs.bundles", bundle)).chain([accessor("libs", alias)]);
            names.any(|name| names_whole(code, &name))
        })
    }
}

/// `text`, a version catalog, with a library for `module` under the alias
/// `artifact`. `None` when it has one.
pub(super) fn add_library(text: &str, module: &str, artifact: &str, version: Option<&str>) -> Option<String> {
    let catalog = Catalog::read(Path::new(""), text);
    if catalog.accessor(module).is_some() {
        return None;
    }
    let newline = line_ending(text);
    let version = version.map(|version| format!(", version = \"{version}\"")).unwrap_or_default();
    let line = format!("{} = {{ module = \"{module}\"{version} }}{newline}", alias_of(artifact));
    let Some(header) = line_starts(text).find(|at| section_at(text, *at) == Some("libraries")) else {
        let gap = if text.is_empty() || text.ends_with('\n') { "" } else { newline };
        return Some(format!("{text}{gap}{newline}[libraries]{newline}{line}"));
    };
    // After the section's last entry: blank lines before the next one stay there.
    let mut at = text.len();
    let mut end = header;
    for start in line_starts(text).filter(|start| *start >= header) {
        let own = text[start..].split_inclusive('\n').next().unwrap_or_default();
        if start > header && section_at(text, start).is_some() {
            break;
        }
        if !own.trim().is_empty() {
            end = start + own.len();
        }
    }
    if end < at {
        at = end;
    }
    let gap = if text[..at].ends_with('\n') { "" } else { newline };
    Some(format!("{}{gap}{line}{}", &text[..at], &text[at..]))
}

/// The accessor of the library [`add_library`] adds.
pub(super) fn new_accessor(artifact: &str) -> String {
    accessor("libs", &alias_of(artifact))
}

/// `artifact` as an alias, which takes no dots.
fn alias_of(artifact: &str) -> String {
    artifact.replace('.', "-")
}

fn accessor(of: &str, alias: &str) -> String {
    format!("{of}.{}", alias.replace(['-', '_'], "."))
}

/// Whether `code` has `name` and no longer one that begins with it.
fn names_whole(code: &str, name: &str) -> bool {
    code.match_indices(name).any(|(at, _)| {
        let before = code[..at].chars().next_back();
        let is_part = |c: char| c.is_alphanumeric() || c == '_' || c == '.';
        let rest = &code[at + name.len()..];
        // `libs.lombok.get()` is that library too.
        let goes_on = rest.starts_with(|c: char| c.is_alphanumeric() || c == '_') || rest.starts_with('.') && !rest.starts_with(".get()");
        !before.is_some_and(is_part) && !goes_on
    })
}

fn line_starts(text: &str) -> impl Iterator<Item = usize> {
    std::iter::once(0).chain(text.match_indices('\n').map(|(at, _)| at + 1)).filter(|at| *at < text.len())
}

/// The name of the section whose header is the line at `at`.
fn section_at(text: &str, at: usize) -> Option<&str> {
    let line = text[at..].lines().next()?.trim();
    line.strip_prefix('[')?.split_once(']').map(|(name, _)| name.trim())
}

/// The entries of `section`, each value on one line even where a list goes over
/// several.
fn entries<'a>(text: &'a str, section: &str) -> impl Iterator<Item = (String, String)> + use<'a> {
    let mut found: Vec<(String, String)> = Vec::new();
    let mut is_in = false;
    let mut is_open = false;
    for line in text.lines() {
        let line = line.split_once(" #").map_or(line, |(line, _)| line).trim();
        if line.starts_with('#') {
            continue;
        }
        if let (true, Some((_, value))) = (is_open, found.last_mut()) {
            value.push_str(line);
            is_open = !line.contains(']');
            continue;
        }
        if line.starts_with('[') {
            is_in = section_at(line, 0) == Some(section);
            continue;
        }
        if let (true, Some((alias, value))) = (is_in, line.split_once('=')) {
            is_open = value.contains('[') && !value.contains(']');
            found.push((alias.trim().trim_matches('"').to_string(), value.trim().to_string()));
        }
    }
    found.into_iter()
}

fn quoted(value: &str) -> impl Iterator<Item = &str> {
    value.split(['"', '\'']).skip(1).step_by(2)
}

/// `group:artifact` of a library's entry, in any of the ways to write one.
fn module_of(value: &str) -> Option<String> {
    let assigned = |key: &str| {
        value.match_indices(key).find_map(|(at, _)| {
            let is_whole = value[..at].ends_with(['{', ' ', ',']);
            quoted(value[at + key.len()..].trim_start().strip_prefix('=').filter(|_| is_whole)?).next()
        })
    };
    if let Some(module) = assigned("module") {
        return Some(module.to_string());
    }
    if let (Some(group), Some(name)) = (assigned("group"), assigned("name")) {
        return Some(format!("{group}:{name}"));
    }
    let mut parts = quoted(value).next().filter(|_| !value.starts_with('{'))?.split(':');
    Some(format!("{}:{}", parts.next()?, parts.next()?))
}

#[cfg(test)]
#[path = "catalog_test.rs"]
mod catalog_test;
