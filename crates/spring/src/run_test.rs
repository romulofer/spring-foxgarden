use super::*;

fn run_spec(entry_point: &str) -> RunSpec {
    RunSpec {
        entry_point: entry_point.to_string(),
        vm_args: "-Xmx128m -ea".to_string(),
        program_args: "foo bar".to_string(),
        env: vec![("MY_ENV".to_string(), "hello".to_string())],
        working_dir: None,
        file: None,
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
    assert!(analysis_classpath("bazel", root).entries.is_empty());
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
    assert_eq!(spec.program, jdk.path().join("bin").join(crate::installed_jdks::JAVA));
}

#[test]
fn a_gradle_modules_program_has_its_classpath_and_the_classes_of_the_modules_it_uses() {
    let root = tempfile::tempdir().unwrap();
    let at = |path: &str| root.path().join(path);
    std::fs::create_dir_all(at("api/build/classes/java/main/shop")).unwrap();
    std::fs::write(at("api/build/classes/java/main/shop/Main.class"), "").unwrap();
    let module = |path: &str, outputs: &[&str], runtime: &[PathBuf]| GradleClasspath {
        path: path.to_string(),
        compile: Vec::new(),
        runtime: runtime.to_vec(),
        outputs: outputs.iter().map(|output| at(output)).collect(),
    };
    let core = module(":core", &["core/build/classes/java/main", "core/build/resources/main"], &[]);
    let jars = [at("core/build/libs/core-1.0.jar"), PathBuf::from("/lib.jar")];
    let api = module(":api", &["api/build/classes/java/main"], &jars);
    let all = [core, module(":other", &["other/build/classes/java/main"], &[]), api];

    let expected = [at("api/build/classes/java/main"), at("core/build/classes/java/main"), at("core/build/resources/main"), "/lib.jar".into()];
    assert_eq!(gradle_module_classpath(&all, &run_spec("shop.Main")).unwrap(), expected);
    assert_eq!(gradle_module_classpath(&all, &run_spec("shop.Missing")), None);

    // The other module has one of that name too, and comes first.
    std::fs::create_dir_all(at("other/build/classes/java/main/shop")).unwrap();
    std::fs::write(at("other/build/classes/java/main/shop/Main.class"), "").unwrap();
    let of_file = |path: &str| RunSpec { file: Some(at(path)), ..run_spec("shop.Main") };
    assert_eq!(gradle_module_classpath(&all, &of_file("api/src/main/java/shop/Main.java")).unwrap(), expected);
    let other = [at("other/build/classes/java/main")];
    assert_eq!(gradle_module_classpath(&all, &of_file("other/src/main/java/shop/Main.java")).unwrap(), other);
}

#[test]
fn the_modules_of_a_maven_project_are_found_however_deep() {
    let root = tempfile::tempdir().unwrap();
    let pom = |dir: &str, modules: &[&str]| {
        let modules: String = modules.iter().map(|module| format!("<module>{module}</module>")).collect();
        std::fs::create_dir_all(root.path().join(dir)).unwrap();
        let text = format!("<project><artifactId>a</artifactId><modules>{modules}</modules></project>");
        std::fs::write(root.path().join(dir).join("pom.xml"), text).unwrap();
    };
    pom("", &["core", "apps"]);
    pom("core", &[]);
    pom("apps", &["web", "../apps"]);
    pom("apps/web", &[]);
    let names: Vec<PathBuf> = maven_module_dirs(root.path()).iter().map(|dir| dir.strip_prefix(root.path()).unwrap().to_path_buf()).collect();
    assert_eq!(names, ["core", "apps/web"].map(PathBuf::from));
}

/// `web` needs `core`, which is only compiled, in no repository.
#[test]
#[ignore = "needs maven and gradle on PATH, and a JDK"]
fn a_real_modules_program_runs_with_the_modules_it_uses() {
    const CORE: &str = "package shop; public class Core { public static String name() { return \"tea\"; } }";
    const MAIN: &str = "package shop; public class Main { public static void main(String[] a) { System.out.println(\"sells \" + Core.name()); } }";
    let run = |tool: &str, files: &[(&str, &str)]| {
        let root = tempfile::tempdir().unwrap();
        for (path, text) in files.iter().chain(&[("core/src/main/java/shop/Core.java", CORE), ("web/src/main/java/shop/Main.java", MAIN)]) {
            std::fs::create_dir_all(root.path().join(path).parent().unwrap()).unwrap();
            std::fs::write(root.path().join(path), text).unwrap();
        }
        let compile = crate::build_tools::command(tool, root.path(), fg_extension::BuildTask::Compile).unwrap();
        let output = compile.to_command().output().unwrap();
        assert!(output.status.success(), "{output:?}");
        let program = RunSpec { entry_point: "shop.Main".to_string(), ..RunSpec::default() };
        let output = command(tool, root.path(), &program).unwrap().unwrap().to_command().output().unwrap();
        assert_eq!(String::from_utf8_lossy(&output.stdout).trim(), "sells tea", "{tool}: {}", String::from_utf8_lossy(&output.stderr));
    };
    let pom = |name: &str, more: &str| {
        format!("<project><modelVersion>4.0.0</modelVersion><groupId>shop</groupId><artifactId>{name}</artifactId><version>1</version>\
                 <properties><maven.compiler.release>17</maven.compiler.release></properties>{more}</project>")
    };
    let needs = "<dependencies><dependency><groupId>shop</groupId><artifactId>core</artifactId><version>1</version></dependency></dependencies>";
    let root = pom("root", "<packaging>pom</packaging><modules><module>web</module><module>core</module></modules>");
    std::thread::scope(|scope| {
        scope.spawn(|| run(MAVEN, &[("pom.xml", &root), ("core/pom.xml", &pom("core", "")), ("web/pom.xml", &pom("web", needs))]));
        scope.spawn(|| {
            run(GRADLE, &[
                ("settings.gradle", "rootProject.name = 'shop'; include 'core', 'web'"),
                ("core/build.gradle", "plugins { id 'java-library' }"),
                ("web/build.gradle", "plugins { id 'java' }\ndependencies { implementation project(':core') }"),
            ])
        });
    });
}
