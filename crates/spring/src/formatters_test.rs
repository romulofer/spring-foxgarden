use super::*;

fn project(files: &[(&str, &str)]) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    for (name, text) in files {
        let path = dir.path().join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    dir
}

#[test]
fn a_project_is_formatted_by_what_its_build_names() {
    let plain = project(&[("build.gradle.kts", "plugins { java }")]);
    assert_eq!(formatter(JAVA, plain.path(), &plain.path().join("A.java")), None);
    assert_eq!(formatter(KOTLIN, plain.path(), &plain.path().join("A.kt")), None);

    let ktlint = project(&[("build.gradle.kts", "plugins { id(\"org.jlleitschuh.gradle.ktlint\") version \"14.0.0\" }")]);
    assert!(formatter(KOTLIN, ktlint.path(), &ktlint.path().join("app/src/A.kt")).is_some());
    let by_style = project(&[(".editorconfig", "[*.kt]\nktlint_code_style = ktlint_official\n")]);
    assert!(uses_ktlint(by_style.path(), &by_style.path().join("A.kt")));

    for build in ["spotless { java { googleJavaFormat() } }", "id 'com.github.sherter.google-java-format'"] {
        let google = project(&[("build.gradle", build)]);
        assert!(google_build(google.path(), &google.path().join("src/A.java")).is_some(), "{build}");
    }
    let palantir = project(&[("build.gradle", "spotless { java { palantirJavaFormat() } }")]);
    assert_eq!(google_build(palantir.path(), &palantir.path().join("A.java")), None);
}

#[test]
fn the_version_the_build_names_is_taken() {
    let jars = |versions: &[&str]| versions.iter().map(|version| (version.to_string(), PathBuf::from(version))).collect::<Vec<_>>();
    let (formatters, guavas) = (jars(&["1.22.0", "2.0.0"]), jars(&["33.0.0-jre", "33.8.0-android"]));
    let of = |build: &str| google_jars(build, &formatters, &guavas).map(|[formatter, guava]| (formatter.display().to_string(), guava.display().to_string()));
    assert_eq!(of("googleJavaFormat('1.22.0')").unwrap(), ("1.22.0".to_string(), "33.0.0-jre".to_string()));
    assert_eq!(of("googleJavaFormat()").unwrap().0, "2.0.0");
    assert_eq!(google_jars("", &formatters, &[]), None);
}

fn run(command: &CommandSpec, text: &str) -> (Option<i32>, String) {
    use std::io::Write;
    use std::process::Stdio;
    let mut child = command.to_command().stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    child.stdin.take().unwrap().write_all(text.as_bytes()).unwrap();
    let output = child.wait_with_output().unwrap();
    (output.status.code(), String::from_utf8(output.stdout).unwrap())
}

/// `FOXGARDEN_KTLINT` is the program, of any version.
#[test]
#[ignore = "needs ktlint; set FOXGARDEN_KTLINT to its program"]
fn a_real_ktlint_writes_only_the_code() {
    let dir = project(&[(".editorconfig", "root = true\n[*.kt]\nindent_size = 2\n"), ("src/A.kt", "")]);
    let program = PathBuf::from(std::env::var("FOXGARDEN_KTLINT").unwrap());
    let command = ktlint(&dir.path().join("src/A.kt"), Some(program)).unwrap();
    let (code, written) = run(&command, "package a\n\nclass   Foo {\n    val x_y  = 1\n}\n");
    assert!(code == Some(0) || command.fine_exit_codes.contains(&code.unwrap()), "{code:?}");
    assert_eq!(written, "package a\n\nclass Foo {\n  val x_y = 1\n}\n");
}

/// `FOXGARDEN_GOOGLE_JAVA_FORMAT` is a folder with its jar and Guava's.
#[test]
#[ignore = "needs google-java-format; set FOXGARDEN_GOOGLE_JAVA_FORMAT to the folder of its jars"]
fn a_real_google_java_format_runs_from_its_jars() {
    let folder = std::env::var("FOXGARDEN_GOOGLE_JAVA_FORMAT").unwrap();
    let jars: Vec<PathBuf> = std::fs::read_dir(folder).unwrap().map(|entry| entry.unwrap().path()).collect();
    let java = compiler_home(&installed_jdk_homes()).unwrap().join("bin/java");
    let command = with_jars(CommandSpec::new(java, "."), &jars).args(["--aosp", "--assume-filename=A.java", "-"]);
    assert_eq!(run(&command, "class A{int a;}").1, "class A {\n    int a;\n}\n");
}
