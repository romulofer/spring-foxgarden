use std::path::PathBuf;

use fg_extension::ProjectFix;

use super::*;

const BOOT_4_PARENT: &str = "  <parent>
    <groupId>org.springframework.boot</groupId>
    <artifactId>spring-boot-starter-parent</artifactId>
    <version>4.2.0</version>
  </parent>
";

fn pom(inside: &str) -> String {
    format!("<project>\n  <artifactId>app</artifactId>\n{inside}</project>\n")
}

/// A project of `files`, and the fixes for the first `needle` of `source`
/// saved at `path`.
fn fixes_for(files: &[(&str, &str)], path: &str, source: &str, needle: &str) -> (tempfile::TempDir, Vec<ProjectFix>) {
    let dir = tempfile::tempdir().unwrap();
    for (name, text) in files.iter().chain(&[(path, source)]) {
        let file = dir.path().join(name);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, text).unwrap();
    }
    let language = if path.ends_with(".kt") { KOTLIN } else { JAVA };
    let fixes = fixes(language, &dir.path().join(path), source, source.find(needle).unwrap());
    (dir, fixes)
}

const MAIN: &str = "src/main/java/com/example/Task.java";
const TEST: &str = "src/test/java/com/example/TaskTest.java";
const LOMBOK_SOURCE: &str = "package com.example;\nimport lombok.Data;\n@Data\npublic class Task {}\n";

/// The build file after the only fix offered for `source`'s `needle`.
fn fixed(files: &[(&str, &str)], path: &str, source: &str, needle: &str) -> String {
    let (_dir, fixes) = fixes_for(files, path, source, needle);
    assert_eq!(fixes.len(), 1, "{fixes:?}");
    let text = std::fs::read_to_string(&fixes[0].file).unwrap();
    let fixed = apply(&fixes[0], &text).expect("the fix applies");
    std::fs::write(&fixes[0].file, &fixed).unwrap();
    assert_eq!(apply(&fixes[0], &fixed), None, "a second time there is nothing to add");
    fixed
}

#[test]
fn lombok_is_added_to_a_pom_under_spring_boot_without_a_version() {
    let before = pom(&format!(
        "{BOOT_4_PARENT}  <properties>\n    <java.version>21</java.version>\n  </properties>\n  <dependencies>\n    <!-- web -->\n    <dependency>\n      <groupId>a</groupId>\n      <artifactId>b</artifactId>\n    </dependency>\n  </dependencies>\n"
    ));
    let (_dir, fixes) = fixes_for(&[("pom.xml", &before)], MAIN, LOMBOK_SOURCE, "lombok");
    assert_eq!(LocalizedText::pick(&fixes[0].title, "en-US"), Some("Add lombok to pom.xml"));
    assert_eq!(
        fixed(&[("pom.xml", &before)], MAIN, LOMBOK_SOURCE, "lombok"),
        before.replace(
            "  </dependencies>\n",
            "    <dependency>\n      <groupId>org.projectlombok</groupId>\n      <artifactId>lombok</artifactId>\n      <optional>true</optional>\n    </dependency>\n  </dependencies>\n"
        )
    );
}

#[test]
fn a_name_used_from_an_unresolved_import_offers_the_same_fix() {
    for needle in ["Data\npublic", "@Data"] {
        let (_dir, fixes) = fixes_for(&[("pom.xml", &pom(""))], MAIN, LOMBOK_SOURCE, needle);
        assert_eq!(fixes.len(), 1, "{needle}");
    }
}

#[test]
fn a_pom_with_nothing_managing_versions_gets_one_and_its_first_dependencies() {
    let text = fixed(&[("pom.xml", &pom("  <build>\n  </build>\n"))], MAIN, LOMBOK_SOURCE, "lombok");
    assert_eq!(
        text,
        pom(&format!(
            "  <dependencies>\n    <dependency>\n      <groupId>org.projectlombok</groupId>\n      <artifactId>lombok</artifactId>\n      <version>{LOMBOK_VERSION}</version>\n      <optional>true</optional>\n    </dependency>\n  </dependencies>\n  <build>\n  </build>\n"
        ))
    );
    let text = fixed(&[("pom.xml", &pom(""))], MAIN, LOMBOK_SOURCE, "lombok");
    assert!(text.ends_with("    </dependency>\n  </dependencies>\n</project>\n"), "{text}");
}

#[test]
fn other_dependencies_elements_of_a_pom_are_left_alone() {
    let managed = "  <dependencyManagement>\n    <dependencies>\n    </dependencies>\n  </dependencyManagement>\n";
    let plugin = "  <build>\n    <plugins>\n      <plugin>\n        <dependencies>\n        </dependencies>\n      </plugin>\n    </plugins>\n  </build>\n";
    let text = fixed(&[("pom.xml", &pom(&format!("{managed}{plugin}")))], MAIN, LOMBOK_SOURCE, "lombok");
    assert!(text.contains(managed) && text.contains(plugin), "{text}");
    assert_eq!(parse_pom(&text).unwrap().dependencies.len(), 1);
}

#[test]
fn a_java_23_pom_is_told_to_run_processors() {
    let property = "<maven.compiler.proc>full</maven.compiler.proc>";
    let release = |release: u32| {
        pom(&format!("  <properties>\n    <maven.compiler.release>{release}</maven.compiler.release>\n  </properties>\n"))
    };
    let text = fixed(&[("pom.xml", &release(25))], MAIN, LOMBOK_SOURCE, "lombok");
    assert!(text.contains(&format!("</maven.compiler.release>\n    {property}\n  </properties>\n")), "{text}");
    assert!(!fixed(&[("pom.xml", &release(21))], MAIN, LOMBOK_SOURCE, "lombok").contains(property));

    // Said by the parent: the module has no `<properties>` yet.
    let module = pom("");
    let files = [("pom.xml", release(25)), ("app/pom.xml", module)];
    let files: Vec<(&str, &str)> = files.iter().map(|(name, text)| (*name, text.as_str())).collect();
    let text = fixed(&files, &format!("app/{MAIN}"), LOMBOK_SOURCE, "lombok");
    assert!(text.contains(&format!("  <properties>\n    {property}\n  </properties>\n  <dependencies>\n")), "{text}");
}

#[test]
fn a_pom_listing_its_processors_gets_lombok_in_every_list() {
    let paths = "<annotationProcessorPaths>\n            <path>\n              <artifactId>mapstruct-processor</artifactId>\n            </path>\n          </annotationProcessorPaths>";
    let before = pom(&format!(
        "{BOOT_4_PARENT}  <properties>\n    <java.version>25</java.version>\n  </properties>\n  <build>\n    <plugins>\n      <plugin>\n        <configuration>\n          {paths}\n        </configuration>\n      </plugin>\n    </plugins>\n  </build>\n"
    ));
    let text = fixed(&[("pom.xml", &before)], MAIN, LOMBOK_SOURCE, "lombok");
    assert!(
        text.contains("            </path>\n            <path>\n              <groupId>org.projectlombok</groupId>\n              <artifactId>lombok</artifactId>\n              <version>${lombok.version}</version>\n            </path>\n          </annotationProcessorPaths>"),
        "{text}"
    );
    assert!(!text.contains("maven.compiler.proc"));
}

#[test]
fn a_dependency_declared_here_or_in_a_parent_is_not_offered() {
    let declared = pom("  <dependencies>\n    <dependency>\n      <groupId>org.projectlombok</groupId>\n      <artifactId>lombok</artifactId>\n    </dependency>\n  </dependencies>\n");
    assert!(fixes_for(&[("pom.xml", &declared)], MAIN, LOMBOK_SOURCE, "lombok").1.is_empty());
    let files = [("pom.xml", declared.as_str()), ("app/pom.xml", &pom(""))];
    assert!(fixes_for(&files, &format!("app/{MAIN}"), LOMBOK_SOURCE, "lombok").1.is_empty());
}

#[test]
fn starters_are_offered_only_where_spring_boot_manages_them() {
    let source = "import org.springframework.web.bind.annotation.RestController;\n";
    assert!(fixes_for(&[("pom.xml", &pom(""))], MAIN, source, "org").1.is_empty());
    let boot_4 = pom(BOOT_4_PARENT);
    assert!(fixed(&[("pom.xml", &boot_4)], MAIN, source, "org").contains("<artifactId>spring-boot-starter-webmvc</artifactId>\n"));
    let boot_3 = boot_4.replace("4.2.0", "3.5.8");
    assert!(fixed(&[("pom.xml", &boot_3)], MAIN, source, "org").contains("<artifactId>spring-boot-starter-web</artifactId>\n"));
    let bound = "import jakarta.validation.constraints.NotNull;\n";
    assert!(fixed(&[("pom.xml", &boot_4)], MAIN, bound, "jakarta").contains("spring-boot-starter-validation"));
}

#[test]
fn a_test_library_is_offered_in_tests_alone_with_the_test_scope() {
    let boot = pom(BOOT_4_PARENT);
    let source = "import static org.assertj.core.api.Assertions.assertThat;\n";
    assert!(fixes_for(&[("pom.xml", &boot)], MAIN, source, "org").1.is_empty());
    let text = fixed(&[("pom.xml", &boot)], TEST, source, "org");
    assert!(text.contains("<artifactId>spring-boot-starter-test</artifactId>\n      <scope>test</scope>\n"), "{text}");
    let security = "import org.springframework.security.test.context.support.WithMockUser;\n";
    assert!(fixed(&[("pom.xml", &boot)], TEST, security, "org").contains("<artifactId>spring-security-test</artifactId>"));
}

#[test]
fn unknown_packages_other_errors_and_kotlin_with_lombok_offer_nothing() {
    let pom = pom(BOOT_4_PARENT);
    let files = [("pom.xml", pom.as_str())];
    assert!(fixes_for(&files, MAIN, "import com.acme.Thing;\n", "com").1.is_empty());
    assert!(fixes_for(&files, MAIN, "import lombokish.Data;\n", "lombokish").1.is_empty());
    assert!(fixes_for(&files, MAIN, "import lombok.Data;\nclass A { Missing m; }\n", "Missing").1.is_empty());
    assert!(fixes_for(&files, "src/main/kotlin/A.kt", "import lombok.Data\n", "lombok").1.is_empty());
    assert!(fixes_for(&[], MAIN, LOMBOK_SOURCE, "lombok").1.is_empty(), "no build file");
    assert!(fixes_for(&[("pom.xml", "<project><oops")], MAIN, LOMBOK_SOURCE, "lombok").1.is_empty());
}

#[test]
fn a_groovy_build_gets_both_lombok_configurations_in_its_own_block() {
    let before = "buildscript {\n    dependencies {\n        classpath 'x:y:1'\n    }\n}\nplugins {\n    id 'org.springframework.boot' version '4.2.0'\n    id 'io.spring.dependency-management' version '1.1.7'\n}\n// lombok: dependencies { }\ndependencies {\n    implementation 'a:b' // }\n}\n";
    let text = fixed(&[("build.gradle", before)], MAIN, LOMBOK_SOURCE, "lombok");
    assert_eq!(
        text,
        before.replace(
            "'a:b' // }\n",
            "'a:b' // }\n    compileOnly 'org.projectlombok:lombok'\n    annotationProcessor 'org.projectlombok:lombok'\n"
        )
    );
    let source = "import org.springframework.http.ResponseEntity;\n";
    assert!(fixed(&[("build.gradle", before)], MAIN, source, "org").contains("implementation 'org.springframework.boot:spring-boot-starter-webmvc'\n"));
}

#[test]
fn a_kotlin_script_without_dependencies_gets_a_block_with_versions() {
    let text = fixed(&[("build.gradle.kts", "plugins {\n    java\n}\n")], MAIN, LOMBOK_SOURCE, "lombok");
    assert_eq!(
        text,
        format!(
            "plugins {{\n    java\n}}\n\ndependencies {{\n    compileOnly(\"org.projectlombok:lombok:{LOMBOK_VERSION}\")\n    annotationProcessor(\"org.projectlombok:lombok:{LOMBOK_VERSION}\")\n}}\n"
        )
    );
}

#[test]
fn a_gradle_build_that_names_lombok_another_way_or_is_multiplatform_is_left_alone() {
    for script in [
        "dependencies {\n    compileOnly(libs.lombok)\n}\n",
        "plugins {\n    id(\"io.freefair.lombok\") version \"8.0\"\n}\n",
        "plugins {\n    kotlin(\"multiplatform\")\n}\n",
    ] {
        assert!(fixes_for(&[("build.gradle.kts", script)], MAIN, LOMBOK_SOURCE, "lombok").1.is_empty(), "{script}");
    }
}

#[test]
fn a_starter_is_not_taken_for_one_whose_name_begins_the_same() {
    let boot = pom(&format!(
        "{BOOT_4_PARENT}  <dependencies>\n    <dependency>\n      <groupId>{BOOT}</groupId>\n      <artifactId>spring-boot-starter-webmvc-test</artifactId>\n    </dependency>\n  </dependencies>\n"
    ));
    let source = "import org.springframework.http.ResponseEntity;\n";
    assert!(fixed(&[("pom.xml", &boot)], MAIN, source, "org").contains("<artifactId>spring-boot-starter-webmvc</artifactId>"));
    assert!(!mentions("'g:spring-boot-starter-webflux'", "spring-boot-starter-web"));
}

#[test]
fn windows_line_endings_and_tabs_are_kept() {
    let before = "<project>\r\n\t<artifactId>app</artifactId>\r\n\t<dependencies>\r\n\t</dependencies>\r\n</project>\r\n";
    let text = fixed(&[("pom.xml", before)], MAIN, LOMBOK_SOURCE, "lombok");
    assert!(text.contains("\t<dependencies>\r\n\t\t<dependency>\r\n\t\t\t<groupId>"), "{text:?}");
    assert_eq!(text.matches('\n').count(), text.matches("\r\n").count());
}

#[test]
fn another_extensions_fix_is_not_answered() {
    let fix = ProjectFix {
        id: "something-else".to_string(),
        title: Vec::new(),
        file: PathBuf::from("/p/pom.xml"),
    };
    assert_eq!(apply(&fix, &pom("")), None);
}
