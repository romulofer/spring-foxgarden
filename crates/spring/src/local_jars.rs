//! The jars Maven and Gradle keep on this machine: what a project has
//! downloaded once is there, without asking either of them.

use std::path::{Path, PathBuf};

/// Every version of `group:artifact` in either cache with its jar, the newest
/// last.
pub(crate) fn local_jars(group: &str, artifact: &str) -> Vec<(String, PathBuf)> {
    local_jars_in(group, artifact, maven_repository().as_deref(), gradle_user_home().as_deref())
}

pub(crate) fn local_jars_in(group: &str, artifact: &str, maven_repo: Option<&Path>, gradle_home: Option<&Path>) -> Vec<(String, PathBuf)> {
    let mut jars = maven_repo.map(|repo| maven_jars(repo, group, artifact)).unwrap_or_default();
    jars.extend(gradle_home.map(|home| gradle_jars(home, group, artifact)).unwrap_or_default());
    jars.sort_by(|(a, _), (b, _)| compare_versions(a, b));
    jars
}

/// `<repo>/org/projectlombok/lombok/<version>/lombok-<version>.jar`.
fn maven_jars(repo: &Path, group: &str, artifact: &str) -> Vec<(String, PathBuf)> {
    let dir = group.split('.').fold(repo.to_path_buf(), |dir, part| dir.join(part)).join(artifact);
    let jar = |(version, path): (String, PathBuf)| {
        let jar = path.join(format!("{artifact}-{version}.jar"));
        jar.is_file().then_some((version, jar))
    };
    version_dirs(&dir).into_iter().filter_map(jar).collect()
}

/// `<gradle home>/caches/modules-2/files-2.1/org.projectlombok/lombok/<version>/<hash>/lombok-<version>.jar`.
fn gradle_jars(gradle_home: &Path, group: &str, artifact: &str) -> Vec<(String, PathBuf)> {
    let dir = gradle_home.join("caches").join("modules-2").join("files-2.1").join(group).join(artifact);
    let jar = |(version, path): (String, PathBuf)| {
        let file_name = format!("{artifact}-{version}.jar");
        let hashes = std::fs::read_dir(&path).ok()?;
        let jar = hashes.flatten().map(|hash| hash.path().join(&file_name)).find(|jar| jar.is_file())?;
        Some((version, jar))
    };
    version_dirs(&dir).into_iter().filter_map(jar).collect()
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
pub(crate) fn maven_repository() -> Option<PathBuf> {
    home_dir().map(|home| home.join(".m2").join("repository"))
}

/// `GRADLE_USER_HOME`, else `~/.gradle`.
pub(crate) fn gradle_user_home() -> Option<PathBuf> {
    std::env::var_os("GRADLE_USER_HOME")
        .map(PathBuf::from)
        .or_else(|| home_dir().map(|home| home.join(".gradle")))
}

fn home_dir() -> Option<PathBuf> {
    directories::BaseDirs::new().map(|dirs| dirs.home_dir().to_path_buf())
}

#[cfg(test)]
#[path = "local_jars_test.rs"]
mod local_jars_test;
