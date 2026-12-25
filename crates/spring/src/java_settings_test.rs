use std::path::{Path, PathBuf};
use std::process::Command;

use fg_extension::{CommandSpec, ProjectSettingKind};

use super::*;

/// A project folder whose saved settings are `settings` (a JSON object).
fn project(settings: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join(".foxgarden")).unwrap();
    std::fs::write(
        dir.path().join(PROJECT_CONFIG_FILE),
        format!(r#"{{"runtime_release": 17, "settings": {settings}}}"#),
    )
    .unwrap();
    dir
}

/// A folder that says it is a JDK of `version`.
fn fake_jdk(version: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("release"), format!("IMPLEMENTOR=\"x\"\nJAVA_VERSION=\"{version}\"\n")).unwrap();
    dir
}

#[test]
fn without_a_project_file_nothing_is_set_and_commands_are_left_alone() {
    let dir = tempfile::tempdir().unwrap();
    let settings = JavaSettings::load(dir.path());
    assert!(settings.is_default());
    assert_eq!(settings.java_program(), PathBuf::from("java"));
    assert_eq!(settings.jdtls_settings(), None);
    assert!(settings.jdtls_workspace_args(dir.path(), false).is_empty());
    for tool in [MAVEN, GRADLE] {
        let command = CommandSpec::new(tool, dir.path()).arg("compile");
        assert_eq!(settings.apply(tool, command.clone()), command);
    }
}

#[test]
fn a_project_with_lombok_has_a_server_workspace_of_its_own() {
    let dir = project("{}");
    let plain = JavaSettings::default();
    let args = plain.jdtls_workspace_args(dir.path(), true);
    assert_eq!(args[0], "-data");
    assert_eq!(args, plain.jdtls_workspace_args(dir.path(), true), "the same one each time");
    let leveled = JavaSettings {
        level: Some(17),
        ..Default::default()
    };
    let workspaces = [
        &args[1],
        &leveled.jdtls_workspace_args(dir.path(), true)[1],
        &leveled.jdtls_workspace_args(dir.path(), false)[1],
    ];
    assert_eq!(workspaces.iter().collect::<std::collections::HashSet<_>>().len(), 3, "{workspaces:?}");
}

#[test]
fn each_folder_jdtls_is_started_on_has_a_workspace_of_its_own() {
    let dir = project("{}");
    let settings = JavaSettings { level: Some(17), ..Default::default() };
    let workspace = |server_root: Option<PathBuf>| {
        let ctx = fg_extension::ServerStartContext {
            project_root: Some(dir.path().to_path_buf()),
            server_root,
            ..Default::default()
        };
        crate::jdtls::jdtls_start(&ctx, Path::new("java"), &[], None, &settings).args
    };
    let billing = Some(dir.path().join("billing"));
    assert_ne!(workspace(None), workspace(billing.clone()));
    assert_ne!(workspace(Some(dir.path().join("orders"))), workspace(billing));
}

#[test]
fn every_setting_is_read_from_the_project_file() {
    let jdk = fake_jdk("21.0.3");
    let dir = project(&format!(
        r#"{{"java.jdk": "{}", "java.language_level": "17", "java.annotation_processing": "off",
            "java.processor_path": "libs/gen.jar", "java.processor_options": "-Aa=1 'b=x y'"}}"#,
        jdk.path().display()
    ));
    assert_eq!(
        JavaSettings::load(dir.path()),
        JavaSettings {
            jdk: Some(jdk.path().to_path_buf()),
            level: Some(17),
            annotation_processing: Some(false),
            processor_path: vec![dir.path().join("libs/gen.jar")],
            processor_options: vec!["a=1".to_string(), "b=x y".to_string()],
        }
    );
}

#[test]
fn a_jdk_that_is_not_here_and_values_that_make_no_sense_are_ignored() {
    let dir = project(r#"{"java.jdk": "/no/such/jdk", "java.language_level": "soon", "java.annotation_processing": 3}"#);
    assert!(JavaSettings::load(dir.path()).is_default());
    std::fs::write(dir.path().join(PROJECT_CONFIG_FILE), "not json").unwrap();
    assert!(JavaSettings::load(dir.path()).is_default());
}

#[test]
fn a_maven_module_uses_the_settings_of_the_project_above_it() {
    let dir = project(r#"{"java.language_level": "21"}"#);
    let module = dir.path().join("api");
    std::fs::create_dir(&module).unwrap();
    std::fs::write(module.join("pom.xml"), "<project/>").unwrap();
    assert!(
        JavaSettings::load_for_maven_module(&module).is_default(),
        "a folder above that is no Maven project is not this module's project"
    );
    std::fs::write(dir.path().join("pom.xml"), "<project/>").unwrap();
    assert_eq!(JavaSettings::load_for_maven_module(&module).level, Some(21));
}

#[test]
fn maven_gets_the_level_and_processing_as_properties_and_the_jdk_as_java_home() {
    let jdk = fake_jdk("21.0.3");
    let settings = JavaSettings {
        jdk: Some(jdk.path().to_path_buf()),
        level: Some(17),
        annotation_processing: Some(false),
        ..Default::default()
    };
    let command = settings.apply(MAVEN, CommandSpec::new("mvn", "/p").arg("-B").arg("compile"));
    assert_eq!(
        command.args,
        [
            "-Dmaven.compiler.release=17",
            "-Dmaven.compiler.source=17",
            "-Dmaven.compiler.target=17",
            "-Dmaven.compiler.proc=none",
            "-B",
            "compile"
        ]
    );
    assert_eq!(command.env, [("JAVA_HOME".to_string(), jdk.path().display().to_string())]);
}

#[test]
fn processing_is_asked_for_in_full_only_from_a_javac_that_knows_the_word() {
    let with = |version: &str| {
        let jdk = fake_jdk(version);
        JavaSettings {
            jdk: Some(jdk.path().to_path_buf()),
            annotation_processing: Some(true),
            ..Default::default()
        }
        .maven_args()
    };
    assert_eq!(with("25.0.1"), ["-Dmaven.compiler.proc=full"]);
    assert!(with("17.0.4").is_empty());
}

#[test]
fn a_quote_in_a_processor_option_stays_inside_its_groovy_string() {
    let settings = JavaSettings {
        processor_options: vec![r"a='$x\".to_string()],
        ..Default::default()
    };
    let script = settings.gradle_init_script().unwrap();
    assert!(script.contains(r"def processorOptions = ['-Aa=\'$x\\']"), "{script}");
    assert!(!script.contains("__"), "every placeholder is filled: {script}");
}

#[test]
fn jdtls_reads_the_level_from_a_maven_settings_profile() {
    let file = maven_settings_file(&[("maven.compiler.release", "21".to_string())]);
    assert!(file.contains("<maven.compiler.release>21</maven.compiler.release>"));
    assert!(file.contains("<activeByDefault>true</activeByDefault>"));
}

#[test]
fn a_cached_file_is_named_after_its_content() {
    let dir = tempfile::tempdir().unwrap();
    let first = cached_file(dir.path(), "gradle", "one");
    assert_eq!(cached_file(dir.path(), "gradle", "one"), first);
    assert_ne!(cached_file(dir.path(), "gradle", "two"), first);
    assert_eq!(std::fs::read_to_string(&first).unwrap(), "one");
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 2, "no staging file is left");
}

#[test]
fn processor_path_and_options_are_offered_for_gradle_only() {
    for setting in contributions() {
        let maven = setting.build_tool_ids.iter().any(|tool| tool == MAVEN);
        assert_eq!(maven, setting.kind != ProjectSettingKind::Text, "{}", setting.id);
    }
}

/// Only Java 21 compiles this.
const PATTERN_SWITCH: &str = "package a;\npublic class M {\n  static String f(Object o) { return switch (o) { \
                              case Integer i -> \"int\"; default -> \"other\"; }; }\n}\n";

fn installed_jdk(major: u32) -> PathBuf {
    crate::scan_installed_runtimes()
        .into_iter()
        .find(|runtime| runtime.major == major)
        .unwrap_or_else(|| panic!("no JDK {major} on this machine"))
        .path
}

fn write(root: &Path, name: &str, text: &str) {
    let path = root.join(name);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn compile(tool: &str, root: &Path) -> (bool, String) {
    let spec = crate::build_tools::command(tool, root, fg_extension::BuildTask::Compile).unwrap();
    let output = spec.to_command().output().unwrap();
    let text = format!("{}{}", String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr));
    (output.status.success(), text)
}

/// The class file format a build left, as a Java release.
fn compiled_for(class: &Path) -> u32 {
    let bytes = std::fs::read(class).unwrap();
    u32::from(u16::from_be_bytes([bytes[6], bytes[7]])) - 44
}

#[test]
#[ignore = "runs a real gradle; needs JDK 17 and 21"]
fn a_real_gradle_build_honors_the_settings_over_its_toolchain() {
    let dir = project("{}");
    let root = dir.path();
    write(root, "settings.gradle", "rootProject.name = 'g'\n");
    write(
        root,
        "build.gradle",
        "plugins { id 'java' }\njava { toolchain { languageVersion = JavaLanguageVersion.of(17) } }\n\
         tasks.withType(JavaCompile) { doLast { println \"ARGS ${options.compilerArgs} PATH ${options.annotationProcessorPath?.files}\" } }\n",
    );
    write(root, "src/main/java/a/M.java", PATTERN_SWITCH);
    assert!(!compile(GRADLE, root).0, "the toolchain alone is Java 17");

    let set = |settings: String| write(root, PROJECT_CONFIG_FILE, &format!(r#"{{"settings": {settings}}}"#));
    let class = root.join("build/classes/java/main/a/M.class");
    let jdk = installed_jdk(21).display().to_string();

    set(r#"{"java.language_level": "21"}"#.to_string());
    let (ok, text) = compile(GRADLE, root);
    assert!(ok, "{text}");
    assert_eq!(compiled_for(&class), 21);

    write(root, "src/main/java/a/M.java", "package a;\npublic class M {}\n");
    set(format!(
        r#"{{"java.jdk": "{jdk}", "java.processor_path": "libs", "java.processor_options": "a=1"}}"#
    ));
    let (ok, text) = compile(GRADLE, root);
    assert!(ok, "{text}");
    assert_eq!(compiled_for(&class), 17, "another JDK does not change the declared level");
    assert!(text.contains("-Aa=1") && text.contains(&root.join("libs").display().to_string()), "{text}");

    set(r#"{"java.annotation_processing": "off"}"#.to_string());
    let (ok, text) = compile(GRADLE, root);
    assert!(ok && text.contains("-proc:none"), "{text}");
}

#[test]
#[ignore = "runs a real mvn; needs JDK 21"]
fn a_real_maven_build_honors_the_settings_over_its_pom() {
    let dir = project("{}");
    let root = dir.path();
    write(
        root,
        "pom.xml",
        r#"<project xmlns="http://maven.apache.org/POM/4.0.0"><modelVersion>4.0.0</modelVersion>
<groupId>a</groupId><artifactId>m</artifactId><version>1</version>
<properties><maven.compiler.release>17</maven.compiler.release></properties>
<build><plugins><plugin><artifactId>maven-compiler-plugin</artifactId><version>3.13.0</version></plugin></plugins></build>
</project>"#,
    );
    write(root, "src/main/java/a/M.java", PATTERN_SWITCH);
    let jdk = installed_jdk(21).display().to_string();
    let set = |settings: String| write(root, PROJECT_CONFIG_FILE, &format!(r#"{{"settings": {settings}}}"#));

    set(format!(r#"{{"java.jdk": "{jdk}"}}"#));
    assert!(!compile(MAVEN, root).0, "the POM alone is Java 17");
    set(format!(
        r#"{{"java.jdk": "{jdk}", "java.language_level": "21", "java.annotation_processing": "off"}}"#
    ));
    let (ok, text) = compile(MAVEN, root);
    assert!(ok, "{text}");
    assert_eq!(compiled_for(&root.join("target/classes/a/M.class")), 21);
    assert!(crate::maven::maven_classpath(root).is_ok());
}

#[test]
fn a_process_this_extension_runs_gets_the_same_options() {
    let settings = JavaSettings {
        level: Some(21),
        ..Default::default()
    };
    let mut process = Command::new("mvn");
    settings.apply_to_process(MAVEN, &mut process);
    assert_eq!(process.get_args().count(), 3);
}
