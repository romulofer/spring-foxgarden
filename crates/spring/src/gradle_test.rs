use super::*;

#[cfg(not(windows))]
#[test]
fn gradle_command_prefers_a_real_gradlew_over_the_bare_binary() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("gradlew"), "#!/bin/sh\n").unwrap();
    let cmd = gradle_command(dir.path());
    assert_eq!(cmd.get_program(), dir.path().join("gradlew").as_os_str());
}

#[cfg(not(windows))]
#[test]
fn gradle_command_falls_back_to_the_bare_binary_with_no_wrapper_present() {
    let dir = tempfile::tempdir().unwrap();
    let cmd = gradle_command(dir.path());
    assert_eq!(cmd.get_program(), crate::build_tools::GRADLE_ON_PATH);
}

#[cfg(windows)]
#[test]
fn gradle_command_prefers_a_real_gradlew_bat_over_the_bare_binary() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("gradlew.bat"), "@echo off\r\n").unwrap();
    let cmd = gradle_command(dir.path());
    assert_eq!(cmd.get_program(), dir.path().join("gradlew.bat").as_os_str());
}

#[cfg(windows)]
#[test]
fn gradle_command_falls_back_to_the_bare_binary_with_no_wrapper_present() {
    let dir = tempfile::tempdir().unwrap();
    let cmd = gradle_command(dir.path());
    assert_eq!(cmd.get_program(), crate::build_tools::GRADLE_ON_PATH);
}

#[cfg(windows)]
#[test]
fn gradle_command_ignores_a_unix_only_gradlew_with_no_bat_counterpart() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("gradlew"), "#!/bin/sh\n").unwrap();
    let cmd = gradle_command(dir.path());
    assert_eq!(cmd.get_program(), crate::build_tools::GRADLE_ON_PATH);
}

/// Real output captured this session running `gradle_classpaths`
/// end-to-end (a genuine real-process invocation, not just this parser
/// in isolation) against a minimal real single-module Gradle project
/// (`plugins { id 'java' }`, one `implementation
/// 'commons-io:commons-io:2.14.0'` dependency) — confirmed the resolved
/// path is a real, existing jar in the local Gradle module cache before
/// being trusted for this fixture.
const REAL_CLASSPATH_OUTPUT: &str = r#"
FOXGARDEN_CP_JSON_BEGIN
{"path":":","compile":["/home/user/.gradle/caches/modules-2/files-2.1/commons-io/commons-io/2.14.0/a4c6e1f6c196339473cd2e1b037f0eb97c62755b/commons-io-2.14.0.jar"],"runtime":["/home/user/.gradle/caches/modules-2/files-2.1/commons-io/commons-io/2.14.0/a4c6e1f6c196339473cd2e1b037f0eb97c62755b/commons-io-2.14.0.jar"]}
FOXGARDEN_CP_JSON_END
"#;

#[test]
fn parses_real_captured_classpath_output() {
    let classpaths = parse_classpath_output(REAL_CLASSPATH_OUTPUT).unwrap();
    assert_eq!(classpaths.len(), 1);
    assert_eq!(classpaths[0].path, ":");
    assert_eq!(
        classpaths[0].compile,
        vec![PathBuf::from(
            "/home/user/.gradle/caches/modules-2/files-2.1/commons-io/commons-io/2.14.0/\
                 a4c6e1f6c196339473cd2e1b037f0eb97c62755b/commons-io-2.14.0.jar"
        )]
    );
    assert_eq!(classpaths[0].compile, classpaths[0].runtime);
}

#[test]
fn a_project_with_no_jvm_configurations_at_all_is_simply_absent() {
    // Mirrors what CLASSPATH_INIT_SCRIPT itself does for a non-JVM
    // module (a `frontend` subproject with no JVM dependencies, for instance):
    // no block is printed for it at all, rather than an empty-lists one
    // — nothing for this parser to special-case, just confirming an
    // empty dump parses to an empty list rather than an error.
    assert!(parse_classpath_output("").unwrap().is_empty());
}

#[test]
fn a_reply_with_outputs_carries_them_and_an_older_one_without_has_none() {
    let with = "FOXGARDEN_CP_JSON_BEGIN\n{\"path\":\":\",\"compile\":[],\"runtime\":[\"/d.jar\"],\"outputs\":[\"/p/build/classes/kotlin/jvm/main\",\"/p/build/processedResources/jvm/main\"]}\nFOXGARDEN_CP_JSON_END\n";
    let parsed = parse_classpath_output(with).unwrap();
    assert_eq!(
        parsed[0].outputs,
        vec![PathBuf::from("/p/build/classes/kotlin/jvm/main"), PathBuf::from("/p/build/processedResources/jvm/main")]
    );
    assert!(parse_classpath_output(REAL_CLASSPATH_OUTPUT).unwrap()[0].outputs.is_empty());
}

#[test]
fn a_failure_is_told_by_what_went_wrong() {
    let stderr = "\nFAILURE: Build failed with an exception.\n\n* What went wrong:\nCould not resolve all files.\n> No cached version.\n\n* Try:\n> Run with --info\n";
    assert_eq!(what_went_wrong(stderr), "Could not resolve all files.\n> No cached version.");
    assert_eq!(what_went_wrong("ERROR: JAVA_HOME is not set\n"), "ERROR: JAVA_HOME is not set");
}
