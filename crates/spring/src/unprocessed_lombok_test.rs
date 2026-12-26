use std::path::PathBuf;

use super::*;

const LOMBOK_DEPENDENCY: &str = "  <dependencies>\n    <dependency>\n      <groupId>org.projectlombok</groupId>\n      <artifactId>lombok</artifactId>\n      <version>1.18.40</version>\n    </dependency>\n  </dependencies>\n";

fn pom(inside: &str) -> String {
    format!("<project>\n  <artifactId>app</artifactId>\n{inside}</project>\n")
}

fn listing(processors: &str) -> String {
    format!("  <build>\n    <plugins>\n      <plugin>\n        <configuration>\n          <annotationProcessorPaths>\n{processors}          </annotationProcessorPaths>\n        </configuration>\n      </plugin>\n    </plugins>\n  </build>\n")
}

const MAPSTRUCT: &str = "            <path>\n              <artifactId>mapstruct-processor</artifactId>\n            </path>\n";

/// A project of `files` whose compiler, of a JDK 26, failed in `failed`.
fn fix_in(files: &[(&str, &str)], failed: &str, is_processing: Option<bool>, compiler: u32) -> (tempfile::TempDir, Option<ProjectFix>) {
    let dir = tempfile::tempdir().unwrap();
    for (name, text) in files {
        let file = dir.path().join(name);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, text).unwrap();
    }
    let problem = |path: PathBuf| BuildProblem { path, line: 1, column: 1, severity: ProblemSeverity::Error, message: "cannot find symbol".into() };
    let mut fixes = fixes_for(&[problem(dir.path().join(failed))], is_processing, Some(compiler));
    assert!(fixes.len() < 2);
    let fix = fixes.pop();
    (dir, fix)
}

const SOURCE: &str = "src/main/java/A.java";

/// The build file `name` after the fix offered, which changes that one.
fn fixed(files: &[(&str, &str)], failed: &str, name: &str) -> String {
    let (dir, fix) = fix_in(files, failed, None, 26);
    let fix = fix.expect("a fix is offered");
    assert_eq!(fix.file, Some(dir.path().join(name)));
    let text = files.iter().find(|(file, _)| *file == name).unwrap().1;
    let fixed = apply(&fix, text).expect("the fix applies");
    assert_eq!(apply(&fix, &fixed), None, "a second time there is nothing to change");
    fixed
}

const COMPILER_TOLD: &str = "  <build>\n    <plugins>\n      <plugin>\n        <groupId>org.apache.maven.plugins</groupId>\n        <artifactId>maven-compiler-plugin</artifactId>\n        <configuration>\n          <proc>full</proc>\n        </configuration>\n      </plugin>\n    </plugins>\n  </build>\n";

/// In the compiler plugin's configuration, which all its versions read.
#[test]
fn processing_is_turned_on_where_the_compiler_no_longer_does_by_itself() {
    let bare = pom(LOMBOK_DEPENDENCY);
    let after = pom(&(LOMBOK_DEPENDENCY.to_string() + COMPILER_TOLD));
    assert_eq!(fixed(&[("pom.xml", &bare)], SOURCE, "pom.xml"), after);

    let plugin = |of_plugin: &str| format!("      <plugin>\n        <artifactId>maven-compiler-plugin</artifactId>\n{of_plugin}      </plugin>\n");
    let other = "      <plugin>\n        <artifactId>other</artifactId>\n        <configuration>\n        </configuration>\n      </plugin>\n";
    let build = |plugins: &str| pom(&format!("{LOMBOK_DEPENDENCY}  <build>\n{plugins}  </build>\n"));
    let of_plugins = |plugins: &str| build(&format!("    <plugins>\n{plugins}    </plugins>\n"));
    let configured = |more: &str| plugin(&format!("        <configuration>\n{more}          <proc>full</proc>\n        </configuration>\n"));
    let whole = &COMPILER_TOLD[COMPILER_TOLD.find("      <plugin>").unwrap()..COMPILER_TOLD.find("    </plugins>").unwrap()];
    let parameters = "          <parameters>true</parameters>\n";
    for (before, after) in [
        (build("    <finalName>a</finalName>\n"), build(&format!("    <finalName>a</finalName>\n    <plugins>\n{whole}    </plugins>\n"))),
        (of_plugins(other), of_plugins(&format!("{other}{whole}"))),
        (of_plugins(&(plugin("") + other)), of_plugins(&(configured("") + other))),
        (
            of_plugins(&(plugin(&format!("        <configuration>\n{parameters}        </configuration>\n")) + other)),
            of_plugins(&(configured(parameters) + other)),
        ),
    ] {
        assert_eq!(fixed(&[("pom.xml", &before)], SOURCE, "pom.xml"), after);
    }
}

#[test]
fn the_pom_that_declares_lombok_is_the_one_changed() {
    let parent = pom(LOMBOK_DEPENDENCY);
    let files = [("pom.xml", parent.as_str()), ("shop/pom.xml", &pom(""))];
    assert!(fixed(&files, "shop/src/main/java/A.java", "pom.xml").contains("<proc>full</proc>"));
}

#[test]
fn a_list_of_processors_gets_lombok_too() {
    let before = pom(&(LOMBOK_DEPENDENCY.to_string() + &listing(MAPSTRUCT)));
    let path = "            <path>\n              <groupId>org.projectlombok</groupId>\n              <artifactId>lombok</artifactId>\n              <version>1.18.40</version>\n            </path>\n";
    let after = before.replace(MAPSTRUCT, &format!("{MAPSTRUCT}{path}"));
    assert_eq!(fixed(&[("pom.xml", &before)], SOURCE, "pom.xml"), after);
}

#[test]
fn a_gradle_script_declares_lombok_as_a_processor_too() {
    let before = "dependencies {\n    // compileOnly 'org.projectlombok:lombok:1'\n    compileOnly 'org.projectlombok:lombok:1.18.40'\n    testImplementation(libs.lombok)\n    implementation 'a:b:1'\n}\n";
    let after = "dependencies {\n    // compileOnly 'org.projectlombok:lombok:1'\n    compileOnly 'org.projectlombok:lombok:1.18.40'\n    annotationProcessor 'org.projectlombok:lombok:1.18.40'\n    testImplementation(libs.lombok)\n    testAnnotationProcessor(libs.lombok)\n    implementation 'a:b:1'\n}\n";
    assert_eq!(fixed(&[("build.gradle", before)], SOURCE, "build.gradle"), after);
    let kotlin = "dependencies {\n    compileOnly(\"org.projectlombok:lombok\")\n}\n";
    let after = "dependencies {\n    compileOnly(\"org.projectlombok:lombok\")\n    annotationProcessor(\"org.projectlombok:lombok\")\n}\n";
    assert_eq!(fixed(&[("build.gradle.kts", kotlin)], SOURCE, "build.gradle.kts"), after);
}

#[test]
fn nothing_is_offered_where_lombok_runs() {
    let offered = |files: &[(&str, &str)], failed: &str, is_processing, compiler| fix_in(files, failed, is_processing, compiler).1.is_some();
    let plain = pom(LOMBOK_DEPENDENCY);
    let files = [("pom.xml", plain.as_str())];
    assert!(offered(&files, SOURCE, None, 26));
    assert!(!offered(&files, SOURCE, None, 21), "this compiler runs processors by itself");
    assert!(!offered(&files, SOURCE, Some(true), 26), "the project's settings turn it on");
    assert!(!offered(&files, SOURCE, Some(false), 26), "the user turned it off");
    assert!(!offered(&files, "src/main/kotlin/A.kt", None, 26));
    assert!(!offered(&[("pom.xml", &pom(""))], SOURCE, None, 26), "no Lombok");

    let listed = LOMBOK_DEPENDENCY.to_string() + &listing("            <path>\n              <artifactId>lombok</artifactId>\n            </path>\n");
    let told = LOMBOK_DEPENDENCY.to_string() + "  <properties>\n    <maven.compiler.proc>full</maven.compiler.proc>\n  </properties>\n";
    let argument = LOMBOK_DEPENDENCY.to_string() + "  <build>\n    <arg>-proc:full</arg>\n  </build>\n";
    for inside in [listed, told, argument] {
        assert!(!offered(&[("pom.xml", &pom(&inside))], SOURCE, None, 26), "{inside}");
    }
    for script in [
        "dependencies {\n    compileOnly 'org.projectlombok:lombok'\n    annotationProcessor 'org.projectlombok:lombok'\n}\n",
        "plugins {\n    id 'io.freefair.lombok' version '8'\n}\ndependencies {\n    compileOnly 'org.projectlombok:lombok'\n}\n",
        "dependencies {\n    implementation 'a:b:1'\n}\n",
        // Not one that a copied line would leave whole.
        "dependencies {\n    compileOnly('org.projectlombok:lombok') {\n    }\n}\n",
    ] {
        assert!(!offered(&[("build.gradle", script)], SOURCE, None, 26), "{script}");
    }
}

/// The property `maven.compiler.proc` does nothing before version 3.13 of the
/// plugin.
#[test]
fn a_property_the_plugin_does_not_read_yet_turns_nothing_on() {
    let with = |property: &str, version: &str| {
        pom(&format!(
            "  <properties>\n    <maven.compiler.proc>{property}</maven.compiler.proc>\n  </properties>\n{LOMBOK_DEPENDENCY}  <build>\n    <plugins>\n      <plugin>\n        <artifactId>maven-compiler-plugin</artifactId>\n{version}      </plugin>\n    </plugins>\n  </build>\n"
        ))
    };
    let stated = |version: &str| format!("        <version>{version}</version>\n");
    let unread = with("full", &stated("3.11.0"));
    assert!(fixed(&[("pom.xml", &unread)], SOURCE, "pom.xml").contains("<proc>full</proc>"));
    for read in [with("full", &stated("3.13.0")), with("full", ""), with("none", &stated("3.11.0")), with("full", &stated("${plugin}"))] {
        assert!(fix_in(&[("pom.xml", &read)], SOURCE, None, 26).1.is_none(), "{read}");
    }
}
