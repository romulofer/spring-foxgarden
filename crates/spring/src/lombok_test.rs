use std::cmp::Ordering;
use std::path::{Path, PathBuf};

use super::*;

const LOMBOK_POM: &str = "<project><dependencies><dependency>\
    <groupId>org.projectlombok</groupId><artifactId>lombok</artifactId>\
    </dependency></dependencies></project>";

fn maven_jar(repo: &Path, version: &str) -> PathBuf {
    let dir = repo.join("org/projectlombok/lombok").join(version);
    std::fs::create_dir_all(&dir).unwrap();
    let jar = dir.join(format!("lombok-{version}.jar"));
    std::fs::write(&jar, b"jar").unwrap();
    jar
}

#[test]
fn a_project_without_lombok_needs_no_agent() {
    let project = tempfile::tempdir().unwrap();
    let repo = tempfile::tempdir().unwrap();
    std::fs::write(project.path().join("pom.xml"), "<project/>").unwrap();
    maven_jar(repo.path(), "1.18.48");
    assert_eq!(lombok_agent_in(project.path(), Some(repo.path()), None), LombokAgent::NotUsed);
}

#[test]
fn a_maven_project_with_lombok_gets_the_newest_cached_jar() {
    let project = tempfile::tempdir().unwrap();
    let repo = tempfile::tempdir().unwrap();
    std::fs::write(project.path().join("pom.xml"), LOMBOK_POM).unwrap();
    maven_jar(repo.path(), "1.18.9");
    let newest = maven_jar(repo.path(), "1.18.48");
    maven_jar(repo.path(), "1.18.42");
    assert_eq!(
        lombok_agent_in(project.path(), Some(repo.path()), None),
        LombokAgent::Found(newest)
    );
}

#[test]
fn a_version_directory_without_its_jar_is_skipped() {
    let project = tempfile::tempdir().unwrap();
    let repo = tempfile::tempdir().unwrap();
    std::fs::write(project.path().join("pom.xml"), LOMBOK_POM).unwrap();
    let present = maven_jar(repo.path(), "1.18.42");
    std::fs::create_dir_all(repo.path().join("org/projectlombok/lombok/1.18.48")).unwrap();
    assert_eq!(
        lombok_agent_in(project.path(), Some(repo.path()), None),
        LombokAgent::Found(present)
    );
}

#[test]
fn lombok_declared_with_nothing_cached_is_missing() {
    let project = tempfile::tempdir().unwrap();
    let repo = tempfile::tempdir().unwrap();
    std::fs::write(project.path().join("pom.xml"), LOMBOK_POM).unwrap();
    assert_eq!(lombok_agent_in(project.path(), Some(repo.path()), None), LombokAgent::Missing);
}

#[test]
fn lombok_declared_only_in_a_module_counts() {
    let project = tempfile::tempdir().unwrap();
    let repo = tempfile::tempdir().unwrap();
    std::fs::write(project.path().join("pom.xml"), "<project><modules><module>api</module></modules></project>").unwrap();
    std::fs::create_dir(project.path().join("api")).unwrap();
    std::fs::write(project.path().join("api/pom.xml"), LOMBOK_POM).unwrap();
    let jar = maven_jar(repo.path(), "1.18.48");
    assert_eq!(lombok_agent_in(project.path(), Some(repo.path()), None), LombokAgent::Found(jar));
}

#[test]
fn a_gradle_project_gets_the_jar_from_the_gradle_cache() {
    let project = tempfile::tempdir().unwrap();
    let gradle_home = tempfile::tempdir().unwrap();
    std::fs::write(
        project.path().join("build.gradle.kts"),
        "dependencies { compileOnly(\"org.projectlombok:lombok\") }",
    )
    .unwrap();
    let dir = gradle_home
        .path()
        .join("caches/modules-2/files-2.1/org.projectlombok/lombok/1.18.48/0a1b2c");
    std::fs::create_dir_all(&dir).unwrap();
    let jar = dir.join("lombok-1.18.48.jar");
    std::fs::write(&jar, b"jar").unwrap();
    assert_eq!(
        lombok_agent_in(project.path(), None, Some(gradle_home.path())),
        LombokAgent::Found(jar)
    );
}

#[test]
fn versions_compare_by_their_numbers_and_a_release_beats_its_qualified_build() {
    assert_eq!(compare_versions("1.18.48", "1.18.9"), Ordering::Greater);
    assert_eq!(compare_versions("1.18.48", "1.18.48-edge"), Ordering::Greater);
    assert_eq!(compare_versions("edge-SNAPSHOT", "1.16.0"), Ordering::Less);
    assert_eq!(compare_versions("1.18.42", "1.18.42"), Ordering::Equal);
}
