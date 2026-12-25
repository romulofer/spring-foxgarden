use std::path::PathBuf;

use fg_extension::ProjectFix;

use super::*;

use crate::maven::parse_pom;
use crate::missing_dependency::build::mentions;
use crate::missing_dependency::libraries::{BOOT, LOMBOK_VERSION, TEST_STARTER};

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

/// Where nothing says which JDK the build runs on.
fn apply(fix: &ProjectFix, text: &str) -> Option<String> {
    apply_with(fix, text, None)
}

/// The build file after the only fix offered for `source`'s `needle`.
fn fixed(files: &[(&str, &str)], path: &str, source: &str, needle: &str) -> String {
    let (_dir, fixes) = fixes_for(files, path, source, needle);
    assert_eq!(fixes.len(), 1, "{fixes:?}");
    let file = fixes[0].file.as_ref().unwrap();
    let text = std::fs::read_to_string(file).unwrap();
    let fixed = apply(&fixes[0], &text).expect("the fix applies");
    std::fs::write(file, &fixed).unwrap();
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
    let told = "<proc>full</proc>";
    let release = |release: u32| {
        pom(&format!("  <properties>\n    <maven.compiler.release>{release}</maven.compiler.release>\n  </properties>\n"))
    };
    let text = fixed(&[("pom.xml", &release(25))], MAIN, LOMBOK_SOURCE, "lombok");
    assert!(text.contains(told), "{text}");
    assert!(!fixed(&[("pom.xml", &release(21))], MAIN, LOMBOK_SOURCE, "lombok").contains(told));

    // Said by the parent: the module has neither dependencies nor a build yet.
    let module = pom("");
    let files = [("pom.xml", release(25)), ("app/pom.xml", module)];
    let files: Vec<(&str, &str)> = files.iter().map(|(name, text)| (*name, text.as_str())).collect();
    let text = fixed(&files, &format!("app/{MAIN}"), LOMBOK_SOURCE, "lombok");
    assert!(text.contains(told) && text.contains("  </dependencies>\n  <build>\n    <plugins>\n"), "{text}");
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
    assert!(!text.contains("<proc>"));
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
        file: Some(PathBuf::from("/p/pom.xml")),
        import: None,
    };
    assert_eq!(apply(&fix, &pom("")), None);
}

#[test]
fn a_fix_that_names_no_file_rewrites_nothing() {
    let (_dir, mut fixes) = fixes_for(&[("pom.xml", &pom(""))], MAIN, LOMBOK_SOURCE, "lombok");
    let mut fix = fixes.remove(0);
    assert!(apply(&fix, &pom("")).is_some());
    fix.file = None;
    assert_eq!(apply(&fix, &pom("")), None);
}

#[test]
fn a_well_known_annotation_used_without_an_import_is_imported_too() {
    let source = "package com.example;\n\n@Data\npublic class Task {}\n";
    for needle in ["@Data", "Data"] {
        let (_dir, fixes) = fixes_for(&[("pom.xml", &pom(""))], MAIN, source, needle);
        assert_eq!(fixes.len(), 1, "{needle}");
        assert_eq!(fixes[0].import.as_deref(), Some("lombok.Data"));
        assert_eq!(LocalizedText::pick(&fixes[0].title, "en-US"), Some("Add lombok to pom.xml and import Data"));
    }
    let text = fixed(&[("pom.xml", &pom(""))], MAIN, source, "Data");
    assert!(text.contains("<artifactId>lombok</artifactId>"), "{text}");

    let imported = fixes_for(&[("pom.xml", &pom(""))], MAIN, LOMBOK_SOURCE, "@Data").1;
    assert_eq!(imported[0].import, None);
    let wildcard = "import lombok.*;\n@Data\nclass Task {}\n";
    assert_eq!(fixes_for(&[("pom.xml", &pom(""))], MAIN, wildcard, "@Data").1[0].import, None);
    let log = "import lombok.*;\n@Slf4j\nclass Task {}\n";
    let fixes = fixes_for(&[("pom.xml", &pom(""))], MAIN, log, "@Slf4j").1;
    assert_eq!(fixes[0].import.as_deref(), Some("lombok.extern.slf4j.Slf4j"));
}

#[test]
fn a_name_that_only_reads_like_a_well_known_one_offers_nothing() {
    let boot = pom(BOOT_4_PARENT);
    let files = [("pom.xml", boot.as_str())];
    for (source, needle) in [
        ("class A { Data data; }", "Data"),
        ("class A { @ResponseEntity int a; }", "ResponseEntity"),
        ("class A { Object o = b.ResponseEntity; }", "ResponseEntity"),
        ("import com.acme.Data;\n@Data class A {}", "@Data"),
        ("@Value(\"${a}\") class A {}", "@Value"),
        ("@Test class A {}", "@Test"),
        ("class A { void a() { assertThat(1); } }", "assertThat"),
    ] {
        assert!(fixes_for(&files, MAIN, source, needle).1.is_empty(), "{source}");
    }
}

#[test]
fn names_of_spring_libraries_are_known_without_an_import() {
    let boot = pom(BOOT_4_PARENT);
    let files = [("pom.xml", boot.as_str())];
    let import = |path: &str, source: &str, needle: &str| {
        let fix = fixes_for(&files, path, source, needle).1.pop()?;
        Some((fix.id, fix.import?))
    };
    let expected = |id: &str, name: &str| Some((id.to_string(), name.to_string()));
    assert_eq!(
        import(MAIN, "@RestController class A {}", "@"),
        expected("spring-boot-starter-web", "org.springframework.web.bind.annotation.RestController")
    );
    assert_eq!(
        import(MAIN, "interface A extends JpaRepository<B, Long> {}", "Jpa"),
        expected("spring-boot-starter-data-jpa", "org.springframework.data.jpa.repository.JpaRepository")
    );
    assert_eq!(import(TEST, "class A { @Test void a() {} }", "@"), expected("spring-boot-starter-test", "org.junit.jupiter.api.Test"));
    assert_eq!(
        import("src/main/kotlin/A.kt", "class A(@field:NotBlank val a: String)", "NotBlank"),
        expected("spring-boot-starter-validation", "jakarta.validation.constraints.NotBlank")
    );
    assert_eq!(import("src/main/kotlin/A.kt", "@Data class A", "Data"), None);
}

#[test]
fn a_jakarta_name_is_imported_only_where_spring_boot_uses_that_package() {
    let source = "@Entity class A {}";
    let boot_4 = pom(BOOT_4_PARENT);
    assert_eq!(fixes_for(&[("pom.xml", &boot_4)], MAIN, source, "@").1.len(), 1);
    for version in ["2.7.18", "${boot.version}"] {
        let other = boot_4.replace("4.2.0", version);
        assert!(fixes_for(&[("pom.xml", &other)], MAIN, source, "@").1.is_empty(), "{version}");
    }
}

#[test]
fn every_well_known_name_belongs_to_a_known_library_and_is_listed_once() {
    let all = || [lombok::ANNOTATIONS, ANNOTATIONS, SHARED_ANNOTATIONS, STATIC_METHODS, TYPES].into_iter().flatten();
    let mut names: Vec<&str> = all().map(|path| simple_name(path)).collect();
    for path in all() {
        assert!(library_providing(path).is_some(), "{path}");
    }
    let listed = names.len();
    names.sort_unstable();
    names.dedup();
    assert_eq!(names.len(), listed);
}

#[test]
fn a_name_several_libraries_share_is_named_in_full() {
    let boot = pom(BOOT_4_PARENT);
    let fix = |source: &str, needle: &str| {
        let fix = fixes_for(&[("pom.xml", &boot)], MAIN, source, needle).1.pop()?;
        Some(LocalizedText::pick(&fix.title, "en-US").unwrap().to_string())
    };
    assert_eq!(
        fix("class A { @Id Long id; }", "@Id").as_deref(),
        Some("Add spring-boot-starter-data-jpa to pom.xml and import jakarta.persistence.Id")
    );
    assert_eq!(fix("@NonNull class A {}", "NonNull").as_deref(), Some("Add lombok to pom.xml and import lombok.NonNull"));
}

#[test]
fn a_value_annotation_is_lomboks_only_when_it_gives_no_value() {
    let boot = pom(BOOT_4_PARENT);
    let offered = |source: &str| fixes_for(&[("pom.xml", &boot)], MAIN, source, "@Value").1.len() == 1;
    assert!(offered("@Value\npublic class A {}"));
    assert!(offered("@Value(staticConstructor = \"of\") class A {}"));
    assert!(!offered("class A { @Value(\"${port}\") int port; }"));
    assert!(!offered("class A { @Value(value = \"${port}\") int port; }"));
}

#[test]
fn a_static_method_of_a_test_library_is_imported_with_it() {
    let boot = pom(BOOT_4_PARENT);
    let files = [("pom.xml", boot.as_str())];
    let test = |body: &str| format!("class T {{ void a() {{ {body} }} }}");
    let (_dir, fixes) = fixes_for(&files, TEST, &test("assertThat(1).isOne();"), "assertThat");
    assert_eq!(fixes[0].import.as_deref(), Some("org.assertj.core.api.Assertions.assertThat"));
    assert_eq!(
        LocalizedText::pick(&fixes[0].title, "en-US"),
        Some("Add spring-boot-starter-test to pom.xml and import Assertions.assertThat")
    );
    let wildcard = format!("import static org.mockito.Mockito.*;\n{}", test("verify(a);"));
    assert_eq!(fixes_for(&files, TEST, &wildcard, "verify").1[0].import, None);

    for (body, needle) in [("b.verify(a);", "verify"), ("b\n.verify(a);", "verify"), ("int c = verify;", "verify")] {
        assert!(fixes_for(&files, TEST, &test(body), needle).1.is_empty(), "{body}");
    }
    let kotlin = "fun a() { val b: Int = when (c) { else -> \"\" } }";
    assert!(fixes_for(&files, "src/test/kotlin/A.kt", kotlin, "when").1.is_empty());
}

#[test]
fn spring_boot_4s_test_starters_bring_in_the_general_one() {
    let source = "class T { void a() { assertThat(1); } }";
    let boot = pom(&format!(
        "{BOOT_4_PARENT}  <dependencies>\n    <dependency>\n      <groupId>{BOOT}</groupId>\n      <artifactId>spring-boot-starter-webmvc-test</artifactId>\n    </dependency>\n  </dependencies>\n"
    ));
    assert_eq!(dependencies_offered(&[("pom.xml", &boot)], source, "assertThat"), 0);
    let gradle = |starter: &str| {
        let script = format!(
            "plugins {{\n    id 'org.springframework.boot' version '4.2.0'\n    id 'io.spring.dependency-management' version '1.1.7'\n}}\ndependencies {{\n    testImplementation '{BOOT}:{starter}'\n}}\n"
        );
        dependencies_offered(&[("build.gradle", &script)], source, "assertThat")
    };
    assert_eq!((gradle("spring-boot-starter-webmvc-test"), gradle("spring-boot-starter-webmvc")), (0, 1));
}

#[test]
fn a_test_library_declared_by_itself_is_not_missing() {
    let boot = pom(&format!(
        "{BOOT_4_PARENT}  <dependencies>\n    <dependency>\n      <groupId>org.mockito</groupId>\n      <artifactId>mockito-core</artifactId>\n    </dependency>\n  </dependencies>\n"
    ));
    let source = "class T { @Mock A a; void a() { mock(A.class); assertThat(1); } }";
    let offered = |needle: &str| dependencies_offered(&[("pom.xml", &boot)], source, needle);
    assert_eq!((offered("mock("), offered("assertThat")), (0, 1));
    let of_a_type = fixes_for(&[("pom.xml", &boot)], TEST, source, "@Mock").1;
    assert!(of_a_type.is_empty(), "the language server imports types itself");
}

/// How many of the fixes `fixes_for` finds change the build file.
fn dependencies_offered(files: &[(&str, &str)], source: &str, needle: &str) -> usize {
    fixes_for(files, TEST, source, needle).1.iter().filter(|fix| fix.file.is_some()).count()
}

/// The English titles offered for `body`'s `needle` in a test of a module that
/// declares `artifact`.
fn titles_with(artifact: &str, head: &str, body: &str, needle: &str) -> Vec<String> {
    let pom = pom(&format!(
        "{BOOT_4_PARENT}  <dependencies>\n    <dependency>\n      <groupId>g</groupId>\n      <artifactId>{artifact}</artifactId>\n    </dependency>\n  </dependencies>\n"
    ));
    let source = format!("{head}class T {{ void a() {{ {body} }} }}");
    let (_dir, fixes) = fixes_for(&[("pom.xml", &pom)], TEST, &source, needle);
    assert!(fixes.iter().all(|fix| fix.file.is_none() == fix.title[0].text.starts_with("Import ")));
    fixes.iter().map(|fix| LocalizedText::pick(&fix.title, "en-US").unwrap().to_string()).collect()
}

#[test]
fn a_static_method_of_a_declared_test_library_is_only_imported() {
    let offered = |body: &str, needle: &str| titles_with(TEST_STARTER, "", body, needle);
    assert_eq!(offered("verify(a);", "verify"), ["Import Mockito.verify"]);
    assert_eq!(offered("x(hasSize(3));", "hasSize"), ["Import Matchers.hasSize"]);
    assert_eq!(offered("assertThat(1);", "assertThat"), ["Import Assertions.assertThat", "Import MatcherAssert.assertThat"]);
    assert_eq!(
        offered("fail();", "fail"),
        ["Import org.assertj.core.api.Assertions.fail", "Import org.junit.jupiter.api.Assertions.fail"]
    );
    for (body, needle) in [("b.verify(a);", "verify"), ("int c = verify;", "verify"), ("own();", "own")] {
        assert!(offered(body, needle).is_empty(), "{body}");
    }
}

/// `get` says too little by itself.
#[test]
fn mock_mvcs_methods_are_imported_only_next_to_a_mock_mvc() {
    let body = "mvc.perform(get(\"/\").with(csrf())).andExpect(status().isOk());";
    let mvc = "import org.springframework.test.web.servlet.MockMvc;\n";
    assert_eq!(titles_with(TEST_STARTER, mvc, body, "get"), ["Import MockMvcRequestBuilders.get"]);
    assert_eq!(titles_with(TEST_STARTER, mvc, body, "status"), ["Import MockMvcResultMatchers.status"]);
    assert!(titles_with(TEST_STARTER, "", body, "get").is_empty());
    assert!(titles_with(TEST_STARTER, mvc, body, "csrf").is_empty(), "spring-security-test is not declared");
    let security = "Import SecurityMockMvcRequestPostProcessors.csrf";
    assert_eq!(titles_with("spring-security-test", mvc, body, "csrf"), [security]);
}

/// Only what the module has: another library's method is not there to import.
#[test]
fn a_test_library_declared_by_itself_gives_its_own_methods_alone() {
    assert_eq!(titles_with("hamcrest", "", "assertThat(1);", "assertThat"), ["Import MatcherAssert.assertThat"]);
    assert_eq!(titles_with("mockito-core", "", "x(any());", "any"), ["Import ArgumentMatchers.any"]);
    assert!(titles_with("mockito-core", "", "x(hasSize(3));", "hasSize").is_empty());
}

/// The error is then about the arguments, say.
#[test]
fn a_static_method_that_is_imported_already_offers_nothing() {
    for import in ["org.mockito.Mockito.verify", "org.mockito.Mockito.*"] {
        assert!(titles_with(TEST_STARTER, &format!("import static {import};\n"), "verify(a);", "verify").is_empty(), "{import}");
    }
}

#[test]
fn lombok_is_made_to_run_on_a_jdk_newer_than_the_release() {
    let before = pom(&format!("{BOOT_4_PARENT}  <properties>\n    <java.version>21</java.version>\n  </properties>\n"));
    let (_dir, fixes) = fixes_for(&[("pom.xml", &before)], MAIN, LOMBOK_SOURCE, "lombok");
    let says_proc = |compiler| apply_with(&fixes[0], &before, compiler).unwrap().contains("<proc>full<");
    assert!(says_proc(Some(26)));
    assert!(!says_proc(Some(21)));
    assert!(!says_proc(None));
}
