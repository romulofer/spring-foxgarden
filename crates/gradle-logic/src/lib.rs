//! What a module's build file leaves to the project's own build logic
//! (`PLAN.md` Track 30).
//!
//! Large projects write their Gradle plugins and helper functions once, in
//! `buildSrc` or in a build taken in with `includeBuild("build-logic")`, and a
//! module's build file is then no more than `plugins { id("app.library") }`:
//! neither the multiplatform plugin nor the targets are named in it. The code
//! it uses is found by name, as text, without running Gradle: a script plugin
//! by its file, a plugin class by its registration, a function by its call, and
//! from there what these use in turn.

use std::cell::OnceCell;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

mod script;
mod targets;
mod tasks;

pub use targets::{Kind, NATIVE_PREFIXES, Target, capitalized, targets, test_task_lines};
pub use tasks::declared_tasks;

/// How deep below a build's root its sources are looked for: enough for
/// `convention/src/main/kotlin/com/example/gradle/targets`.
const MAX_DEPTH: usize = 10;

/// Directories without sources of their own.
const SKIPPED: [&str; 2] = ["build", "out"];

const BUILD_FILES: [&str; 2] = ["build.gradle.kts", "build.gradle"];

/// What the build file of a module that makes Gradle plugins has.
const MAKES_PLUGINS: [&str; 3] = ["kotlin-dsl", "gradle-plugin", "gradlePlugin"];

/// Whether `file` is a module's build file.
pub fn is_build_file(file: &Path) -> bool {
    file.file_name().and_then(|name| name.to_str()).is_some_and(|name| BUILD_FILES.contains(&name))
}

/// The code of `module`'s own build file.
fn build_file(module: &Path) -> Option<String> {
    text_of_first(module, BUILD_FILES).map(|text| without_comments(&text))
}

/// The build logic of one project, read when a module first needs it.
pub struct BuildLogic<'a> {
    project_root: &'a Path,
    builds: OnceCell<Vec<PathBuf>>,
    catalog: OnceCell<Vec<(String, String)>>,
    parts: OnceCell<Vec<Part>>,
}

/// A piece of build logic and the text another piece uses it by.
struct Part {
    used_by: Use,
    code: String,
}

enum Use {
    /// A plugin's id, and its names in the version catalogs' accessors.
    Plugin { id: String, accessors: Vec<String> },
    /// A function's, a class's or a property's name.
    Name(String),
}

/// The ids of the multiplatform plugin, the older one last.
const MULTIPLATFORM_IDS: [&str; 2] = ["org.jetbrains.kotlin.multiplatform", "kotlin-multiplatform"];

impl<'a> BuildLogic<'a> {
    pub fn new(project_root: &'a Path) -> Self {
        Self { project_root, builds: OnceCell::new(), catalog: OnceCell::new(), parts: OnceCell::new() }
    }

    /// Whether `dir` is the root of a build of its own, `buildSrc` or an
    /// included one. What is in there is no module of the project: its tasks are
    /// not the project's.
    pub fn is_other_build(&self, dir: &Path) -> bool {
        self.builds().iter().any(|build| build == dir)
    }

    fn builds(&self) -> &[PathBuf] {
        self.builds.get_or_init(|| builds_of(self.project_root))
    }

    /// The code of `module`'s build file, followed by that of the build logic it
    /// uses. `None` where neither applies the multiplatform plugin.
    pub fn multiplatform_build(&self, module: &Path) -> Option<String> {
        let all = self.with_what_it_uses(build_file(module)?);
        self.applies_multiplatform(&all).then_some(all)
    }

    /// Whether `module` applies the multiplatform plugin. Build logic is read only
    /// where the module's own build file does not tell.
    pub fn is_multiplatform(&self, module: &Path) -> bool {
        self.names_multiplatform(module) || self.multiplatform_build(module).is_some()
    }

    /// Whether the build file of `module` itself applies the multiplatform plugin.
    pub fn names_multiplatform(&self, module: &Path) -> bool {
        build_file(module).is_some_and(|own| self.applies_multiplatform(&own))
    }

    /// Whether `code` applies the multiplatform plugin, by its id, by Kotlin's
    /// `kotlin("multiplatform")` or by its name in a version catalog. A root build
    /// file may only name its version (`apply false`), and Compose's plugin is
    /// called multiplatform as well, in a module that is not.
    fn applies_multiplatform(&self, code: &str) -> bool {
        code.lines().filter(|line| !line.contains("apply false")).any(|line| {
            let is_quoted = |name: &str| ['"', '\'', '`'].iter().any(|quote| line.contains(&format!("{quote}{name}{quote}")));
            is_quoted("multiplatform")
                || MULTIPLATFORM_IDS.iter().any(|id| is_quoted(id))
                || self.names_multiplatform_of_a_catalog(line)
        })
    }

    fn names_multiplatform_of_a_catalog(&self, line: &str) -> bool {
        if !line.contains("plugins.") && !line.contains("findPlugin") {
            return false;
        }
        let of_the_catalog = self.catalog().iter().filter(|(_, id)| *id == MULTIPLATFORM_IDS[0]);
        // The catalog may be another file, or come from elsewhere.
        let plain = line.to_lowercase().replace(['.', '-', '_'], "");
        plain.contains("kotlinmultiplatform") || of_the_catalog.into_iter().any(|(accessor, _)| has_word(line, accessor))
    }

    fn catalog(&self) -> &[(String, String)] {
        self.catalog.get_or_init(|| catalog_plugins(self.project_root))
    }

    /// The Gradle path of the module in `dir`: `:libs:core`, empty for the root's.
    /// That of another build's module begins with the name of the build.
    pub fn project_path(&self, dir: &Path) -> Option<String> {
        let other = self.builds().iter().find(|build| dir.starts_with(build));
        let relative = dir.strip_prefix(other.and_then(|build| build.parent()).unwrap_or(self.project_root)).ok()?;
        Some(relative.iter().filter_map(|part| part.to_str()).map(|part| format!(":{part}")).collect())
    }

    fn with_what_it_uses(&self, own: String) -> String {
        let parts = self.parts.get_or_init(|| parts_of(self.project_root, self.builds(), self.catalog()));
        let mut used = BTreeSet::new();
        let mut all = own.clone();
        let mut unread = vec![own];
        while let Some(code) = unread.pop() {
            for (index, part) in parts.iter().enumerate() {
                if !used.contains(&index) && part.used_by.is_in(&code) {
                    used.insert(index);
                    all.push('\n');
                    all.push_str(&part.code);
                    unread.push(part.code.clone());
                }
            }
        }
        all
    }
}

impl Use {
    fn is_in(&self, code: &str) -> bool {
        match self {
            Self::Plugin { id, accessors } => {
                ['"', '\'', '`'].iter().any(|quote| code.contains(&format!("{quote}{id}{quote}")))
                    || accessors.iter().any(|accessor| has_word(code, accessor))
            }
            Self::Name(name) => has_word(code, name),
        }
    }
}

/// Whether `code` has `word` with no more of a name on either side of it.
fn has_word(code: &str, word: &str) -> bool {
    let is_word = |c: char| c.is_alphanumeric() || c == '_';
    code.match_indices(word).any(|(at, _)| {
        !code[..at].ends_with(is_word) && !code[at + word.len()..].starts_with(is_word)
    })
}

/// Every part of the build logic of the project at `root`, which is in `builds`.
fn parts_of(root: &Path, builds: &[PathBuf], catalog: &[(String, String)]) -> Vec<Part> {
    let plugin = |id: String| {
        let accessors = catalog.iter().filter(|(_, of)| *of == id).map(|(accessor, _)| accessor.clone()).collect();
        Use::Plugin { id, accessors }
    };
    let mut parts = Vec::new();
    for file in builds.iter().flat_map(|build| logic_sources(root, build)) {
        let Ok(text) = std::fs::read_to_string(&file) else { continue };
        let code = without_comments(&text);
        let name = file.file_name().and_then(|name| name.to_str()).unwrap_or_default();
        if BUILD_FILES.contains(&name) {
            parts.extend(registered_plugins(&code).into_iter().map(|(id, class)| Part { used_by: plugin(id), code: class }));
        } else if let Some(name) = name.strip_suffix(".gradle.kts").or_else(|| name.strip_suffix(".gradle")) {
            let package = code.lines().find_map(|line| line.trim().strip_prefix("package "));
            let id = package.map_or_else(|| name.to_string(), |package| format!("{}.{name}", package.trim()));
            parts.push(Part { used_by: plugin(id), code });
        } else {
            parts.extend(declarations(&code).into_iter().map(|(name, code)| Part { used_by: Use::Name(name), code }));
        }
    }
    parts
}

/// The builds whose code the project's build files can use: `buildSrc`, and
/// those its settings include.
fn builds_of(root: &Path) -> Vec<PathBuf> {
    let settings = text_of_first(root, ["settings.gradle.kts", "settings.gradle"]).unwrap_or_default();
    let settings = without_comments(&settings);
    let included = settings.split("includeBuild").skip(1).filter_map(|rest| quoted(rest.lines().next()?));
    let mut builds: Vec<PathBuf> = std::iter::once("buildSrc").chain(included).map(|name| root.join(name)).collect();
    builds.retain(|build| build.is_dir() && build != root);
    builds.dedup();
    builds
}

/// The files of `build` that a build file of the project at `root` can use: all
/// of `buildSrc`, and of an included build only the modules that make plugins. It
/// may be a library taken in with its sources, thousands of files.
fn logic_sources(root: &Path, build: &Path) -> Vec<PathBuf> {
    let mut files = sources(build);
    if build != root.join("buildSrc") {
        let modules: Vec<PathBuf> = files
            .iter()
            .filter(|file| BUILD_FILES.iter().any(|name| file.ends_with(name)))
            .filter(|file| std::fs::read_to_string(file).is_ok_and(|text| MAKES_PLUGINS.iter().any(|mark| text.contains(mark))))
            .filter_map(|file| file.parent().map(Path::to_path_buf))
            .collect();
        files.retain(|file| modules.iter().any(|module| file.starts_with(module)));
    }
    files
}

/// The Kotlin and Gradle files of `build`, in the order of their paths.
fn sources(build: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut pending = vec![(build.to_path_buf(), 0)];
    while let Some((dir, depth)) = pending.pop() {
        for entry in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            // Not through a link, which may lead back up.
            if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                if depth < MAX_DEPTH && !name.starts_with('.') && !SKIPPED.contains(&name.as_str()) {
                    pending.push((path, depth + 1));
                }
            } else if [".kt", ".kts", ".gradle"].iter().any(|end| name.ends_with(end)) && !name.starts_with("settings.") {
                found.push(path);
            }
        }
    }
    found.sort();
    found
}

/// The plugins a build file registers (`gradlePlugin { }`): each one's id and
/// the name of its class.
fn registered_plugins(code: &str) -> Vec<(String, String)> {
    let mut found = Vec::new();
    let mut id = None;
    for line in code.lines().map(str::trim) {
        // On one line or two, in either order: `id = ".."; implementationClass = ".."`.
        if let Some(value) = assigned(line, "id") {
            id = Some(value.to_string());
        }
        if let Some(class) = assigned(line, "implementationClass")
            && let Some(id) = id.clone()
        {
            found.push((id, class.rsplit('.').next().unwrap_or(class).to_string()));
        }
    }
    found
}

/// The string `line` gives the property `name`.
fn assigned<'a>(line: &'a str, name: &str) -> Option<&'a str> {
    line.match_indices(name).find_map(|(at, _)| {
        let is_whole = !line[..at].ends_with(|c: char| c.is_alphanumeric() || c == '_');
        let value = line[at + name.len()..].trim_start().strip_prefix('=').map(str::trim_start);
        value.filter(|value| is_whole && value.starts_with(['"', '\''])).and_then(quoted)
    })
}

/// The first string in `text`.
fn quoted(text: &str) -> Option<&str> {
    let start = text.find(['"', '\''])?;
    let quote = text[start..].chars().next()?;
    text[start + 1..].split_once(quote).map(|(value, _)| value)
}

/// The plugins of the project's version catalog: the accessor of each after
/// `libs.` (`plugins.app.library` for `app-library`), and its id.
fn catalog_plugins(root: &Path) -> Vec<(String, String)> {
    let text = std::fs::read_to_string(root.join("gradle").join("libs.versions.toml")).unwrap_or_default();
    let lines = text.lines().map(str::trim).skip_while(|line| *line != "[plugins]").skip(1);
    lines
        .take_while(|line| !line.starts_with('['))
        .filter_map(|line| {
            let (alias, plugin) = line.split_once('=')?;
            let id = assigned(plugin, "id").or_else(|| quoted(plugin)?.split(':').next())?;
            Some((format!("plugins.{}", alias.trim().replace(['-', '_'], ".")), id.to_string()))
        })
        .collect()
}

/// The top-level declarations of a Kotlin file by their names, each with its
/// own code: one begins at a line that is not indented and starts with a word,
/// and goes on to the next.
fn declarations(code: &str) -> Vec<(String, String)> {
    let mut found: Vec<(String, String)> = Vec::new();
    for line in code.lines() {
        if line.starts_with(|c: char| c.is_alphabetic()) {
            if let Some(name) = declared_name(line) {
                found.push((name.to_string(), String::new()));
            } else if line.starts_with("import ") || line.starts_with("package ") {
                continue;
            }
        }
        if let Some((_, code)) = found.last_mut() {
            code.push_str(line);
            code.push('\n');
        }
    }
    found
}

/// The name of the function, class, object or property `line` declares.
fn declared_name(line: &str) -> Option<&str> {
    let is_word = |c: char| c.is_alphanumeric() || c == '_';
    let mut rest = line;
    loop {
        let (word, after) = rest.split_once(' ')?;
        rest = after.trim_start();
        match word {
            "fun" | "val" | "var" => break,
            "class" | "object" => return rest.split(|c| !is_word(c)).next().filter(|name| !name.is_empty()),
            _ if word.chars().all(char::is_alphabetic) => {}
            _ => return None,
        }
    }
    // `<T> Project.name(`: the last name before the parameters or the type.
    let end = rest.find(['(', ':', '=', '{']).unwrap_or(rest.len());
    let name = rest[..end].trim_end().rsplit(|c| !is_word(c)).next()?;
    (!name.is_empty()).then_some(name)
}

/// The text of the first of `names` there is in `dir`.
fn text_of_first(dir: &Path, names: [&str; 2]) -> Option<String> {
    names.iter().find_map(|name| std::fs::read_to_string(dir.join(name)).ok())
}

/// `text` without the lines that are comments.
fn without_comments(text: &str) -> String {
    let is_comment = |line: &str| ["//", "/*", "*"].iter().any(|mark| line.trim_start().starts_with(mark));
    text.lines().filter(|line| !is_comment(line)).flat_map(|line| [line, "\n"]).collect()
}

#[cfg(test)]
#[path = "lib_test.rs"]
mod lib_test;
