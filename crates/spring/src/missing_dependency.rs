//! Adding the dependency an unresolved `import` comes from to the module's
//! `pom.xml` or Gradle build file: `import lombok.Data;` in a project without
//! Lombok. Also for a well-known name used without any import (`@Data`
//! alone, a test's `assertThat(...)`), which the fix then imports too. A
//! static method of a test library that is there already is only imported.
//!
//! Only libraries whose coordinates are certain are known here (`LIBRARIES`):
//! Lombok, and the Spring Boot starters where Spring Boot manages the
//! versions. The build file is edited as text, so its comments and layout
//! stay as they are.

mod build;
mod gradle_edit;
mod libraries;
mod pom_edit;

use std::path::{Path, PathBuf};

use fg_extension::{LocalizedText, ProjectFix};
use crate::java_settings::JavaSettings;
use crate::{JAVA, KOTLIN, annotations, lombok};

use build::GRADLE_FILES;
pub(crate) use build::{Build, Tool};
use gradle_edit::add_to_gradle;
pub(crate) use gradle_edit::without_comments;
use libraries::{
    ANNOTATIONS, FIRST_JAKARTA_BOOT, LIBRARIES, MORE_STATIC_METHODS, SHARED_ANNOTATIONS, STATIC_METHODS, TYPES, Usage,
};
pub(crate) use libraries::{LOMBOK, Library, PROCESSING_OFF_BY_DEFAULT};
use pom_edit::add_to_pom;
pub(crate) use pom_edit::{
    PomLayout, insert_before_end_tag, pom_indent, pom_layout, processing_turned_on, processor_path, splice_all,
};

/// The fix for the unresolved name at `byte` in `file`, when it comes from a
/// library the module does not declare, or the imports of the static methods
/// of that name in the test libraries it does.
pub fn fixes(language_id: &str, file: &Path, source: &str, byte: usize) -> Vec<ProjectFix> {
    if language_id != JAVA && language_id != KOTLIN {
        return Vec::new();
    }
    let imports = static_imports(language_id, file, source, byte);
    if !imports.is_empty() {
        return imports;
    }
    // Before any file is read: most errors are not about a library's name.
    let (path, import) = match imported_name_at(source, byte) {
        Some(path) => (path.to_string(), None),
        None => match well_known_name_at(language_id, source, byte) {
            Some(path) if imports_all_of_its_package(source, &path) => (path, None),
            Some(path) => (path.clone(), Some(path)),
            None => return Vec::new(),
        },
    };
    let Some(library) = library_providing(&path) else {
        return Vec::new();
    };
    // Kotlin code does not see what Lombok generates.
    if library.usage == Usage::AnnotationProcessor && language_id == KOTLIN {
        return Vec::new();
    }
    if library.usage == Usage::Test && !is_test_source(file) {
        return Vec::new();
    }
    let Some(build_file) = file.parent().and_then(module_build_file) else {
        return Vec::new();
    };
    let Ok(text) = std::fs::read_to_string(&build_file) else {
        return Vec::new();
    };
    let Some(build) = Build::around(&build_file, &text) else {
        return Vec::new();
    };
    if import.as_deref().is_some_and(|path| path.starts_with("jakarta."))
        && build.boot_major().is_none_or(|major| major < FIRST_JAKARTA_BOOT)
    {
        return Vec::new();
    }
    if build.declares_test_library_of(&path) {
        return Vec::new();
    }
    let Some(artifact) = build.artifact_to_add(library) else {
        return Vec::new();
    };
    let name = build_file.file_name().unwrap_or_default().to_string_lossy();
    let (mut english, mut portuguese) =
        (format!("Add {artifact} to {name}"), format!("Adicionar {artifact} ao {name}"));
    if let Some(path) = &import {
        let name = name_in_title(path);
        english.push_str(&format!(" and import {name}"));
        portuguese.push_str(&format!(" e importar {name}"));
    }
    vec![ProjectFix {
        id: library.artifact.to_string(),
        title: vec![LocalizedText::new("en-US", &english), LocalizedText::new("pt-BR", &portuguese)],
        file: Some(build_file),
        import,
    }]
}

/// The imports of the static methods called like the one at `byte`, of the
/// test libraries the module declares. jdt.ls has no quick fix for these.
fn static_imports(language_id: &str, file: &Path, source: &str, byte: usize) -> Vec<ProjectFix> {
    if language_id != JAVA || !is_test_source(file) || !is_unqualified_call(source, byte) {
        return Vec::new();
    }
    let Some(name) = name_at(source, byte) else {
        return Vec::new();
    };
    let more = MORE_STATIC_METHODS
        .iter()
        .filter(|(_, methods)| methods.contains(&name))
        .map(|(class, _)| format!("{class}.{name}"));
    let mut paths: Vec<String> = STATIC_METHODS
        .iter()
        .filter(|path| simple_name(path) == name)
        .map(|path| path.to_string())
        .chain(more)
        // `get` and the like mean MockMvc's only next to one.
        .filter(|path| !path.contains("MockMvc") || source.contains("MockMvc"))
        .collect();
    // An error on a name that is imported is about something else.
    let is_imported = |path: &String| {
        imports_all_of_its_package(source, path) || source.lines().filter_map(import_path).any(|import| import == path)
    };
    if paths.is_empty() || paths.iter().any(is_imported) {
        return Vec::new();
    }
    let Some(build) = file.parent().and_then(module_build_file).and_then(|build_file| {
        let text = std::fs::read_to_string(&build_file).ok()?;
        Build::around(&build_file, &text)
    }) else {
        return Vec::new();
    };
    paths.retain(|path| {
        let declared = library_providing(path).is_some_and(|library| build.declares(library.artifact) == Some(true));
        declared || build.declares_test_library_of(path)
    });
    let short = |path: &str| class_and_method(path).to_string();
    let titles: Vec<String> = paths
        .iter()
        .map(|path| {
            let is_shared = paths.iter().filter(|other| short(other) == short(path)).count() > 1;
            if is_shared { path.clone() } else { short(path) }
        })
        .collect();
    paths
        .into_iter()
        .zip(titles)
        .map(|(path, title)| ProjectFix {
            id: "static-import".to_string(),
            title: vec![
                LocalizedText::new("en-US", &format!("Import {title}")),
                LocalizedText::new("pt-BR", &format!("Importar {title}")),
            ],
            file: None,
            import: Some(path),
        })
        .collect()
}

/// `text`, the current text of `fix.file`, with the dependency added. `None`
/// when it already has it, or cannot be edited safely. Also for a fix that
/// names no file, which only imports: `text` is then no build file to touch.
pub fn apply(fix: &ProjectFix, text: &str) -> Option<String> {
    let module = fix.file.as_deref()?.parent()?;
    apply_with(fix, text, JavaSettings::load_for_maven_module(module).compiler_major())
}

/// `apply`, where the build runs on a JDK of release `compiler`.
fn apply_with(fix: &ProjectFix, text: &str, compiler: Option<u32>) -> Option<String> {
    let file = fix.file.as_deref()?;
    let library = LIBRARIES.iter().find(|library| library.artifact == fix.id)?;
    let build = Build::around(file, text)?;
    let artifact = build.artifact_to_add(library)?;
    match build.tool {
        Tool::Maven => add_to_pom(text, library, artifact, &build, compiler),
        Tool::Gradle => add_to_gradle(text, library, artifact, &build, file.extension().is_some_and(|e| e == "kts")),
    }
}

/// The dotted path of the import the name at `byte` stands for: the one on
/// its own line, or the one that brings in the name used there.
fn imported_name_at(source: &str, byte: usize) -> Option<&str> {
    let before = source.get(..byte)?;
    let line_start = before.rfind('\n').map_or(0, |at| at + 1);
    let line = source[line_start..].lines().next()?;
    if let Some(path) = import_path(line) {
        return Some(path);
    }
    let name = name_at(source, byte)?;
    source.lines().filter_map(import_path).find(|path| simple_name(path) == name)
}

/// The name starting at `byte`, or right after an `@` there: jdt.ls's range
/// for an annotation starts at its `@`.
fn name_at(source: &str, byte: usize) -> Option<&str> {
    let rest = source.get(byte..)?.trim_start_matches('@');
    let end = rest.find(|c: char| !c.is_alphanumeric() && c != '_').unwrap_or(rest.len());
    (end > 0).then(|| &rest[..end])
}

/// The qualified name of the well-known annotation, type or static method
/// used at `byte`.
fn well_known_name_at(language_id: &str, source: &str, byte: usize) -> Option<String> {
    let name = name_at(source, byte)?;
    let named = |paths: &[&str]| paths.iter().find(|path| simple_name(path) == name).map(|path| path.to_string());
    let before = source.get(..byte)?;
    // Kotlin's `@field:NotNull`.
    let before = before.strip_suffix(':').map_or(before, |before| before.trim_end_matches(char::is_alphanumeric));
    if source[byte..].starts_with('@') || before.ends_with('@') {
        return named(lombok::ANNOTATIONS)
            .filter(|path| path != lombok::VALUE || lombok::is_value(source, byte))
            .or_else(|| named(ANNOTATIONS))
            .or_else(|| named(SHARED_ANNOTATIONS))
            .or_else(|| annotations::spring_annotation(name).map(str::to_string));
    }
    // Not a member, nor the end of a qualified name.
    if before.trim_end().ends_with('.') {
        return None;
    }
    named(TYPES).or_else(|| named(STATIC_METHODS).filter(|_| language_id == JAVA && is_unqualified_call(source, byte)))
}

/// Whether a method is called at `byte` by its name alone.
fn is_unqualified_call(source: &str, byte: usize) -> bool {
    let (Some(before), Some(name)) = (source.get(..byte), name_at(source, byte)) else {
        return false;
    };
    let is_name = source[byte..].starts_with(name) && !before.trim_end().ends_with('.');
    is_name && source[byte + name.len()..].trim_start().starts_with('(')
}

/// How the fix's title names what it imports: in full where the simple name
/// does not say which one, and a static method with its class.
fn name_in_title(path: &str) -> &str {
    if SHARED_ANNOTATIONS.contains(&path) || lombok::SHARED_ANNOTATIONS.contains(&path) {
        return path;
    }
    if STATIC_METHODS.contains(&path) { class_and_method(path) } else { simple_name(path) }
}

/// `Assertions.fail` of `org.junit.jupiter.api.Assertions.fail`.
fn class_and_method(path: &str) -> &str {
    let class = path.rsplit_once('.').map_or(path, |(class, _)| class);
    &path[class.len() - simple_name(class).len()..]
}

pub(crate) fn simple_name(path: &str) -> &str {
    path.rsplit('.').next().unwrap_or(path)
}

/// Whether `source` has the `import lombok.*` that covers `path`.
fn imports_all_of_its_package(source: &str, path: &str) -> bool {
    let package = path.strip_suffix(simple_name(path)).unwrap_or(path);
    source.lines().filter_map(import_path).any(|import| import.strip_suffix('*') == Some(package))
}

fn import_path(line: &str) -> Option<&str> {
    let path = line.trim_start().strip_prefix("import ")?.trim_start();
    let path = path.strip_prefix("static ").unwrap_or(path).trim_start();
    let end = path.find([';', ' ', '/']).unwrap_or(path.len());
    Some(path[..end].trim_end())
}

/// Whether `path` is in `package` or a subpackage of it.
fn is_in_package(path: &str, package: &str) -> bool {
    path.strip_prefix(package).is_some_and(|rest| rest.starts_with('.'))
}

/// The library with the longest package `path` is in.
fn library_providing(path: &str) -> Option<&'static Library> {
    LIBRARIES
        .iter()
        .filter_map(|library| {
            let longest = library.packages.iter().filter(|package| is_in_package(path, package)).map(|package| package.len()).max()?;
            Some((longest, library))
        })
        .max_by_key(|(length, _)| *length)
        .map(|(_, library)| library)
}

fn is_test_source(file: &Path) -> bool {
    let parts: Vec<_> = file.components().map(|part| part.as_os_str()).collect();
    parts.windows(2).any(|pair| pair[0] == "src" && pair[1] == "test")
}

/// The build file of the module `dir` is in: the nearest one up.
pub(crate) fn module_build_file(dir: &Path) -> Option<PathBuf> {
    dir.ancestors().find_map(build_file_in)
}

fn build_file_in(dir: &Path) -> Option<PathBuf> {
    ["pom.xml"]
        .iter()
        .chain(&GRADLE_FILES)
        .map(|name| dir.join(name))
        .find(|path| path.is_file())
}

fn line_ending(text: &str) -> &'static str {
    if text.contains("\r\n") { "\r\n" } else { "\n" }
}

#[cfg(test)]
#[path = "missing_dependency_test.rs"]
mod missing_dependency_test;
