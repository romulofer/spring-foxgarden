use fg_extension::{DebugLaunch, Extension, GrammarSource, Registry};

use super::{detect_major_version_at, find_debug_plugin_jar, java_debug_plugin_file_name, java_command, java_major_version, jdk_home_candidates, jdtls_start, version_hint, SpringExtension, JAVA, JDK, KOTLIN};

fn registry() -> Registry {
    let mut registry = Registry::new();
    registry.register(Box::new(SpringExtension)).expect("spring must register");
    registry
}

#[test]
fn registers_against_the_editors_own_registry() {
    let registry = registry();
    assert_eq!(registry.extensions().len(), 1);
    assert_eq!(registry.extensions()[0].id, "spring");
}

#[test]
fn recognizes_java_and_kotlin_source_files() {
    let registry = registry();
    let java = registry
        .language_for_path(std::path::Path::new("src/main/java/com/example/Main.java"))
        .expect("a .java file is Java");
    assert_eq!(java.language.id, JAVA);
    assert_eq!(java.language.display_name, "Java");

    let kotlin = registry
        .language_for_path(std::path::Path::new("Main.kt"))
        .expect("a .kt file is Kotlin");
    assert_eq!(kotlin.language.id, KOTLIN);
}

#[test]
fn claims_no_other_file_type() {
    let registry = registry();
    // The extension contributes the JVM languages and nothing else — a YAML
    // file in a Spring project is still the editor's own `file-types`
    // extension's business, not this one's. Asserted because the tempting
    // shortcut (claiming `.yml` here, since Spring reads
    // `application.yml`) would make this extension undroppable.
    for path in ["application.yml", "pom.xml", "Dockerfile", "notes.txt"] {
        assert!(
            registry.language_for_path(std::path::Path::new(path)).is_none(),
            "{path} must not be claimed by the spring extension"
        );
    }
}

/// Both grammars are real parsers, not just declarations: each one parses a
/// snippet of its own language without errors, with its highlight query
/// compiling against it. A query is written against one specific grammar's
/// node names, so the pairing is what can silently rot when either side is
/// bumped — nothing else in either repository checks it.
#[test]
fn every_contributed_grammar_parses_its_language_and_compiles_its_query() {
    let sources = [
        (JAVA, "class Main { void run() { int x = 1; } }"),
        // Kotlin's grammar treats a newline as a statement terminator, so
        // this snippet is written the way real Kotlin is rather than
        // squeezed onto one line like the Java one above.
        (KOTLIN, "class Main {\n    fun run() {\n        val x = 1\n    }\n}\n"),
    ];
    for (language_id, source) in sources {
        let contributions = SpringExtension.contributions();
        let grammar = contributions
            .grammars
            .iter()
            .find(|g| g.language_id == language_id)
            .unwrap_or_else(|| panic!("{language_id} must contribute a grammar"));
        let GrammarSource::Builtin(language_fn) = grammar.source else {
            panic!("{language_id}'s grammar is compiled in, not loaded at runtime");
        };
        let ts: tree_sitter::Language = language_fn.into();

        let mut parser = tree_sitter::Parser::new();
        parser
            .set_language(&ts)
            .unwrap_or_else(|e| panic!("{language_id}'s grammar must load: {e}"));
        let tree = parser.parse(source, None).expect("parse must produce a tree");
        assert!(
            !tree.root_node().has_error(),
            "{language_id} failed to parse its own snippet cleanly"
        );

        let query_source = grammar
            .highlight_query
            .as_ref()
            .unwrap_or_else(|| panic!("{language_id} must contribute a highlight query"));
        tree_sitter::Query::new(&ts, query_source)
            .unwrap_or_else(|e| panic!("{language_id}'s highlight query must compile: {e}"));
    }
}

#[test]
fn contributes_the_jdk_runtime_kind() {
    let runtimes = registry().runtimes();
    assert_eq!(runtimes.len(), 1);
    assert_eq!(runtimes[0].id(), JDK);
    assert_eq!(runtimes[0].display_name(), "JDKs");
    assert_eq!(runtimes[0].contribution.item_name, "JDK");
}

#[test]
fn a_directory_without_a_java_binary_is_not_a_jdk() {
    let dir = tempfile::tempdir().unwrap();
    let error = registry().runtimes()[0].detect(dir.path()).unwrap_err();
    assert!(error.contains("couldn't run"), "{error}");
}

#[test]
fn another_runtime_kinds_ids_are_not_answered() {
    let dir = tempfile::tempdir().unwrap();
    assert!(SpringExtension.detect_runtime("node", dir.path()).is_err());
    assert!(SpringExtension.discover_runtimes("node").is_empty());
}

#[cfg(unix)]
mod fake_jdk {
    use std::path::{Path, PathBuf};

    use super::registry;

    fn fake_jdk(dir: &Path, banner: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let bin = dir.join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        let script = bin.join("java");
        std::fs::write(&script, format!("#!/bin/sh\necho '{banner}' >&2\n")).unwrap();
        let mut perms = std::fs::metadata(&script).unwrap().permissions();
        perms.set_mode(perms.mode() | 0o755);
        std::fs::set_permissions(&script, perms).unwrap();
        wait_until_executable(&script);
        dir.to_path_buf()
    }

    /// Another test thread that forks while this one is writing `script`
    /// carries the write handle into its child until that child execs, and
    /// running the script meanwhile fails with "Text file busy" (ETXTBSY) —
    /// an occasional failure under parallel `cargo test` that has nothing to
    /// do with what the test checks. Runs it until that window has passed.
    fn wait_until_executable(script: &Path) {
        for _ in 0..100 {
            match std::process::Command::new(script).output() {
                Err(err) if err.kind() == std::io::ErrorKind::ExecutableFileBusy => {
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
                _ => return,
            }
        }
    }

    #[test]
    fn detect_records_the_real_detected_version() {
        let dir = tempfile::tempdir().unwrap();
        let home = fake_jdk(dir.path(), "openjdk version \"17.0.4\" 2022-07-19 LTS");

        let install = registry().runtimes()[0].detect(&home).expect("detects a fake JDK 17");

        assert_eq!(install.major_version, 17);
        assert_eq!(install.home, home);
        // The fake home has a `java` and no `javac`.
        assert_eq!(install.label, "Java 17 (JRE)");
    }

    #[test]
    fn detect_reads_the_legacy_one_dot_eight_banner() {
        let dir = tempfile::tempdir().unwrap();
        let home = fake_jdk(dir.path(), "java version \"1.8.0_292\"");

        assert_eq!(registry().runtimes()[0].detect(&home).unwrap().major_version, 8);
    }
}

fn fake_java_home(home: &std::path::Path) {
    std::fs::create_dir_all(home.join("bin")).unwrap();
    std::fs::write(home.join("bin").join("java"), b"#!/bin/sh\n").unwrap();
}

/// Ordering is the whole point of the candidate list: a machine with
/// several JDKs installed must be offered its newest one, and plain
/// lexicographic order would rank `java-8` above `java-21`.
#[test]
fn jdk_home_candidates_rank_a_search_roots_installs_newest_first() {
    let root = tempfile::tempdir().unwrap();
    for name in ["java-8-openjdk", "java-21-openjdk", "java-17-openjdk"] {
        fake_java_home(&root.path().join(name));
    }

    let candidates = jdk_home_candidates(None, None, &[root.path().to_path_buf()]);

    let names: Vec<_> = candidates
        .iter()
        .map(|path| path.file_name().unwrap().to_string_lossy().to_string())
        .collect();
    assert_eq!(names, ["java-21-openjdk", "java-17-openjdk", "java-8-openjdk"]);
}

/// `JAVA_HOME` and `PATH` are what jdt.ls' own launcher would pick, so
/// detection agrees with the machine's configured default whenever that
/// default is new enough — and never offers the same home twice.
#[test]
fn jdk_home_candidates_lead_with_java_home_then_path_and_never_repeat_one() {
    let root = tempfile::tempdir().unwrap();
    let configured = root.path().join("configured");
    let on_path = root.path().join("on-path");
    fake_java_home(&configured);
    fake_java_home(&on_path);

    let candidates = jdk_home_candidates(
        Some(configured.clone()),
        Some(on_path.join("bin").join("java")),
        // The same two homes again, as a search root would find them.
        &[root.path().to_path_buf()],
    );

    assert_eq!(candidates, [configured, on_path]);
}

/// A directory that isn't a JDK at all can't be a candidate, however
/// promising its name — `bin/java` has to actually be there.
#[test]
fn jdk_home_candidates_skip_a_directory_with_no_java_in_it() {
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(root.path().join("java-21-not-really")).unwrap();
    assert!(jdk_home_candidates(None, None, &[root.path().to_path_buf()]).is_empty());
}

/// macOS ships JDKs as bundles, where the home is `Contents/Home` under
/// the install directory rather than the directory itself.
#[test]
fn jdk_home_candidates_understand_the_macos_bundle_layout() {
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("temurin-21.jdk").join("Contents").join("Home");
    fake_java_home(&home);

    assert_eq!(jdk_home_candidates(None, None, &[root.path().to_path_buf()]), [home]);
}

#[test]
fn version_hint_reads_the_major_version_out_of_a_jdk_directory_name() {
    assert_eq!(version_hint("java-21-openjdk-amd64"), 21);
    assert_eq!(version_hint("21.0.11-zulu"), 21);
    assert_eq!(version_hint("temurin-17.jdk"), 17);
    assert_eq!(version_hint("openjdk"), 0);
}

#[test]
fn java_major_version_reads_a_modern_jvm_banner() {
    assert_eq!(java_major_version("openjdk version \"21.0.2\" 2024-01-16 LTS\n"), Some(21));
    assert_eq!(java_major_version("openjdk version \"17.0.4\" 2022-07-19 LTS"), Some(17));
}

/// A Java 8 JVM reports `1.8.0_x`, where the major version is the
/// second component — reading the first would call it "Java 1" and
/// reject every JVM ever with a confusing message.
#[test]
fn java_major_version_reads_a_legacy_jvm_banner() {
    assert_eq!(java_major_version("java version \"1.8.0_292\""), Some(8));
}

#[test]
fn java_major_version_on_unparseable_output_is_none() {
    assert!(java_major_version("no version here").is_none());
    assert!(java_major_version("version \"nonsense\"").is_none());
}

/// Deterministic regardless of this process's own ambient `JAVA_HOME`
/// (real dev machines commonly have one set, e.g. via SDKMAN) — an
/// explicit `java_home` always wins over it.
#[test]
fn java_command_prefers_the_explicit_home_over_java_home_and_path() {
    assert_eq!(java_command("/opt/jdk21"), std::path::Path::new("/opt/jdk21/bin/java"));
}

#[test]
fn detecting_a_nonexistent_binary_is_an_error_not_a_panic() {
    assert!(detect_major_version_at(std::path::Path::new("/does/not/exist/bin/java")).is_err());
}

fn debug_launch(entry_point: &str) -> DebugLaunch {
    DebugLaunch {
        name: "test".to_string(),
        project_name: "demo-app".to_string(),
        project_root: std::path::PathBuf::from("/project"),
        run: fg_extension::RunSpec {
            entry_point: entry_point.to_string(),
            vm_args: "-Xmx128m".to_string(),
            program_args: "foo".to_string(),
            env: vec![("MY_ENV".to_string(), "hello".to_string())],
            working_dir: None,
        },
        working_dir: std::path::PathBuf::from("/projects/demo-app"),
        classpath: vec![
            std::path::PathBuf::from("/projects/demo-app/target/classes"),
            std::path::PathBuf::from("/home/.m2/x.jar"),
        ],
    }
}

#[test]
fn debug_launch_arguments_carry_every_field_the_real_extension_forwards() {
    let json = SpringExtension
        .debug_launch_arguments("java", &debug_launch("com.example.Main"))
        .expect("java is this extension's adapter");
    let args: serde_json::Value = serde_json::from_str(&json).unwrap();

    assert_eq!(args["type"], "java");
    assert_eq!(args["mainClass"], "com.example.Main");
    assert_eq!(args["projectName"], "demo-app");
    assert_eq!(args["cwd"], "/projects/demo-app");
    assert_eq!(
        args["classPaths"],
        serde_json::json!(["/projects/demo-app/target/classes", "/home/.m2/x.jar"])
    );
    assert_eq!(args["modulePaths"], serde_json::json!([]));
    assert_eq!(args["args"], "foo");
    assert_eq!(args["vmArgs"], "-Xmx128m");
    assert_eq!(args["env"]["MY_ENV"], "hello");
    assert_eq!(args["console"], "internalConsole");
}

#[test]
fn debug_launch_arguments_are_declined_for_another_adapter() {
    assert!(SpringExtension.debug_launch_arguments("lldb", &debug_launch("x")).is_none());
}

#[test]
fn jdtls_loads_the_projects_lombok_as_a_java_agent() {
    let ctx = fg_extension::ServerStartContext {
        configured_binary: "/opt/jdtls/bin/jdtls".to_string(),
        ..Default::default()
    };
    let java = std::path::Path::new("/usr/bin/java");
    let jar = std::path::Path::new("/home/u/.m2/repository/org/projectlombok/lombok/1.18.48/lombok-1.18.48.jar");

    let with = jdtls_start(&ctx, java, &[], Some(jar), &Default::default());
    let without = jdtls_start(&ctx, java, &[], None, &Default::default());

    assert_eq!(
        with.args.last().map(String::as_str),
        Some("--jvm-arg=-javaagent:/home/u/.m2/repository/org/projectlombok/lombok/1.18.48/lombok-1.18.48.jar")
    );
    assert!(!without.args.iter().any(|arg| arg.contains("javaagent")));
    assert_ne!(with.restart_key, without.restart_key, "finding Lombok must restart a running jdt.ls");
}

/// The java-debug jar jdt.ls' install fetched sits at the top of the install
/// directory, two levels above the `bin/jdtls` launcher.
#[test]
fn the_debug_plugin_is_found_beside_the_installed_jdtls() {
    let dir = tempfile::tempdir().unwrap();
    let launcher = dir.path().join("bin").join("jdtls");
    let jar = dir.path().join(java_debug_plugin_file_name());
    std::fs::write(&jar, b"jar").unwrap();
    let legacy = dir.path().join("legacy.jar");
    std::fs::write(&legacy, b"jar").unwrap();

    assert_eq!(find_debug_plugin_jar(&launcher, Some(&legacy)), Some(jar));
}

/// A jdt.ls installed by a build that embedded the jar has none beside it;
/// that build wrote the jar to the old cache, which still serves.
#[test]
fn an_older_install_falls_back_to_the_jar_an_earlier_build_wrote() {
    let dir = tempfile::tempdir().unwrap();
    let launcher = dir.path().join("bin").join("jdtls");
    let legacy = dir.path().join("legacy.jar");
    std::fs::write(&legacy, b"jar").unwrap();

    assert_eq!(find_debug_plugin_jar(&launcher, Some(&legacy)), Some(legacy.clone()));
    std::fs::remove_file(&legacy).unwrap();
    assert_eq!(find_debug_plugin_jar(&launcher, Some(&legacy)), None);
}

#[test]
fn a_project_jdk_replaces_jdtls_own_of_that_release_and_becomes_the_default() {
    let home = tempfile::tempdir().unwrap();
    std::fs::write(home.path().join("release"), "JAVA_VERSION=\"21.0.3\"\n").unwrap();
    let runtime = |major: u32| fg_extension::InstalledRuntime {
        major,
        name: format!("JavaSE-{major}"),
        path: std::path::PathBuf::from(format!("/jvm/{major}")),
    };
    let ctx = fg_extension::ServerStartContext {
        installed_runtimes: vec![runtime(17), runtime(21)],
        runtime_release: Some(17),
        ..Default::default()
    };
    let listed = |settings: &crate::java_settings::JavaSettings| -> Vec<(String, bool)> {
        crate::jdtls_runtimes(&ctx, settings)
            .iter()
            .map(|r| (r["path"].as_str().unwrap().to_string(), r["default"].as_bool().unwrap()))
            .collect()
    };
    assert_eq!(listed(&Default::default()), [("/jvm/17".to_string(), true), ("/jvm/21".to_string(), false)]);

    let chosen = crate::java_settings::JavaSettings { jdk: Some(home.path().to_path_buf()), ..Default::default() };
    assert_eq!(
        listed(&chosen),
        [("/jvm/17".to_string(), false), (home.path().display().to_string(), true)]
    );
}

#[test]
fn project_settings_join_jdtls_own_without_replacing_them() {
    let mut java = serde_json::json!({ "configuration": { "runtimes": [] }, "completion": 1 });
    crate::merge_json(&mut java, serde_json::json!({ "configuration": { "maven": 2 }, "import": 3 }));
    assert_eq!(
        java,
        serde_json::json!({ "configuration": { "runtimes": [], "maven": 2 }, "completion": 1, "import": 3 })
    );
}

#[test]
fn a_debug_session_launches_with_the_projects_jdk() {
    let project = tempfile::tempdir().unwrap();
    let jdk = tempfile::tempdir().unwrap();
    let mut launch = debug_launch("com.example.Main");
    launch.project_root = project.path().to_path_buf();
    let java_exec = |launch: &DebugLaunch| {
        let json = SpringExtension.debug_launch_arguments("java", launch).unwrap();
        serde_json::from_str::<serde_json::Value>(&json).unwrap()["javaExec"].clone()
    };
    assert!(java_exec(&launch).is_null(), "java-debug picks one when the project names none");

    std::fs::create_dir(project.path().join(".foxgarden")).unwrap();
    std::fs::write(
        project.path().join(fg_extension::PROJECT_CONFIG_FILE),
        serde_json::json!({ "settings": { "java.jdk": jdk.path() } }).to_string(),
    )
    .unwrap();
    assert_eq!(java_exec(&launch), jdk.path().join("bin").join("java").display().to_string());
}

#[test]
fn a_jre_is_listed_after_the_jdks_and_says_what_it_is() {
    let dir = tempfile::tempdir().unwrap();
    let [jre, first, second] = ["jre", "first", "second"].map(|name| dir.path().join(name));
    for home in [&first, &second] {
        std::fs::create_dir_all(home.join("bin")).unwrap();
        std::fs::write(home.join("bin/javac"), "").unwrap();
    }
    let mut homes = vec![jre.clone(), first.clone(), second.clone()];
    crate::compilers_first(&mut homes);
    assert_eq!(homes, [first.clone(), second, jre.clone()]);
    assert_eq!(crate::jdk_install(first, 21).label, "Java 21");
    assert_eq!(crate::jdk_install(jre, 21).label, "Java 21 (JRE)");
}
