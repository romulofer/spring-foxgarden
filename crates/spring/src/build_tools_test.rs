use std::path::PathBuf;

use fg_extension::ProblemSeverity;

use super::*;

#[test]
fn contributes_maven_and_gradle_with_their_own_marker_files() {
    let tools = contributions();
    let maven = tools.iter().find(|t| t.id == MAVEN).unwrap();
    let gradle = tools.iter().find(|t| t.id == GRADLE).unwrap();
    assert_eq!(maven.marker_files, vec!["pom.xml"]);
    assert_eq!(gradle.marker_files, ["build.gradle.kts", "build.gradle", "settings.gradle.kts", "settings.gradle"]);
}

#[cfg(not(windows))]
#[test]
fn maven_program_prefers_a_real_mvnw_over_the_bare_binary() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("mvnw"), "#!/bin/sh\n").unwrap();
    assert_eq!(maven_program(dir.path()), dir.path().join("mvnw"));
}

#[cfg(not(windows))]
#[test]
fn maven_program_falls_back_to_the_bare_binary_with_no_wrapper_present() {
    let dir = tempfile::tempdir().unwrap();
    assert_eq!(maven_program(dir.path()), PathBuf::from(MAVEN_ON_PATH));
}

#[cfg(not(windows))]
#[test]
fn maven_program_for_module_finds_the_wrapper_at_the_multi_module_root() {
    let dir = tempfile::tempdir().unwrap();
    let module = dir.path().join("api");
    std::fs::create_dir(&module).unwrap();
    std::fs::write(dir.path().join("pom.xml"), "<project/>").unwrap();
    std::fs::write(module.join("pom.xml"), "<project/>").unwrap();
    std::fs::write(dir.path().join("mvnw"), "#!/bin/sh\n").unwrap();
    assert_eq!(maven_program_for_module(&module), dir.path().join("mvnw"));
}

#[cfg(not(windows))]
#[test]
fn maven_program_for_module_does_not_look_past_the_last_pom() {
    let dir = tempfile::tempdir().unwrap();
    let project = dir.path().join("project");
    std::fs::create_dir(&project).unwrap();
    std::fs::write(project.join("pom.xml"), "<project/>").unwrap();
    std::fs::write(dir.path().join("mvnw"), "#!/bin/sh\n").unwrap();
    assert_eq!(maven_program_for_module(&project), PathBuf::from(MAVEN_ON_PATH));
}

#[cfg(windows)]
#[test]
fn maven_program_prefers_a_real_mvnw_cmd_over_the_bare_binary() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("mvnw.cmd"), "@echo off\r\n").unwrap();
    assert_eq!(maven_program(dir.path()), dir.path().join("mvnw.cmd"));
}

#[cfg(windows)]
#[test]
fn maven_program_falls_back_to_the_bare_binary_with_no_wrapper_present() {
    let dir = tempfile::tempdir().unwrap();
    assert_eq!(maven_program(dir.path()), PathBuf::from(MAVEN_ON_PATH));
}

#[cfg(windows)]
#[test]
fn maven_program_ignores_a_unix_only_mvnw_with_no_cmd_counterpart() {
    // A wrapper-generated project always ships both `mvnw`/`mvnw.cmd`
    // together, but a hand-rolled or stripped-down one might not —
    // `Command::new`ing the extensionless POSIX script directly would
    // fail outright on Windows (no shebang support), so this must fall
    // back to the bare `mvn` on PATH instead of trying it.
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("mvnw"), "#!/bin/sh\n").unwrap();
    assert_eq!(maven_program(dir.path()), PathBuf::from(MAVEN_ON_PATH));
}

// --- Maven: real `mvn -B compile` output against a deliberately broken
// two-error fixture, captured verbatim (see PLAN.md Track 22 Phase 1) ---

#[test]
fn parses_a_real_maven_compiler_error_line() {
    let line = "[ERROR] /home/user/project/src/main/java/com/example/Foo.java:[5,17] cannot find symbol";
    let problem = parse_output_line(line).unwrap();
    assert_eq!(
        problem.path,
        PathBuf::from("/home/user/project/src/main/java/com/example/Foo.java")
    );
    assert_eq!(problem.line, 5);
    assert_eq!(problem.column, 17);
    assert_eq!(problem.severity, ProblemSeverity::Error);
    assert_eq!(problem.message, "cannot find symbol");
}

#[test]
fn parses_a_real_maven_compiler_warning_line() {
    let line = "[WARNING] /home/user/project/src/main/java/Foo.java:[3,1] some warning text";
    let problem = parse_output_line(line).unwrap();
    assert_eq!(problem.severity, ProblemSeverity::Warning);
    assert_eq!(problem.line, 3);
    assert_eq!(problem.column, 1);
}

#[test]
fn ignores_maven_lines_with_no_source_location() {
    assert!(
        parse_output_line(
            "[ERROR] Failed to execute goal org.apache.maven.plugins:maven-compiler-plugin:3.11.0:compile"
        )
        .is_none()
    );
    assert!(parse_output_line("[ERROR] COMPILATION ERROR : ").is_none());
    assert!(parse_output_line("[ERROR]   symbol:   variable undefinedSymbol").is_none());
}

// --- Gradle: real `gradle --console=plain compileJava` output (plain
// javac shape, no Maven wrapper) ---

#[test]
fn parses_a_real_gradle_javac_error_line() {
    let line = "/home/user/project/src/main/java/com/example/Foo.java:5: error: cannot find symbol";
    let problem = parse_output_line(line).unwrap();
    assert_eq!(
        problem.path,
        PathBuf::from("/home/user/project/src/main/java/com/example/Foo.java")
    );
    assert_eq!(problem.line, 5);
    assert_eq!(problem.column, 1);
    assert_eq!(problem.severity, ProblemSeverity::Error);
    assert_eq!(problem.message, "cannot find symbol");
}

#[test]
fn parses_the_indented_copy_gradles_own_summary_repeats() {
    // The exact 2-space-indented repetition Gradle's own "* What went
    // wrong" section prints for the same error.
    let line = "  /home/user/project/src/main/java/com/example/Foo.java:5: error: cannot find symbol";
    let problem = parse_output_line(line).unwrap();
    assert_eq!(problem.line, 5);
}

#[test]
fn parses_a_real_gradle_javac_warning_line() {
    let line = "/home/user/project/src/main/java/Foo.java:9: warning: some warning text";
    let problem = parse_output_line(line).unwrap();
    assert_eq!(problem.severity, ProblemSeverity::Warning);
}

#[test]
fn ignores_gradle_source_echo_and_caret_lines() {
    assert!(parse_output_line("        int x = undefinedSymbol;").is_none());
    assert!(parse_output_line("                ^").is_none());
    assert!(parse_output_line("  symbol:   variable undefinedSymbol").is_none());
    assert!(parse_output_line("2 errors").is_none());
}

#[test]
fn ignores_plain_prose_lines() {
    assert!(parse_output_line("BUILD FAILED in 3s").is_none());
    assert!(parse_output_line("").is_none());
}

#[test]
fn builds_the_batch_mode_compile_and_test_invocations_each_tool_needs() {
    let dir = tempfile::tempdir().unwrap();
    let maven = command(MAVEN, dir.path(), BuildTask::Compile).unwrap();
    assert_eq!(maven.args, vec!["-B", "compile"]);
    assert_eq!(maven.cwd, dir.path());

    let gradle = command(GRADLE, dir.path(), BuildTask::Test).unwrap();
    assert_eq!(gradle.args, vec!["--console=plain", "--continue", "test"]);

    let rebuilt = |tool| command(tool, dir.path(), BuildTask::Rebuild).unwrap().args;
    assert_eq!(rebuilt(MAVEN), ["-B", "clean", "compile"]);
    assert_eq!(rebuilt(GRADLE)[..2], ["--console=plain", "clean"]);
}

#[test]
fn offers_coverage_for_both_tools() {
    let dir = tempfile::tempdir().unwrap();
    assert!(command(MAVEN, dir.path(), BuildTask::Coverage).is_some());
    let gradle = command(GRADLE, dir.path(), BuildTask::Coverage).unwrap();
    assert_eq!(gradle.args[gradle.args.len() - 2..], ["test", "foxgardenCoverage"]);
}

#[test]
fn knows_nothing_about_a_build_tool_it_does_not_contribute() {
    let dir = tempfile::tempdir().unwrap();
    assert!(command("bazel", dir.path(), BuildTask::Compile).is_none());
    assert!(classes_dir("bazel", dir.path()).is_none());
}

#[test]
fn points_each_tool_at_its_own_compiled_output_directory() {
    let root = Path::new("/project");
    assert_eq!(classes_dir(MAVEN, root).unwrap(), root.join("target").join("classes"));
    assert_eq!(
        classes_dir(GRADLE, root).unwrap(),
        root.join("build").join("classes").join("java").join("main")
    );
}

fn gradle_project(build_file: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("build.gradle.kts"), build_file).unwrap();
    dir
}

fn gradle_compile_args(dir: &tempfile::TempDir) -> Vec<String> {
    command(GRADLE, dir.path(), BuildTask::Compile).unwrap().args
}

#[test]
fn a_plain_gradle_project_compiles_with_compile_java() {
    let dir = gradle_project("plugins { kotlin(\"jvm\") version \"2.4.0\" }\n");
    assert_eq!(gradle_compile_args(&dir), ["--console=plain", "compileJava"]);
}

#[test]
fn a_multiplatform_module_with_a_jvm_target_compiles_through_its_jvm_classes_task() {
    let targets = [("    jvm()", "jvm"), ("    jvm(\"desktop\")", "desktop"), ("    jvm {", "jvm"), ("kotlin { jvm(); iosArm64() }", "jvm")];
    for (target, name) in targets {
        let dir = gradle_project(&format!("plugins {{ kotlin(\"multiplatform\") }}\nkotlin {{\n{target}\n}}\n"));
        assert_eq!(gradle_compile_args(&dir), ["--console=plain".to_string(), format!("{name}MainClasses")], "{target}");
    }
}

#[test]
fn a_multiplatform_module_without_a_jvm_target_keeps_the_default() {
    let dir = gradle_project("plugins { kotlin(\"multiplatform\") }\nkotlin {\n    jvmToolchain(21)\n    iosArm64()\n}\n");
    assert_eq!(gradle_compile_args(&dir), ["--console=plain", "compileJava"]);
}

#[test]
fn an_empty_root_over_multiplatform_modules_compiles_through_their_jvm_classes_task() {
    let dir = gradle_project("plugins { kotlin(\"multiplatform\") apply false }\n");
    for module in ["shared", "composeApp"] {
        std::fs::create_dir_all(dir.path().join(module)).unwrap();
        std::fs::write(
            dir.path().join(module).join("build.gradle.kts"),
            "plugins { kotlin(\"multiplatform\") }\nkotlin {\n    jvm()\n}\n",
        )
        .unwrap();
    }
    assert_eq!(gradle_compile_args(&dir), ["--console=plain", "jvmMainClasses"]);
}

#[test]
fn a_build_directory_is_not_searched_for_modules() {
    let dir = gradle_project("plugins { java }\n");
    std::fs::create_dir_all(dir.path().join("build")).unwrap();
    std::fs::write(dir.path().join("build/build.gradle.kts"), "plugins { kotlin(\"multiplatform\") }\nkotlin { jvm() }\n").unwrap();
    assert_eq!(gradle_compile_args(&dir), ["--console=plain", "compileJava"]);
}

#[test]
fn maven_runs_one_test_through_surefires_filter() {
    let dir = tempfile::tempdir().unwrap();
    let one = test_command(MAVEN, dir.path(), "com.example.CalcTest#adds").unwrap();
    assert_eq!(
        one.args,
        [
            "-B",
            "--fail-at-end",
            "-Dtest=com.example.CalcTest#adds",
            "-Dsurefire.failIfNoSpecifiedTests=false",
            "-DfailIfNoSpecifiedTests=false",
            "test"
        ]
    );
    assert_eq!(one.cwd, dir.path());
    let spaced = test_command(MAVEN, dir.path(), "com.example.CalcTest#subtracts two").unwrap();
    assert_eq!(spaced.args[2], "-Dtest=com.example.CalcTest#subtracts*two");
}

#[test]
fn gradle_writes_the_method_after_a_dot() {
    let dir = tempfile::tempdir().unwrap();
    let one = test_command(GRADLE, dir.path(), "com.example.CalcTest#adds").unwrap();
    assert_eq!(one.args[4..], ["test", "--tests", "com.example.CalcTest.adds"]);
    let class = test_command(GRADLE, dir.path(), "com.example.CalcTest").unwrap();
    assert_eq!(class.args[6], "com.example.CalcTest");
}

#[test]
fn a_gradle_filtered_run_tolerates_modules_without_a_match() {
    let dir = tempfile::tempdir().unwrap();
    let one = test_command(GRADLE, dir.path(), "com.example.CalcTest").unwrap();

    assert_eq!(one.args[..3], ["--console=plain", "--continue", "--init-script"]);
    let script = std::fs::read_to_string(&one.args[3]).expect("the init script is on disk when the command is built");
    assert!(script.contains("filter.failOnNoMatchingTests = false"), "{script}");
    assert!(script.contains("tasks.withType(Test)"), "{script}");
}

#[test]
fn gradle_uses_jvm_test_where_a_multiplatform_module_has_no_test_task() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("build.gradle.kts"),
        "plugins { kotlin(\"multiplatform\") }\nkotlin { jvm() }\n",
    )
    .unwrap();
    let one = test_command(GRADLE, dir.path(), "a.B#c").unwrap();
    assert_eq!(one.args[4], "jvmTest");
}

#[test]
fn a_filtered_test_run_is_not_offered_for_a_tool_it_does_not_own() {
    let dir = tempfile::tempdir().unwrap();
    assert!(test_command("bazel", dir.path(), "a.B").is_none());
    assert!(debug_test_command("bazel", dir.path(), Some("a.B"), 5005).is_none());
}

#[test]
fn a_debugged_test_run_is_the_filtered_one_with_the_jvms_dialing_the_debugger() {
    const AGENT: &str = "-agentlib:jdwp=transport=dt_socket,server=n,suspend=y,address=127.0.0.1:45871";
    let dir = tempfile::tempdir().unwrap();

    let plain = test_command(MAVEN, dir.path(), "a.B#c").unwrap();
    let maven = debug_test_command(MAVEN, dir.path(), Some("a.B#c"), 45871).unwrap().unwrap();
    assert_eq!(maven.args[..plain.args.len()], plain.args);
    assert_eq!(maven.args[plain.args.len()..], [format!("-Dmaven.surefire.debug={AGENT}")]);

    let plain = test_command(GRADLE, dir.path(), "a.B#c").unwrap();
    let gradle = debug_test_command(GRADLE, dir.path(), Some("a.B#c"), 45871).unwrap().unwrap();
    assert_eq!(gradle.args[..plain.args.len()], plain.args);
    assert_eq!(gradle.args[plain.args.len()..], [format!("-Dfoxgarden.test.jvm.option.0={AGENT}")]);
    let script = std::fs::read_to_string(&gradle.args[3]).unwrap();
    assert!(script.contains("System.getProperty('foxgarden.test.jvm.option.' + "), "{script}");
}

#[test]
fn kotlins_compiler_errors_are_read_as_both_tools_print_them() {
    let problem = |line: &str| parse_output_line(line).map(|p| (p.path, p.line, p.column, p.severity, p.message));
    let shop = |path: &str, column, severity, message: &str| Some((PathBuf::from(path), 4, column, severity, message.to_string()));
    let (error, warning) = (ProblemSeverity::Error, ProblemSeverity::Warning);
    assert_eq!(
        problem("[ERROR] /p/src/main/kotlin/Shop.kt: (4, 18) Unresolved reference 'missing'."),
        shop("/p/src/main/kotlin/Shop.kt", 18, error, "Unresolved reference 'missing'.")
    );
    assert_eq!(
        problem("[ERROR] /p/Shop.kt:[4,18] Initializer type mismatch: expected 'Int' (or so)."),
        shop("/p/Shop.kt", 18, error, "Initializer type mismatch: expected 'Int' (or so).")
    );
    assert_eq!(problem("[WARNING] /p/Shop.kt: (4, 2) 'fun g(): Int' is deprecated."), shop("/p/Shop.kt", 2, warning, "'fun g(): Int' is deprecated."));
    assert_eq!(problem("e: file:///my%20p/Shop.kt:4:16 No."), shop("/my p/Shop.kt", 16, error, "No."));
    assert_eq!(problem("e: file:///p/build.gradle.kts:4:16: No."), None, "a position ends in a space");
    assert_eq!(problem("e: file:///p/build.gradle.kts:4:16 No."), shop("/p/build.gradle.kts", 16, error, "No."));
    assert_eq!(problem("w: file:///C:/p/Shop.kt:4:2 Old."), shop("C:/p/Shop.kt", 2, warning, "Old."));
    assert_eq!(problem("see: file:///p/Shop.kt:4:2 there"), None);
    assert_eq!(problem("Shop.kt:4:16: error: No: never."), shop("Shop.kt", 16, error, "No: never."), "kotlinc by itself");
    assert_eq!(problem("at Shop.kt:4:16: error: No."), None);
}

#[test]
fn several_tests_run_at_once() {
    let dir = tempfile::tempdir().unwrap();
    let filter = "a.CalcTest#adds two,a.SetTest";
    let maven = test_command(MAVEN, dir.path(), filter).unwrap();
    assert!(maven.args.iter().any(|arg| arg == "-Dtest=a.CalcTest#adds*two,a.SetTest"), "{:?}", maven.args);
    let gradle = test_command(GRADLE, dir.path(), filter).unwrap();
    assert!(gradle.args.ends_with(&["test", "--tests", "a.CalcTest.adds two", "--tests", "a.SetTest"].map(String::from)), "{:?}", gradle.args);
}

#[test]
fn a_test_run_starts_without_the_reports_of_earlier_ones() {
    for (tool, reports) in [(MAVEN, "module/target/surefire-reports"), (GRADLE, "module/build/test-results/test")] {
        let dir = tempfile::tempdir().unwrap();
        let reports = dir.path().join(reports);
        std::fs::create_dir_all(&reports).unwrap();
        for name in ["TEST-a.CalcTest.xml", "a.CalcTest.txt"] {
            std::fs::write(reports.join(name), "<testsuite><testcase name='a' classname='b'/></testsuite>").unwrap();
        }
        command(tool, dir.path(), BuildTask::Compile);
        assert_eq!(crate::test_report::scan_test_reports(tool, dir.path()).len(), 1);
        command(tool, dir.path(), BuildTask::Test);
        assert!(crate::test_report::scan_test_reports(tool, dir.path()).is_empty());
        assert!(reports.join("a.CalcTest.txt").is_file());
    }
}

#[test]
fn all_tests_are_debugged_without_a_filter() {
    let dir = tempfile::tempdir().unwrap();
    let maven = debug_test_command(MAVEN, dir.path(), None, 45871).unwrap().unwrap();
    assert!(!maven.args.iter().any(|arg| arg.starts_with("-Dtest=")), "{:?}", maven.args);
    assert!(maven.args.iter().any(|arg| arg.starts_with("-Dmaven.surefire.debug=")), "{:?}", maven.args);
    let gradle = debug_test_command(GRADLE, dir.path(), None, 45871).unwrap().unwrap();
    assert!(gradle.args.iter().any(|arg| arg == "test") && !gradle.args.iter().any(|arg| arg == "--tests"), "{:?}", gradle.args);
}

#[test]
fn a_task_is_the_tools_own_command_line_after_the_projects_settings() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join(".foxgarden")).unwrap();
    std::fs::write(dir.path().join(".foxgarden/project.json"), r#"{"settings":{"java.language_level":"21"}}"#).unwrap();
    let arguments = ["clean".to_string(), "verify".to_string()];
    let maven = task_command(MAVEN, dir.path(), &arguments).unwrap();
    assert!(maven.args.ends_with(&["-B".to_string(), "clean".to_string(), "verify".to_string()]), "{:?}", maven.args);
    assert!(maven.args.iter().any(|arg| arg == "-Dmaven.compiler.release=21"), "{:?}", maven.args);
    let gradle = task_command(GRADLE, dir.path(), &arguments).unwrap();
    assert!(gradle.args.ends_with(&["--console=plain".to_string(), "clean".to_string(), "verify".to_string()]), "{:?}", gradle.args);
    assert!(task_command("bazel", dir.path(), &arguments).is_none());
}

#[test]
fn the_tests_jvm_options_join_those_of_the_project_and_of_the_debugger() {
    let dir = tempfile::tempdir().unwrap();
    let options = ["-Xmx300m", "-Dgreet=hi there", "-Dquoted=it's"].map(String::from);
    let with_options = |tool: &str, command| with_test_jvm_options(tool, command, &options).unwrap().unwrap().args;

    let maven = with_options(MAVEN, command(MAVEN, dir.path(), BuildTask::Test).unwrap());
    assert_eq!(maven, ["-B", "--fail-at-end", "test", "-Dmaven.surefire.debug=-Xmx300m '-Dgreet=hi there' \"-Dquoted=it's\""]);
    let debugged = with_options(MAVEN, debug_test_command(MAVEN, dir.path(), None, 45871).unwrap().unwrap());
    let surefire: Vec<_> = debugged.iter().filter(|arg| arg.starts_with("-Dmaven.surefire.debug=")).collect();
    assert_eq!(surefire.len(), 1, "{debugged:?}");
    assert!(surefire[0].starts_with("-Dmaven.surefire.debug=-agentlib:jdwp") && surefire[0].contains(" -Xmx300m '-D"), "{surefire:?}");

    let numbered = |from: usize| -> Vec<String> {
        options.iter().enumerate().map(|(index, option)| format!("-Dfoxgarden.test.jvm.option.{}={option}", from + index)).collect()
    };
    let gradle = with_options(GRADLE, command(GRADLE, dir.path(), BuildTask::Test).unwrap());
    assert_eq!(gradle[..4], ["--console=plain", "--continue", "test", "--init-script"]);
    assert_eq!(gradle[5..], numbered(0));
    let debugged = with_options(GRADLE, debug_test_command(GRADLE, dir.path(), None, 45871).unwrap().unwrap());
    assert!(debugged.ends_with(&numbered(1)), "{debugged:?}");
    assert_eq!(debugged.iter().filter(|arg| *arg == "--init-script").count(), 1, "{debugged:?}");
    assert!(with_test_jvm_options("bazel", CommandSpec::new("bazel", dir.path()), &options).is_none());
}

#[test]
fn a_multiplatform_builds_tests_run_through_the_task_of_each_jvm_target() {
    let dir = tempfile::tempdir().unwrap();
    let module = |name: &str, script: &str| {
        std::fs::create_dir_all(dir.path().join(name)).unwrap();
        std::fs::write(dir.path().join(name).join("build.gradle.kts"), script).unwrap();
    };
    let test_args = || command(GRADLE, dir.path(), BuildTask::Test).unwrap().args[2..].to_vec();
    module("shared", "plugins { kotlin(\"multiplatform\") }\nkotlin {\n    jvmToolchain(21)\n    jvm(\"desktop\") {\n    }\n}\n");
    assert_eq!(test_args(), ["desktopTest"]);
    module("core", "plugins { kotlin(\"multiplatform\") }\nkotlin { jvm() }\n");
    module("server", "plugins { kotlin(\"jvm\") }\n");
    assert_eq!(test_args(), ["desktopTest", "jvmTest"], "the server has no tests");
    assert_eq!(gradle_compile_args(&dir), ["--console=plain", "desktopMainClasses", "jvmMainClasses"]);

    std::fs::create_dir_all(dir.path().join("server/src/test/kotlin")).unwrap();
    assert_eq!(test_args(), ["desktopTest", "jvmTest", "test"]);
    let one = test_command(GRADLE, dir.path(), "a.B#c").unwrap();
    assert_eq!(one.args[4..], ["desktopTest", "--tests", "a.B.c", "jvmTest", "--tests", "a.B.c", "test", "--tests", "a.B.c"]);

    let reports = dir.path().join("shared/build/test-results/desktopTest");
    std::fs::create_dir_all(&reports).unwrap();
    std::fs::write(reports.join("TEST-a.B.xml"), "<testsuite><testcase name='c[desktop]' classname='a.B'/></testsuite>").unwrap();
    assert_eq!(crate::test_report::scan_test_reports(GRADLE, dir.path()).len(), 1);
}

/// A module whose build file only names a plugin of the project's own.
#[test]
fn a_jvm_target_that_build_logic_declares_gives_its_tasks() {
    let dir = tempfile::tempdir().unwrap();
    let write = |path: &str, text: &str| {
        let file = dir.path().join(path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, text).unwrap();
    };
    let test_args = || command(GRADLE, dir.path(), BuildTask::Test).unwrap().args[2..].to_vec();
    write("settings.gradle.kts", "pluginManagement { includeBuild(\"build-logic\") }\ninclude(\":shared\", \":server\")\n");
    write("build.gradle.kts", "");
    write("build-logic/build.gradle.kts", "plugins { `kotlin-dsl` }\n");
    write("build-logic/src/test/kotlin/PluginTest.kt", "class PluginTest\n");
    write(
        "build-logic/src/main/kotlin/app.library.gradle.kts",
        "plugins { id(\"org.jetbrains.kotlin.multiplatform\") }\nkotlin {\n    jvm(\"desktop\")\n}\n",
    );
    // Applied by no module, so no module has its target.
    write(
        "build-logic/src/main/kotlin/app.unused.gradle.kts",
        "plugins { id(\"org.jetbrains.kotlin.multiplatform\") }\nkotlin {\n    jvm(\"other\")\n}\n",
    );
    write("shared/build.gradle.kts", "plugins { id(\"app.library\") }\n");
    write("server/build.gradle.kts", "plugins { kotlin(\"jvm\") }\n");
    assert_eq!(test_args(), ["desktopTest"], "`test` would be the included build's");
    assert_eq!(gradle_compile_args(&dir), ["--console=plain", "desktopMainClasses"]);

    write("server/src/test/kotlin/ServerTest.kt", "class ServerTest\n");
    assert_eq!(test_args(), ["desktopTest", "test"]);
}

#[test]
fn an_ordinary_module_beside_multiplatform_ones_is_compiled_too() {
    let dir = gradle_project("");
    let write = |path: &str, text: &str| {
        let file = dir.path().join(path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, text).unwrap();
    };
    write("shared/build.gradle.kts", "plugins { kotlin(\"multiplatform\") }\nkotlin { jvm() }\n");
    write("app/build.gradle.kts", "plugins { id(\"com.android.application\") }\n");
    write("app/src/main/kotlin/App.kt", "class App\n");
    write("app/src/main/AndroidManifest.xml", "<manifest/>\n");
    assert_eq!(gradle_compile_args(&dir), ["--console=plain", "jvmMainClasses"], "Android has no `compileJava`");

    write("server/build.gradle.kts", "plugins { kotlin(\"jvm\") }\n");
    write("server/src/main/kotlin/Server.kt", "class Server\n");
    assert_eq!(gradle_compile_args(&dir), ["--console=plain", "jvmMainClasses", "compileJava"]);
}

/// A Gradle project of `files`.
fn gradle_files(files: &[(&str, &str)]) -> tempfile::TempDir {
    let dir = gradle_project("");
    for (path, text) in files {
        let file = dir.path().join(path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, text).unwrap();
    }
    dir
}

/// An Android module's `test` runs every variant's, and takes no `--tests`.
#[test]
fn android_tests_run_in_the_task_of_the_debug_variant() {
    let tasks = |files: &[(&str, &str)]| {
        let dir = gradle_files(files);
        (gradle_compile_args(&dir)[1..].join(" "), gradle_test_tasks(dir.path()).join(" "))
    };
    let shared = |targets: &str| format!("plugins {{ alias(libs.plugins.kotlinMultiplatform) }}\nkotlin {{ {targets} }}\n");
    let both = shared("androidTarget(); jvm(\"desktop\")");
    let told = |compile: &str, test: &str| (compile.to_string(), test.to_string());

    assert_eq!(tasks(&[("shared/build.gradle.kts", &shared("androidTarget()"))]), told("compileDebugKotlinAndroid", "testDebugUnitTest"));
    assert_eq!(
        tasks(&[("shared/build.gradle.kts", &shared("android { withHostTest { } }"))]),
        told("compileAndroidMain", "testAndroidHostTest")
    );
    // The common tests are run on the JVM already.
    assert_eq!(tasks(&[("shared/build.gradle.kts", &both)]), told("desktopMainClasses", "desktopTest"));
    assert_eq!(
        tasks(&[("shared/build.gradle.kts", &both), ("shared/src/androidUnitTest/kotlin/ATest.kt", "")]),
        told("desktopMainClasses", "desktopTest testDebugUnitTest")
    );
    let app = [("app/src/main/AndroidManifest.xml", ""), ("app/src/test/kotlin/ATest.kt", "")];
    let with_build = |build: &'static str| [&app[..], &[("app/build.gradle.kts", build)]].concat();
    assert_eq!(tasks(&with_build("android { }")).1, "testDebugUnitTest");
    assert_eq!(tasks(&with_build("android { productFlavors { } }")).1, "test");
}

#[test]
fn a_build_file_marks_the_tasks_it_declares() {
    let script = "tasks.register(\"docs\") { }\n\ntask old {\n}\n";
    let marked = |file: &str| task_targets(Path::new(file), script);
    let lines: Vec<(usize, String)> = marked("/p/build.gradle").into_iter().map(|target| (target.line, target.entry_point)).collect();
    assert_eq!(lines, [(0, "docs".to_string()), (2, "old".to_string())]);
    assert!(marked("/p/Build.kt").is_empty());
}

/// A task that another extension offers, `jvmTest`, starts the same Gradle.
#[test]
fn a_command_that_starts_the_projects_gradle_gets_the_java_settings() {
    let dir = gradle_files(&[(".foxgarden/project.json", "{\"settings\": {\"java.language_level\": \"17\"}}")]);
    let settled = |program: PathBuf| with_project_settings(dir.path(), CommandSpec::new(program, dir.path()).arg("jvmTest"));
    let ours = settled(gradle_program(dir.path()));
    assert_eq!((ours.args[0].as_str(), ours.args.last().unwrap().as_str()), ("--init-script", "jvmTest"));
    assert_eq!(settled(PathBuf::from("npm")).args, ["jvmTest"]);
}
