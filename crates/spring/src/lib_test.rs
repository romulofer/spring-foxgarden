use fg_extension::{DebugAttach, Extension, GrammarSource, Registry};

use super::{JAVA, JDK, KOTLIN, SpringExtension, detect_major_version_at};

use crate::installed_jdks::{java_command, java_major_version, jdk_home_candidates, version_hint};
use crate::java_debugger::find_debug_plugin_jar;
use crate::jdtls::jdtls_start;
use crate::server_pins::java_debug_plugin_file_name;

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
    std::fs::write(home.join("bin").join(crate::installed_jdks::JAVA), b"#!/bin/sh\n").unwrap();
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
        Some(on_path.join("bin").join(crate::installed_jdks::JAVA)),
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
    assert_eq!(java_command("/opt/jdk21"), std::path::Path::new("/opt/jdk21/bin").join(crate::installed_jdks::JAVA));
}

#[test]
fn detecting_a_nonexistent_binary_is_an_error_not_a_panic() {
    assert!(detect_major_version_at(std::path::Path::new("/does/not/exist/bin/java")).is_err());
}

#[test]
fn java_debug_is_greeted_with_the_token_it_answered_with() {
    assert_eq!(crate::java_debugger::start_options(), r#""{\"protocolVersion\":2}""#);
    let address = |answer: &str| SpringExtension.debug_adapter_address("java", answer);
    let found = address(r#"{"host":"127.0.0.1","port":33267,"authToken":"aB3","protocolVersion":2}"#).unwrap();
    assert_eq!((found.port, found.greeting.as_str()), (33267, "JavaDebug-Auth: aB3\r\n\r\n"));
    // An older one answers with the port alone, which needs no reading.
    for other in ["33267", r#"{"port":33267}"#, r#"{"port":33267,"authToken":"a\r\nb"}"#] {
        assert_eq!(address(other), None, "{other}");
    }
}

#[test]
fn java_debug_is_told_the_project_of_a_program_only_where_there_are_several() {
    let folder = |path: &str, project: &str| serde_json::json!({ "path": path, "projectName": project });
    let answer = |folders: &[serde_json::Value]| serde_json::json!({ "status": true, "data": folders }).to_string();
    let (web, core) = (folder("/shop/web/src/main/java", "web"), folder("/shop/core/src/main/java", "core"));
    let project = |answer: &str, file: &str| SpringExtension.debug_project_of("java", answer, std::path::Path::new(file));
    let both = answer(&[web.clone(), core]);
    assert_eq!(project(&both, "/shop/core/src/main/java/shop/Main.java").as_deref(), Some("core"));
    assert_eq!(project(&both, "/shop/other/Main.java"), None);
    assert_eq!(project(&answer(&[web]), "/shop/web/src/main/java/shop/Main.java"), None);
    assert_eq!(project("null", "/shop/web/src/main/java/shop/Main.java"), None);

    let attach = DebugAttach { host: "127.0.0.1".to_string(), port: 1, source_roots: Vec::new(), project: Some("core".to_string()) };
    let arguments: serde_json::Value = serde_json::from_str(&SpringExtension.debug_attach_arguments("java", &attach).unwrap()).unwrap();
    assert_eq!(arguments["projectName"], "core");
}

#[test]
fn java_debug_attaches_to_the_address_it_is_given_and_names_no_project() {
    let attach = DebugAttach { host: "127.0.0.1".to_string(), port: 45871, project: None, source_roots: vec!["/tmp/a".into()] };
    let json = SpringExtension
        .debug_attach_arguments("java", &attach)
        .expect("java is this extension's adapter");
    let args: serde_json::Value = serde_json::from_str(&json).unwrap();

    assert_eq!(args["request"], "attach");
    assert_eq!(args["hostName"], "127.0.0.1");
    assert_eq!(args["port"], 45871);
    assert!(args["projectName"].is_null(), "a wrong name would narrow the source lookup to nothing");
    assert!(SpringExtension.debug_attach_arguments("lldb", &attach).is_none());
}

#[test]
fn a_log_points_text_is_escaped_for_java_debug_and_its_expressions_are_not() {
    let sent = |message| SpringExtension.debug_log_message("java", message).unwrap();

    assert_eq!(sent(r#"say "{a + "b"}" at 5% in C:\new"#), r#"say \"{a + "b"}\" at 5%% in C:\\new"#);
    assert_eq!(sent("{a % 2}{b}"), "{a % 2}{b}");
    // Without an expression it is no format string.
    assert_eq!(sent(r#"5% "done" {"#), r#"5% \"done\" {"#);
    assert!(SpringExtension.debug_log_message("lldb", "x").is_none());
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

/// Emptied, `target/classes` would lack the classes Kotlin's compiler wrote, also
/// while a debugged program starts.
#[test]
fn jdtls_leaves_what_other_compilers_wrote() {
    let start = jdtls_start(&Default::default(), std::path::Path::new("java"), &[], None, &Default::default());
    let options: serde_json::Value = serde_json::from_str(&start.initialization_options.unwrap()).unwrap();
    let file = options["settings"]["java"]["settings"]["url"].as_str().unwrap();
    assert_eq!(std::fs::read_to_string(file).unwrap(), "org.eclipse.jdt.core.builder.cleanOutputFolder=ignore\n");
}

/// The java-debug jar jdt.ls' install fetched sits at the top of the install
/// directory, two levels above the `bin/jdtls` launcher.
#[test]
fn the_debug_plugin_is_found_beside_the_installed_jdtls() {
    let dir = tempfile::tempdir().unwrap();
    let launcher = dir.path().join("bin").join("jdtls");
    let jar = dir.path().join(java_debug_plugin_file_name());
    std::fs::write(&jar, b"PK").unwrap();
    let legacy = dir.path().join("legacy.jar");
    std::fs::write(&legacy, b"PK").unwrap();

    assert_eq!(find_debug_plugin_jar(&launcher, Some(&legacy)), Some(jar));
}

/// A jdt.ls installed by a build that embedded the jar has none beside it;
/// that build wrote the jar to the old cache, which still serves.
#[test]
fn an_older_install_falls_back_to_the_jar_an_earlier_build_wrote() {
    let dir = tempfile::tempdir().unwrap();
    let launcher = dir.path().join("bin").join("jdtls");
    let legacy = dir.path().join("legacy.jar");
    std::fs::write(&legacy, b"PK").unwrap();

    assert_eq!(find_debug_plugin_jar(&launcher, Some(&legacy)), Some(legacy.clone()));
    std::fs::write(&legacy, "version https://git-lfs.github.com/spec/v1\n").unwrap();
    assert_eq!(find_debug_plugin_jar(&launcher, Some(&legacy)), None, "a pointer to it is not the jar");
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
        crate::jdtls::jdtls_runtimes(&ctx, settings)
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
    crate::jdtls::merge_json(&mut java, serde_json::json!({ "configuration": { "maven": 2 }, "import": 3 }));
    assert_eq!(
        java,
        serde_json::json!({ "configuration": { "runtimes": [], "maven": 2 }, "completion": 1, "import": 3 })
    );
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
    crate::installed_jdks::compilers_first(&mut homes);
    assert_eq!(homes, [first.clone(), second, jre.clone()]);
    assert_eq!(crate::jdk_install(first, 21).label, "Java 21");
    assert_eq!(crate::jdk_install(jre, 21).label, "Java 21 (JRE)");
}
