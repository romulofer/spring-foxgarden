//! Lombok: the annotations it has, and its Java agent for jdt.ls. Lombok
//! generates constructors, accessors and the like inside the compiler, so
//! jdt.ls only sees them when Lombok runs as a Java agent in the server's own
//! JVM; without it every `@Data` getter or `@AllArgsConstructor` constructor
//! is reported as undefined. The agent is the project's own dependency, taken
//! from the local Maven or Gradle cache: nothing is downloaded or bundled
//! here.

use std::path::{Path, PathBuf};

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
    let mut jars = Vec::new();
    if let Some(repo) = maven_repo {
        jars.extend(maven_lombok_jars(repo));
    }
    if let Some(home) = gradle_home {
        jars.extend(gradle_lombok_jars(home));
    }
    jars.into_iter()
        .max_by(|(a, _), (b, _)| compare_versions(a, b))
        .map_or(LombokAgent::Missing, |(_, jar)| LombokAgent::Found(jar))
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

/// `<repo>/org/projectlombok/lombok/<version>/lombok-<version>.jar`.
fn maven_lombok_jars(repo: &Path) -> Vec<(String, PathBuf)> {
    let dir = repo.join("org").join("projectlombok").join("lombok");
    version_dirs(&dir)
        .into_iter()
        .filter_map(|(version, path)| {
            let jar = path.join(format!("lombok-{version}.jar"));
            jar.is_file().then_some((version, jar))
        })
        .collect()
}

/// `<gradle home>/caches/modules-2/files-2.1/org.projectlombok/lombok/<version>/<hash>/lombok-<version>.jar`.
fn gradle_lombok_jars(gradle_home: &Path) -> Vec<(String, PathBuf)> {
    let dir = gradle_home
        .join("caches")
        .join("modules-2")
        .join("files-2.1")
        .join("org.projectlombok")
        .join("lombok");
    version_dirs(&dir)
        .into_iter()
        .filter_map(|(version, path)| {
            let file_name = format!("lombok-{version}.jar");
            let hashes = std::fs::read_dir(&path).ok()?;
            hashes
                .flatten()
                .map(|hash| hash.path().join(&file_name))
                .find(|jar| jar.is_file())
                .map(|jar| (version, jar))
        })
        .collect()
}

fn version_dirs(dir: &Path) -> Vec<(String, PathBuf)> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|t| t.is_dir()))
        .map(|entry| (entry.file_name().to_string_lossy().into_owned(), entry.path()))
        .collect()
}

/// Orders versions by their numeric parts (`1.18.48` > `1.18.9`); a release
/// sorts above a qualified build of the same numbers (`1.18.48` >
/// `1.18.48-edge`), and a version with no leading number (`edge-SNAPSHOT`)
/// below every numbered one.
pub(crate) fn compare_versions(a: &str, b: &str) -> std::cmp::Ordering {
    fn key(version: &str) -> (Vec<u64>, bool) {
        let (numbers, qualifier) = version.split_once('-').unwrap_or((version, ""));
        let parts = numbers.split('.').map_while(|part| part.parse().ok()).collect();
        (parts, qualifier.is_empty())
    }
    key(a).cmp(&key(b))
}

/// The local Maven repository: `~/.m2/repository`. A `<localRepository>`
/// set in `settings.xml` is not read.
fn maven_repository() -> Option<PathBuf> {
    home_dir().map(|home| home.join(".m2").join("repository"))
}

/// `GRADLE_USER_HOME`, else `~/.gradle`.
fn gradle_user_home() -> Option<PathBuf> {
    std::env::var_os("GRADLE_USER_HOME")
        .map(PathBuf::from)
        .or_else(|| home_dir().map(|home| home.join(".gradle")))
}

fn home_dir() -> Option<PathBuf> {
    directories::BaseDirs::new().map(|dirs| dirs.home_dir().to_path_buf())
}

#[cfg(test)]
#[path = "lombok_test.rs"]
mod lombok_test;
