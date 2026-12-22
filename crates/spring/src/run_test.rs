use super::*;

fn run_spec(entry_point: &str) -> RunSpec {
    RunSpec {
        entry_point: entry_point.to_string(),
        vm_args: "-Xmx128m -ea".to_string(),
        program_args: "foo bar".to_string(),
        env: vec![("MY_ENV".to_string(), "hello".to_string())],
        working_dir: None,
    }
}

#[test]
fn launch_carries_vm_args_classpath_entry_point_program_args_and_env() {
    let spec = launch_spec(
        Path::new("/project"),
        &run_spec("com.example.Main"),
        &[PathBuf::from("/fake/classes"), PathBuf::from("/fake/dep.jar")],
        None,
    );

    let separator = if cfg!(windows) { ";" } else { ":" };
    assert_eq!(spec.program, PathBuf::from("java"));
    assert_eq!(
        spec.args,
        vec![
            "-Xmx128m".to_string(),
            "-ea".to_string(),
            "-cp".to_string(),
            format!("/fake/classes{separator}/fake/dep.jar"),
            "com.example.Main".to_string(),
            "foo".to_string(),
            "bar".to_string(),
        ]
    );
    assert_eq!(spec.env, vec![("MY_ENV".to_string(), "hello".to_string())]);
}

#[test]
fn launch_runs_in_the_project_root_unless_the_configuration_names_a_directory() {
    let mut spec = run_spec("com.example.Main");
    assert_eq!(
        launch_spec(Path::new("/project"), &spec, &[], None).cwd,
        PathBuf::from("/project")
    );

    spec.working_dir = Some(PathBuf::from("/elsewhere"));
    assert_eq!(
        launch_spec(Path::new("/project"), &spec, &[], None).cwd,
        PathBuf::from("/elsewhere")
    );
}

#[test]
fn a_build_tool_this_extension_does_not_own_has_no_launch_and_no_classpath() {
    let root = Path::new("/project");
    assert!(command("bazel", root, &run_spec("com.example.Main")).is_none());
    assert!(runtime_classpath("bazel", root).is_none());
    assert!(analysis_classpath("bazel", root).is_empty());
}

fn module(path: &str, outputs: &[&str], runtime: &[&str]) -> GradleClasspath {
    GradleClasspath {
        path: path.to_string(),
        compile: Vec::new(),
        runtime: runtime.iter().map(PathBuf::from).collect(),
        outputs: outputs.iter().map(PathBuf::from).collect(),
    }
}

#[test]
fn a_root_module_with_a_classpath_is_the_run_classpath() {
    let classpath = gradle_run_classpath(
        vec![module(":sub", &["/sub/out"], &["/sub.jar"]), module(":", &["/root/out"], &["/root.jar"])],
        PathBuf::from("/default"),
    )
    .unwrap();
    assert_eq!(classpath, [PathBuf::from("/root/out"), PathBuf::from("/root.jar")]);
}

#[test]
fn a_root_reporting_no_outputs_falls_back_to_the_default_classes_directory() {
    let classpath = gradle_run_classpath(vec![module(":", &[], &["/root.jar"])], PathBuf::from("/default")).unwrap();
    assert_eq!(classpath, [PathBuf::from("/default"), PathBuf::from("/root.jar")]);
}

#[test]
fn without_a_root_module_every_modules_classes_come_first_and_shared_jars_once() {
    let classpath = gradle_run_classpath(
        vec![
            module(":shared", &["/shared/out"], &["/kotlin-stdlib.jar"]),
            module(":composeApp", &["/app/out"], &["/kotlin-stdlib.jar", "/lib.jar"]),
        ],
        PathBuf::from("/default"),
    )
    .unwrap();
    assert_eq!(
        classpath,
        ["/shared/out", "/app/out", "/kotlin-stdlib.jar", "/lib.jar"].map(PathBuf::from)
    );
}

#[test]
fn a_build_with_no_resolvable_module_has_no_run_classpath() {
    assert!(gradle_run_classpath(Vec::new(), PathBuf::from("/default")).is_err());
}

#[test]
fn a_quoted_argument_with_spaces_reaches_the_program_as_one_argument() {
    let mut run = run_spec("com.example.Main");
    run.vm_args = r#"-Dgreeting="hello world""#.to_string();
    run.program_args = r#"--name 'Ada Lovelace'"#.to_string();

    let spec = launch_spec(Path::new("/project"), &run, &[PathBuf::from("/fake/classes")], None);

    assert_eq!(spec.args[0], "-Dgreeting=hello world");
    assert_eq!(spec.args[spec.args.len() - 2..], ["--name".to_string(), "Ada Lovelace".to_string()]);
}

#[test]
fn a_debugged_launch_dials_the_debugger_and_uses_the_projects_jdk() {
    let project = tempfile::tempdir().unwrap();
    let jdk = tempfile::tempdir().unwrap();
    std::fs::create_dir(project.path().join(".foxgarden")).unwrap();
    std::fs::write(
        project.path().join(fg_extension::PROJECT_CONFIG_FILE),
        serde_json::json!({ "settings": { "java.jdk": jdk.path() } }).to_string(),
    )
    .unwrap();

    let spec = launch_spec(project.path(), &run_spec("com.example.Main"), &[PathBuf::from("/c")], Some(45871));

    assert_eq!(spec.args[0], "-agentlib:jdwp=transport=dt_socket,server=n,suspend=y,address=127.0.0.1:45871");
    assert_eq!(spec.args[1], "-Xmx128m");
    assert_eq!(spec.program, jdk.path().join("bin").join("java"));
}
