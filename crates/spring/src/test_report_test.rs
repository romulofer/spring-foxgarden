use fg_extension::summarize;

use super::*;

const MAVEN_REPORT: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<testsuite name="com.example.CalcTest" time="0.041" tests="2" errors="0" skipped="0" failures="1">
  <testcase name="addIsBroken" classname="com.example.CalcTest" time="0.022">
    <failure message="expected: &lt;99&gt; but was: &lt;5&gt;" type="org.opentest4j.AssertionFailedError"><![CDATA[org.opentest4j.AssertionFailedError: expected: <99> but was: <5>
	at org.junit.jupiter.api.Assertions.assertEquals(Assertions.java:531)
	at com.example.CalcTest.addIsBroken(CalcTest.java:14)
]]></failure>
  </testcase>
  <testcase name="addWorks" classname="com.example.CalcTest" time="0.001"/>
</testsuite>"#;

const GRADLE_REPORT: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<testsuite name="com.example.CalcTest" tests="2" skipped="0" failures="1" errors="0" time="0.025">
  <properties/>
  <testcase name="addIsBroken()" classname="com.example.CalcTest" time="0.015">
    <failure message="org.opentest4j.AssertionFailedError: expected: &lt;99&gt; but was: &lt;5&gt;" type="org.opentest4j.AssertionFailedError">org.opentest4j.AssertionFailedError: expected: &lt;99&gt; but was: &lt;5&gt;
	at org.junit.jupiter.api.Assertions.assertEquals(Assertions.java:531)
	at com.example.CalcTest.addIsBroken(CalcTest.java:14)
</failure>
  </testcase>
  <testcase name="addWorks()" classname="com.example.CalcTest" time="0.001"/>
  <system-out><![CDATA[]]></system-out>
  <system-err><![CDATA[]]></system-err>
</testsuite>"#;

#[test]
fn parses_a_real_maven_surefire_report() {
    let cases = parse_junit_xml(MAVEN_REPORT).unwrap();
    assert_eq!(cases.len(), 2);
    let failed = cases.iter().find(|c| c.name == "addIsBroken").unwrap();
    assert_eq!(failed.classname, "com.example.CalcTest");
    assert_eq!(failed.outcome, TestOutcome::Failed);
    assert!(failed.detail.as_ref().unwrap().contains("CalcTest.java:14"));
    let passed = cases.iter().find(|c| c.name == "addWorks").unwrap();
    assert_eq!(passed.outcome, TestOutcome::Passed);
    assert!(passed.detail.is_none());
}

#[test]
fn parses_a_real_gradle_test_report() {
    let cases = parse_junit_xml(GRADLE_REPORT).unwrap();
    assert_eq!(cases.len(), 2);
    // Gradle's own `()`-suffixed name is stripped to match Maven's.
    let failed = cases.iter().find(|c| c.name == "addIsBroken").unwrap();
    assert_eq!(failed.outcome, TestOutcome::Failed);
    assert!(failed.detail.as_ref().unwrap().contains("CalcTest.java:14"));
    let passed = cases.iter().find(|c| c.name == "addWorks").unwrap();
    assert_eq!(passed.outcome, TestOutcome::Passed);
}

#[test]
fn summarize_counts_each_outcome() {
    let cases = parse_junit_xml(MAVEN_REPORT).unwrap();
    let summary = summarize(&cases);
    assert_eq!(summary.total, 2);
    assert_eq!(summary.failed, 1);
    assert_eq!(summary.errored, 0);
    assert_eq!(summary.skipped, 0);
    assert_eq!(summary.passed(), 1);
    assert!(!summary.all_passed());
}

#[test]
fn empty_report_directory_yields_no_cases() {
    let dir = tempfile::tempdir().unwrap();
    assert_eq!(scan_test_reports(MAVEN, dir.path()), Vec::new());
}

#[test]
fn failure_frame_finds_the_first_frame_naming_the_tests_own_class() {
    let detail = "org.opentest4j.AssertionFailedError: expected: <99> but was: <5>\n\tat org.junit.jupiter.api.Assertions.assertEquals(Assertions.java:531)\n\tat com.example.CalcTest.addIsBroken(CalcTest.java:14)\n\tat java.base/java.lang.reflect.Method.invoke(Method.java:568)\n";
    assert_eq!(failure_frame(detail, "com.example.CalcTest"), Some(("CalcTest.java", 14)));
}

#[test]
fn failure_frame_is_none_without_a_matching_frame() {
    assert_eq!(failure_frame("no stack trace here", "com.example.CalcTest"), None);
    // Another class whose name only begins like it.
    assert_eq!(failure_frame("\tat com.example.CalcTests.add(CalcTests.java:3)\n", "com.example.CalcTest"), None);
}

#[test]
fn test_source_file_finds_the_standard_layout_path() {
    let dir = tempfile::tempdir().unwrap();
    let test_dir = dir.path().join("src/test/java/com/example");
    std::fs::create_dir_all(&test_dir).unwrap();
    std::fs::write(test_dir.join("CalcTest.java"), "").unwrap();
    assert_eq!(
        test_source_file(dir.path(), "com.example.CalcTest"),
        Some(test_dir.join("CalcTest.java"))
    );
}

#[test]
fn test_source_file_is_none_when_the_file_does_not_exist() {
    let dir = tempfile::tempdir().unwrap();
    assert_eq!(test_source_file(dir.path(), "com.example.CalcTest"), None);
}

#[test]
fn test_source_file_finds_a_kotlin_test_class() {
    let dir = tempfile::tempdir().unwrap();
    let test_dir = dir.path().join("src/test/kotlin/com/example");
    std::fs::create_dir_all(&test_dir).unwrap();
    std::fs::write(test_dir.join("CalcTest.kt"), "").unwrap();
    assert_eq!(
        test_source_file(dir.path(), "com.example.CalcTest"),
        Some(test_dir.join("CalcTest.kt"))
    );
}

#[test]
fn test_source_file_resolves_a_nested_class_to_its_outer_file() {
    let dir = tempfile::tempdir().unwrap();
    let test_dir = dir.path().join("src/test/java/com/example");
    std::fs::create_dir_all(&test_dir).unwrap();
    std::fs::write(test_dir.join("CalcTest.java"), "").unwrap();
    assert_eq!(
        test_source_file(dir.path(), "com.example.CalcTest$Nested"),
        Some(test_dir.join("CalcTest.java"))
    );
}

#[test]
fn failure_frame_reads_a_kotlin_frame() {
    let detail = "org.opentest4j.AssertionFailedError: expected: <99> but was: <5>\n\tat org.junit.jupiter.api.Assertions.assertEquals(Assertions.java:531)\n\tat com.example.CalcTest.addIsBroken(CalcTest.kt:21)\n";
    assert_eq!(failure_frame(detail, "com.example.CalcTest"), Some(("CalcTest.kt", 21)));
}

#[test]
fn a_multi_module_build_is_scanned_module_by_module() {
    let dir = tempfile::tempdir().unwrap();
    let report = |module: &str, class: &str| {
        let reports = dir.path().join(module).join("build/test-results/test");
        std::fs::create_dir_all(&reports).unwrap();
        std::fs::write(
            reports.join(format!("TEST-{class}.xml")),
            format!("<testsuite><testcase name=\"works()\" classname=\"{class}\"/></testsuite>"),
        )
        .unwrap();
    };
    report("core", "com.example.CoreTest");
    report("libs/util", "com.example.UtilTest");
    let mut names: Vec<String> = scan_test_reports(GRADLE, dir.path()).into_iter().map(|c| c.classname).collect();
    names.sort();
    assert_eq!(names, ["com.example.CoreTest", "com.example.UtilTest"]);
}

#[test]
fn a_test_class_is_found_in_the_module_that_holds_it() {
    let dir = tempfile::tempdir().unwrap();
    let test_dir = dir.path().join("core/src/test/kotlin/com/example");
    std::fs::create_dir_all(&test_dir).unwrap();
    std::fs::write(test_dir.join("CoreTest.kt"), "").unwrap();
    assert_eq!(
        test_source_file(dir.path(), "com.example.CoreTest"),
        Some(test_dir.join("CoreTest.kt"))
    );
}

#[test]
fn build_output_is_not_searched_for_modules() {
    let dir = tempfile::tempdir().unwrap();
    let stale = dir.path().join("build/classes/src/test/java/com/example");
    std::fs::create_dir_all(&stale).unwrap();
    std::fs::write(stale.join("CalcTest.java"), "").unwrap();
    assert_eq!(test_source_file(dir.path(), "com.example.CalcTest"), None);
}

fn case(classname: &str, name: &str) -> TestCase {
    TestCase {
        classname: classname.to_string(),
        name: name.to_string(),
        outcome: TestOutcome::Passed,
        detail: None,
    }
}

#[test]
fn a_class_filter_covers_that_class_and_its_nested_ones_only() {
    let filter = "com.example.CalcTest";
    assert!(matches_filter(&case("com.example.CalcTest", "adds"), filter));
    assert!(matches_filter(&case("com.example.CalcTest$Nested", "deep"), filter));
    assert!(!matches_filter(&case("com.example.CalcTestHelper", "adds"), filter));
    assert!(!matches_filter(&case("com.example.OtherTest", "adds"), filter));
}

#[test]
fn a_method_filter_covers_that_test_and_its_parameterized_runs() {
    let filter = "com.example.CalcTest#adds";
    assert!(matches_filter(&case("com.example.CalcTest", "adds"), filter));
    assert!(matches_filter(&case("com.example.CalcTest", "adds(int)"), filter));
    assert!(matches_filter(&case("com.example.CalcTest", "adds[1]"), filter));
    assert!(!matches_filter(&case("com.example.CalcTest", "addsMore"), filter));
    assert!(!matches_filter(&case("com.example.CalcTest", "subtracts"), filter));
}

#[test]
fn a_kotlin_backtick_name_keeps_its_spaces_in_the_filter() {
    let filter = "com.example.CalcTest#subtracts two";
    assert!(matches_filter(&case("com.example.CalcTest", "subtracts two"), filter));
    assert!(matches_filter(&case("com.example.CalcTest", "subtracts two()"), filter));
}

fn failed(classname: &str, name: &str, method: &str) -> TestCase {
    let detail = Some(format!("AssertionFailedError: no\n\tat org.junit.A.fail(A.java:1)\n\tat {classname}.{method}(CalcTest.java:14)"));
    TestCase { outcome: TestOutcome::Failed, detail, ..case(classname, name) }
}

fn filter_of(cases: &[TestCase]) -> Option<String> {
    failed_filter(&cases.iter().collect::<Vec<_>>())
}

#[test]
fn failed_tests_run_again_by_their_methods() {
    let cases = [
        failed("a.CalcTest", "odd(int)[2]", "odd"),
        failed("a.CalcTest", "odd(int)[4]", "odd"),
        failed("a.CalcTest$Inner", "deep", "deep"),
        failed("a.KtTest", "adds two numbers", "adds two numbers"),
    ];
    let filter = filter_of(&cases).unwrap();
    assert_eq!(filter, "a.CalcTest#odd,a.CalcTest$Inner#deep,a.KtTest#adds two numbers");
    assert!(cases.iter().all(|case| matches_filter(case, &filter)));
    assert!(!matches_filter(&case("a.CalcTest", "deep"), &filter));
}

#[test]
fn a_failed_test_without_a_known_method_runs_its_class() {
    let shown_by_another_name = failed("a.CalcTest", "works", "named");
    let of_a_value = failed("a.CalcTest", "[2] 2", "odd");
    let before_it = failed("a.SetTest", "a", "up");
    let nested = failed("a.CalcTest$Inner", "deep", "deep");
    let other = failed("a.CalcTestMore", "b", "b");
    let without_a_trace = TestCase { detail: None, ..failed("a.LateTest", "c", "c") };
    assert_eq!(
        filter_of(&[shown_by_another_name, of_a_value, before_it, nested, other, without_a_trace]).as_deref(),
        Some("a.CalcTest,a.CalcTestMore#b,a.LateTest,a.SetTest")
    );
    let with_a_comma = failed("a.KtTest", "adds one, two", "adds one, two");
    assert_eq!(filter_of(&[with_a_comma]).as_deref(), Some("a.KtTest"));
}

#[test]
fn too_many_failed_tests_run_by_their_classes_and_far_too_many_not_at_all() {
    let of_one_class: Vec<_> = (0..500).map(|n| failed("com.example.CalcTest", &format!("adds{n}"), &format!("adds{n}"))).collect();
    assert_eq!(filter_of(&of_one_class).as_deref(), Some("com.example.CalcTest"));
    let of_many: Vec<_> = (0..500).map(|n| failed(&format!("com.example.Calc{n}Test"), "adds", "adds")).collect();
    assert_eq!(filter_of(&of_many), None);
    assert_eq!(filter_of(&[]), None);
}

#[test]
fn a_tasks_tests_are_those_reported_since_it_began_integration_tests_too() {
    let dir = tempfile::tempdir().unwrap();
    let began = SystemTime::now();
    let report = |at: &str, class: &str, written: SystemTime| {
        let path = dir.path().join(at).join(format!("TEST-{class}.xml"));
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, format!("<testsuite><testcase name='works' classname='{class}'/></testsuite>")).unwrap();
        std::fs::File::options().write(true).open(&path).unwrap().set_modified(written).unwrap();
    };
    let classes = |tool: &str| {
        let mut classes: Vec<String> = scan_task_reports(tool, dir.path(), began).into_iter().map(|case| case.classname).collect();
        classes.sort();
        classes
    };
    report("api/target/surefire-reports", "a.Old", began - Duration::from_secs(60));
    assert!(classes(MAVEN).is_empty(), "no test ran");
    report("api/target/surefire-reports", "a.CalcTest", began);
    report("target/failsafe-reports", "a.CalcIT", began);
    assert_eq!(classes(MAVEN), ["a.CalcIT", "a.CalcTest"]);
    assert_eq!(scan_test_reports(MAVEN, dir.path()).len(), 2, "a test run has no integration tests");

    report("build/test-results/integrationTest", "a.ShopTest", began);
    report("libs/core/build/test-results/jvmTest", "a.CoreTest", began);
    assert_eq!(classes(GRADLE), ["a.CoreTest", "a.ShopTest"]);
}

#[test]
fn a_test_class_is_found_in_any_folder_of_tests() {
    let dir = tempfile::tempdir().unwrap();
    let write = |at: &str| {
        let path = dir.path().join(at);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "").unwrap();
        path
    };
    let jvm = write("shared/src/jvmTest/kotlin/a/CoreTest.kt");
    let integration = write("src/integrationTest/java/a/ShopTest.java");
    let failsafe = write("src/it/java/a/CalcIT.java");
    write("src/main/java/a/Main.java");
    assert_eq!(test_source_file(dir.path(), "a.CoreTest"), Some(jvm));
    assert_eq!(test_source_file(dir.path(), "a.ShopTest"), Some(integration));
    assert_eq!(test_source_file(dir.path(), "a.CalcIT"), Some(failsafe));
    assert_eq!(test_source_file(dir.path(), "a.Main"), None);
    let unit = write("src/test/java/a/ShopTest.java");
    assert_eq!(test_source_file(dir.path(), "a.ShopTest"), Some(unit), "the unit tests' folder first");
}

/// Kotlin lets a file hold several test classes, under any name, and its folders
/// leave out the packages.
#[test]
fn a_failure_leads_to_the_file_its_trace_names_whatever_the_class_is_called() {
    let dir = tempfile::tempdir().unwrap();
    let source = |path: &str, package: &str| {
        let file = dir.path().join("core/src/test/kotlin").join(path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, format!("// tests\npackage {package}\n\nclass ShopTest\n")).unwrap();
        file
    };
    let failed = |classname: &str, frame: &str| {
        let detail = Some(format!("java.lang.AssertionError: no\n\tat org.junit.Assert.fail(Assert.java:89)\n\tat {frame}\n"));
        let case = TestCase { classname: classname.to_string(), name: "sells".to_string(), outcome: TestOutcome::Failed, detail };
        failure_location(dir.path(), &case).map(|at| (at.path, at.line))
    };
    source("other/AllTests.kt", "com.other");
    let flat = source("shop/AllTests.kt", "com.example.shop");
    assert_eq!(failed("com.example.shop.ShopTest", "com.example.shop.ShopTest.sells(AllTests.kt:7)"), Some((flat.clone(), 7)));
    assert_eq!(
        failed("com.example.shop.ShopTest$Open", "app//com.example.shop.ShopTest$Open$sells$1.invoke(AllTests.kt:9)"),
        Some((flat, 9)),
    );
    let in_its_package = source("com/example/shop/AllTests.kt", "com.example.shop");
    assert_eq!(failed("com.example.shop.ShopTest", "com.example.shop.ShopTest.sells(AllTests.kt:7)"), Some((in_its_package, 7)));
    assert_eq!(failed("com.example.shop.ShopTest", "com.example.shop.ShopTest.sells(Gone.kt:7)"), None);

    // With a file of its own name, that one still counts where the trace tells nothing.
    let named = source("com/example/shop/ShopTest.kt", "com.example.shop");
    assert_eq!(failed("com.example.shop.ShopTest", "com.example.shop.Base.sells(Base.kt:7)"), Some((named, 1)));
}

/// What Kotlin/Native writes, run by a task the user named in a configuration.
#[test]
fn a_native_tests_failure_is_found_at_its_function() {
    let dir = tempfile::tempdir().unwrap();
    let write = |path: &str, text: &str| {
        let file = dir.path().join(path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, text).unwrap();
    };
    write("shared/src/commonTest/kotlin/app/ClockTest.kt", "package app\n\nclass ClockTest {\n    @Test\n    fun ticks() {}\n}\n");
    let report = "<testsuite><testcase name=\"ticks[linuxX64]\" classname=\"linuxX64Test.app.ClockTest\"><failure message=\"no\">at 0  test.kexe 0x2f</failure></testcase></testsuite>";
    write("shared/build/test-results/linuxX64Test/TEST-linuxX64Test.app.ClockTest.xml", report);

    let cases = scan_task_reports(GRADLE, dir.path(), SystemTime::UNIX_EPOCH);

    assert_eq!(cases[0].classname, "app.ClockTest");
    let at = failure_location(dir.path(), &cases[0]).unwrap();
    assert!(at.path.ends_with("ClockTest.kt"));
    assert_eq!(at.line, 5);
}
