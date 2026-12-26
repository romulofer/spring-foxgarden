//! Lombok: the annotations it has, and its Java agent for jdt.ls. Lombok
//! generates constructors, accessors and the like inside the compiler, so
//! jdt.ls only sees them when Lombok runs as a Java agent in the server's own
//! JVM; without it every `@Data` getter or `@AllArgsConstructor` constructor
//! is reported as undefined. The agent is the project's own dependency, taken
//! from the local Maven or Gradle cache: nothing is downloaded or bundled
//! here.

use std::path::{Path, PathBuf};

use crate::local_jars::{gradle_user_home, local_jars_in, maven_repository};

/// Lombok's annotations by their qualified names: what completion offers after
/// an `@`, and what the missing dependency fix recognizes without an import.
pub(crate) const ANNOTATIONS: &[&str] = &[
    "lombok.AllArgsConstructor",
    "lombok.Builder",
    "lombok.Cleanup",
    "lombok.Data",
    "lombok.EqualsAndHashCode",
    "lombok.Getter",
    "lombok.NoArgsConstructor",
    "lombok.NonNull",
    "lombok.RequiredArgsConstructor",
    "lombok.Setter",
    "lombok.Singular",
    "lombok.SneakyThrows",
    "lombok.Synchronized",
    "lombok.ToString",
    VALUE,
    "lombok.With",
    "lombok.experimental.Accessors",
    "lombok.experimental.FieldDefaults",
    "lombok.experimental.FieldNameConstants",
    "lombok.experimental.SuperBuilder",
    "lombok.experimental.UtilityClass",
    "lombok.extern.apachecommons.CommonsLog",
    "lombok.extern.jackson.Jacksonized",
    "lombok.extern.java.Log",
    "lombok.extern.log4j.Log4j2",
    "lombok.extern.slf4j.Slf4j",
];

/// Spring has an annotation of this simple name too; `is_value` tells which
/// one is written.
pub(crate) const VALUE: &str = "lombok.Value";

/// Those of `ANNOTATIONS` whose simple name other libraries use too.
pub(crate) const SHARED_ANNOTATIONS: &[&str] = &[VALUE, "lombok.NonNull"];

/// Whether the `@Value` at `byte` is written like Lombok's, which marks a
/// class; Spring's always says which value (`@Value("${port}")`).
pub(crate) fn is_value(source: &str, byte: usize) -> bool {
    let after = source[byte..].trim_start_matches('@').trim_start_matches("Value").trim_start();
    after.strip_prefix('(').is_none_or(|arguments| arguments.trim_start().starts_with("staticConstructor"))
}

/// Build files whose text names the Lombok dependency (or a Lombok Gradle
/// plugin such as `io.freefair.lombok`).
const BUILD_FILES: [&str; 3] = ["pom.xml", "build.gradle", "build.gradle.kts"];

/// Directories a module's build file is never in, skipped when looking one
/// level below the project root.
const NOT_MODULE_DIRS: [&str; 5] = ["target", "build", "node_modules", "src", "out"];

/// What a project needs from Lombok, as far as jdt.ls is concerned.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum LombokAgent {
    /// The project does not use Lombok.
    NotUsed,
    /// The project uses Lombok but no jar is in a local cache yet (a fresh
    /// project whose dependencies were never downloaded).
    Missing,
    /// The jar to pass as `-javaagent`.
    Found(PathBuf),
}

/// The Lombok agent for `project_root`, looked up in the machine's own Maven
/// and Gradle caches.
pub(crate) fn lombok_agent(project_root: &Path) -> LombokAgent {
    lombok_agent_in(project_root, maven_repository().as_deref(), gradle_user_home().as_deref())
}

pub(crate) fn lombok_agent_in(project_root: &Path, maven_repo: Option<&Path>, gradle_home: Option<&Path>) -> LombokAgent {
    if !declares_lombok(project_root) {
        return LombokAgent::NotUsed;
    }
    let jars = local_jars_in("org.projectlombok", "lombok", maven_repo, gradle_home);
    jars.into_iter().next_back().map_or(LombokAgent::Missing, |(_, jar)| LombokAgent::Found(jar))
}

/// Whether a build file at `project_root`, or one level below it (a
/// multi-module project's modules), names Lombok.
fn declares_lombok(project_root: &Path) -> bool {
    if build_files_mention_lombok(project_root) {
        return true;
    }
    let Ok(entries) = std::fs::read_dir(project_root) else {
        return false;
    };
    entries.flatten().any(|entry| {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        !name.starts_with('.')
            && !NOT_MODULE_DIRS.contains(&name.as_ref())
            && entry.file_type().is_ok_and(|t| t.is_dir())
            && build_files_mention_lombok(&entry.path())
    })
}

fn build_files_mention_lombok(dir: &Path) -> bool {
    BUILD_FILES
        .iter()
        .filter_map(|name| std::fs::read_to_string(dir.join(name)).ok())
        .any(|text| text.contains("lombok"))
}

#[cfg(test)]
#[path = "lombok_test.rs"]
mod lombok_test;
