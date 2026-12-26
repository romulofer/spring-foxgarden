use super::*;

/// A server's folder with its standard library, and a project of `files`.
fn installed(files: &[(&str, &str)]) -> (tempfile::TempDir, PathBuf, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let write = |path: PathBuf, text: &str| {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    };
    for jar in ["kotlin-stdlib-2.1.0.jar", "kotlin-stdlib-common-2.1.0.jar", "other.jar"] {
        write(dir.path().join("server/lib").join(jar), "");
    }
    let root = dir.path().join("it's a project");
    for (path, text) in files {
        write(root.join(path), text);
    }
    let binary = dir.path().join("server/bin/kotlin-language-server");
    (dir, binary, root)
}

fn script_for(files: &[(&str, &str)]) -> String {
    let (_dir, _, root) = installed(files);
    classpath_script(&[PathBuf::from("/lib/kotlin-stdlib-2.1.0.jar")], &root, Path::new("/cache"), &JavaSettings::default())
}

#[test]
fn a_gradle_project_is_asked_for_its_jars_after_the_servers_own_library() {
    let script = script_for(&[("build.gradle.kts", "")]);
    let library = script.find("kotlin-stdlib-2.1.0.jar").unwrap();
    let asked = script.find("foxgardenKotlinClasspath").unwrap();
    assert!(library < asked, "{script}");
    assert!(script.contains("org.gradle.configuration-cache=false"));
}

#[test]
fn every_module_of_a_maven_project_is_asked_without_its_standard_library() {
    let pom = "<project><artifactId>p</artifactId><modules><module>a</module><module>b</module></modules></project>";
    let script = script_for(&[("pom.xml", pom), ("a/pom.xml", "<project/>"), ("b/pom.xml", "<project/>")]);
    assert_eq!(script.matches("dependency:build-classpath").count(), 2, "{script}");
    assert_eq!(script.matches("-DexcludeArtifactIds=kotlin-stdlib,").count(), 2);
}

/// Run as the server does, with a wrapper that answers like Gradle: a folder
/// with a quote and a space in its name, and no trace of our own configuration.
#[cfg(unix)]
#[test]
fn the_script_prints_the_library_and_what_the_build_tells() {
    let wrapper = "#!/bin/sh\necho \"${XDG_CONFIG_HOME:-none} ${JAVA_HOME:-none}\" > asked.txt\necho /repo/a.jar:\necho /repo/b.jar:\necho noise >&2\nexit 1\n";
    let (dir, binary, root) = installed(&[("build.gradle.kts", ""), ("gradlew", wrapper)]);
    ensure_executable(&root.join("gradlew")).unwrap();
    let stdlib = kotlin_stdlib_jars(&dir.path().join("server/lib")).unwrap();
    let script = dir.path().join("classpath");
    std::fs::write(&script, classpath_script(&stdlib, &root, dir.path(), &JavaSettings::default())).unwrap();
    ensure_executable(&script).unwrap();

    let output = std::process::Command::new(&script).env("XDG_CONFIG_HOME", "/ours").env("JAVA_HOME", "/servers-jdk").output().unwrap();

    assert!(output.status.success());
    let printed = String::from_utf8(output.stdout).unwrap();
    let entries: Vec<&str> = printed.split(':').map(str::trim).filter(|entry| !entry.is_empty()).collect();
    let library = dir.path().join("server/lib/kotlin-stdlib-2.1.0.jar");
    assert_eq!(entries, [library.to_str().unwrap(), "/repo/a.jar", "/repo/b.jar"]);
    let seen = std::fs::read_to_string(root.join("asked.txt")).unwrap();
    assert!(!seen.contains("/ours") && !seen.contains("/servers-jdk"), "{seen}{}", binary.display());
}

/// A folder of JDKs, each with the version its `release` file tells, if any.
fn jdks(versions: &[Option<&str>]) -> (tempfile::TempDir, Vec<PathBuf>) {
    let dir = tempfile::tempdir().unwrap();
    let homes = versions.iter().enumerate().map(|(at, version)| {
        let home = dir.path().join(at.to_string());
        std::fs::create_dir_all(&home).unwrap();
        if let Some(version) = version {
            std::fs::write(home.join("release"), format!("IMPLEMENTOR=\"a\"\nJAVA_VERSION=\"{version}\"\n")).unwrap();
        }
        home
    });
    let homes = homes.collect();
    (dir, homes)
}

#[test]
fn the_server_is_started_on_the_first_jdk_whose_version_its_compiler_knows() {
    let (_dir, homes) = jdks(&[Some("26.0.1"), Some("1.8.0_402"), Some("21.0.3"), Some("17.0.4")]);
    assert_eq!(jdk_among(&homes), Ok(Some(homes[2].clone())));
    let start = start_of(PathBuf::from("server"), None, Some(homes[2].clone()));
    assert_eq!(start.env, [("JAVA_HOME".to_string(), homes[2].display().to_string())]);
}

#[test]
fn without_a_jdk_for_the_server_the_user_is_told_which_it_needs() {
    let (_dir, homes) = jdks(&[Some("26.0.1"), Some("25")]);
    assert!(jdk_among(&homes).unwrap_err().contains("Java 11 to 24"));
    // Left to the launcher where nothing is known.
    let (_dir, homes) = jdks(&[Some("26.0.1"), None]);
    assert_eq!(jdk_among(&homes), Ok(None));
    assert_eq!(jdk_among(&[]), Ok(None));
}

#[test]
fn only_our_own_shared_script_is_removed() {
    let dir = tempfile::tempdir().unwrap();
    let script = dir.path().join("kotlin-language-server").join(SCRIPT_NAME);
    std::fs::create_dir_all(script.parent().unwrap()).unwrap();
    let stdlib = [PathBuf::from("/lib/a.jar"), PathBuf::from("/lib/b.jar")];
    let ours = if cfg!(windows) { "@echo off\r\necho /lib/a.jar;/lib/b.jar\r\n" } else { "#!/bin/sh\necho \"/lib/a.jar:/lib/b.jar\"\n" };

    std::fs::write(&script, format!("{ours}echo more\n")).unwrap();
    remove_the_shared_script(dir.path(), &stdlib);
    assert!(script.is_file(), "the user changed it");

    std::fs::write(&script, ours).unwrap();
    remove_the_shared_script(dir.path(), &stdlib);
    assert!(!script.exists());
}

/// Tells where the configuration of a real project was written, and that its
/// script finds the project's jars: `FOXGARDEN_KOTLIN_LANGUAGE_SERVER` is the
/// server's launcher, `FOXGARDEN_KOTLIN_PROJECT` a project with a library.
#[cfg(unix)]
#[test]
#[ignore = "needs a Kotlin project and its build tool"]
fn the_script_finds_the_jars_of_a_real_project() {
    let told = |name: &str| PathBuf::from(std::env::var(name).unwrap_or_else(|_| panic!("set {name}")));
    let start = start_of(told("FOXGARDEN_KOTLIN_LANGUAGE_SERVER"), Some(&told("FOXGARDEN_KOTLIN_PROJECT")), jdk_for_the_server().unwrap());
    let folder = PathBuf::from(&start.env[0].1);
    println!("folder={}", folder.display());
    let output = std::process::Command::new(folder.join("kotlin-language-server/classpath")).output().unwrap();
    let printed = String::from_utf8(output.stdout).unwrap();
    let jars: Vec<&str> = printed.split(':').map(str::trim).filter(|jar| !jar.is_empty()).collect();
    assert!(jars.iter().all(|jar| Path::new(jar).is_file()), "{jars:#?}");
    assert!(jars.iter().any(|jar| !jar.contains("kotlin-stdlib")), "{jars:#?}");
}
