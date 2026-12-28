use super::*;

fn project(files: &[(&str, &str)]) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    for (path, content) in files {
        let path = dir.path().join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, content).unwrap();
    }
    dir
}

fn run_of(root: &Path, class: &str, file: Option<&str>) -> RunSpec {
    RunSpec { entry_point: class.to_string(), file: file.map(|file| root.join(file)), ..RunSpec::default() }
}

/// What compiling and then running `run` prints, both streams, up to the one
/// that fails.
fn printed(root: &Path, run: &RunSpec) -> String {
    let mut text = String::new();
    for command in [compile_command(root, run).unwrap(), run_command(root, run, None).unwrap()] {
        let output = command.to_command().output().unwrap();
        text += &String::from_utf8_lossy(&output.stdout);
        text += &String::from_utf8_lossy(&output.stderr);
        if !output.status.success() {
            break;
        }
    }
    text.replace("\r\n", "\n")
}

#[test]
fn a_class_runs_alone_only_where_nothing_builds_it() {
    let dir = project(&[("tool.py", "")]);
    for class in ["TwoSum", "com.example.App", "Outer$Inner", "MainKt"] {
        assert!(runs(dir.path(), class), "{class}");
    }
    for other in ["", "tool.py", "/tmp/tool.py", "src/main.lua", "CalcTest#adds", "a..b", "1a"] {
        assert!(!runs(dir.path(), other), "{other}");
    }
    std::fs::write(dir.path().join("settings.gradle"), "").unwrap();
    assert!(!runs(dir.path(), "TwoSum"));
}

#[test]
fn packages_begin_where_the_folders_named_after_them_do() {
    let root = |file, class| source_root(Path::new(file), class).to_path_buf();
    assert_eq!(root("/p/two-sum/TwoSum.java", "TwoSum"), Path::new("/p/two-sum"));
    assert_eq!(root("/p/src/com/example/App.java", "com.example.App$Inner"), Path::new("/p/src"));
    assert_eq!(root("/p/scratch/App.java", "com.example.App"), Path::new("/p/scratch"), "not in folders of its package");
}

#[test]
fn a_class_without_a_known_file_is_found_by_its_name() {
    let dir = project(&[("a/App.java", ""), ("b/com/example/App.java", ""), ("k/main.kt", ""), ("build/Gone.java", "")]);
    let source = |class: &str| source_of(dir.path(), &run_of(dir.path(), class, None));
    assert_eq!(source("com.example.App$Inner").unwrap(), dir.path().join("b/com/example/App.java"));
    assert_eq!(source("App").unwrap(), dir.path().join("a/App.java"));
    assert_eq!(source("MainKt").unwrap(), dir.path().join("k/main.kt"));
    assert!(source("Gone").unwrap_err().contains("no source file of Gone"));
}

#[test]
fn a_file_of_a_build_inside_the_project_is_not_compiled_alone() {
    let dir = project(&[("api/pom.xml", "<project/>"), ("api/src/App.java", "")]);
    let error = compile_command(dir.path(), &run_of(dir.path(), "App", Some("api/src/App.java"))).unwrap_err();
    assert!(error.contains("belongs to the build in") && error.contains("api"), "{error}");
}

/// With the JDK of this machine.
#[test]
fn a_java_file_is_compiled_with_what_it_uses_and_nothing_else() {
    let dir = project(&[
        (
            "two sum/TwoSum.java",
            "public class TwoSum {\n    static class Other { public static void main(String[] a) { System.out.println(\"other\"); } }\n    public static void main(String[] args) {\n        System.out.println(Helper.greeting() + args.length);\n    }\n}\n",
        ),
        ("two sum/Helper.java", "class Helper { static String greeting() { return \"olá\".length() + \" yay \"; } }\n"),
        ("two sum/Broken.java", "class Broken {"),
        ("src/com/example/App.java", "package com.example;\npublic class App {\n    public static void main(String[] args) { int x = \"no\"; }\n}\n"),
    ]);
    if compiling_jdk(dir.path()).is_err() {
        return;
    }
    let mut run = run_of(dir.path(), "TwoSum", Some("two sum/TwoSum.java"));
    run.program_args = "a b".to_string();
    assert_eq!(printed(dir.path(), &run), "3 yay 2\n");
    run.entry_point = "TwoSum$Other".to_string();
    assert_eq!(printed(dir.path(), &run), "other\n");
    assert_eq!(std::fs::read_dir(dir.path().join("two sum")).unwrap().count(), 3, "nothing is left beside the sources");

    let run = run_of(dir.path(), "com.example.App", None);
    let failed = printed(dir.path(), &run);
    let problem = failed.lines().find_map(crate::build_tools::parse_output_line).expect(&failed);
    assert_eq!((dir.path().join("src").join(problem.path), problem.line), (dir.path().join("src/com/example/App.java"), 3));
    let _ = std::fs::remove_dir_all(classes_folder(dir.path()));
}

#[test]
#[ignore = "needs kotlinc; run with --ignored"]
fn a_kotlin_file_is_compiled_alone() {
    let dir = project(&[("k/main.kt", "fun main() = println(listOf(1, 2).sum())\n"), ("k/bad.kt", "fun main() {\n    val x: Int = \"no\"\n}\n")]);
    assert_eq!(printed(dir.path(), &run_of(dir.path(), "MainKt", Some("k/main.kt"))), "3\n");
    let failed = printed(dir.path(), &run_of(dir.path(), "BadKt", None));
    let problem = failed.lines().find_map(crate::build_tools::parse_output_line).expect(&failed);
    assert_eq!((problem.path, problem.line), (PathBuf::from("bad.kt"), 2));
    let _ = std::fs::remove_dir_all(classes_folder(dir.path()));
}
