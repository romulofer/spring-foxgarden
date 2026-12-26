use super::*;

const JACOCO_REPORT: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<!DOCTYPE report PUBLIC "-//JACOCO//DTD Report 1.1//EN" "report.dtd">
<report name="demo">
  <package name="com/example">
    <class name="com/example/Calc" sourcefilename="Calc.java">
      <counter type="INSTRUCTION" missed="3" covered="6"/>
    </class>
    <sourcefile name="Calc.java">
      <line nr="3" mi="0" ci="3" mb="0" cb="0"/>
      <line nr="7" mi="2" ci="0" mb="0" cb="0"/>
      <line nr="9" mi="1" ci="1" mb="0" cb="0"/>
      <line nr="12" mi="0" ci="2" mb="1" cb="1"/>
      <counter type="LINE" missed="2" covered="2"/>
    </sourcefile>
    <counter type="LINE" missed="2" covered="2"/>
  </package>
</report>"#;

#[test]
fn parses_a_real_jacoco_xml_report() {
    let files = parse_jacoco_xml(JACOCO_REPORT).unwrap();
    assert_eq!(files.len(), 1);
    let (path, lines) = &files[0];
    assert_eq!(path, "com/example/Calc.java");
    assert_eq!(lines.len(), 4);
    // nr=3 (0-based line 2): instructions fully covered, no branches -> Covered.
    assert_eq!(
        lines.iter().find(|l| l.line == 2).unwrap().status,
        CoverageStatus::Covered
    );
    // nr=7 (line 6): instructions fully missed -> Missed.
    assert_eq!(
        lines.iter().find(|l| l.line == 6).unwrap().status,
        CoverageStatus::Missed
    );
    // nr=9 (line 8): instructions split, zero branches -> Partial from
    // instruction counters alone.
    assert_eq!(
        lines.iter().find(|l| l.line == 8).unwrap().status,
        CoverageStatus::Partial
    );
    // nr=12 (line 11): instructions FULLY covered (mi=0) but its own
    // branch is split -> still Partial, proving "mi=0 => Covered" alone
    // is wrong without also checking the branch counters.
    assert_eq!(
        lines.iter().find(|l| l.line == 11).unwrap().status,
        CoverageStatus::Partial
    );
}

#[test]
fn line_status_matches_the_decompiled_jacoco_algorithm() {
    assert_eq!(line_status(0, 0, 0, 0), None); // EMPTY, real reports never emit this
    assert_eq!(line_status(1, 0, 0, 0), Some(CoverageStatus::Missed));
    assert_eq!(line_status(0, 1, 0, 0), Some(CoverageStatus::Covered));
    assert_eq!(line_status(1, 1, 0, 0), Some(CoverageStatus::Partial));
    assert_eq!(line_status(0, 1, 1, 1), Some(CoverageStatus::Partial)); // mi=0 but branch split
    assert_eq!(line_status(0, 1, 1, 0), Some(CoverageStatus::Partial)); // mi=0 but branch fully missed
}

#[test]
fn resolve_source_file_finds_the_standard_maven_layout() {
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("src/main/java/com/example");
    std::fs::create_dir_all(&src).unwrap();
    std::fs::write(src.join("Calc.java"), "").unwrap();
    assert_eq!(
        resolve_source_file(dir.path(), "com/example/Calc.java"),
        Some(src.join("Calc.java"))
    );
}

#[test]
fn resolve_source_file_is_none_when_nothing_matches() {
    let dir = tempfile::tempdir().unwrap();
    assert_eq!(resolve_source_file(dir.path(), "com/example/Calc.java"), None);
}

#[test]
fn coverage_command_pins_the_jacoco_plugin_version_and_exact_exec_path() {
    let dir = tempfile::tempdir().unwrap();
    let args = command(MAVEN, dir.path()).unwrap().args;
    assert!(
        args.iter()
            .any(|a| a.contains("jacoco-maven-plugin:0.8.12:prepare-agent"))
    );
    assert!(args.iter().any(|a| a == "test"));
    assert!(args.iter().any(|a| a.contains("jacoco-maven-plugin:0.8.12:report")));
    assert!(args.iter().any(|a| a.contains("maven.test.failure.ignore=true")));
}

#[test]
fn resolve_coverage_paths_drops_entries_that_dont_resolve() {
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("src/main/java/com/example");
    std::fs::create_dir_all(&src).unwrap();
    std::fs::write(src.join("Calc.java"), "").unwrap();
    let parsed = vec![
        (
            "com/example/Calc.java".to_string(),
            vec![LineCoverage {
                line: 0,
                status: CoverageStatus::Covered,
            }],
        ),
        (
            "com/example/Missing.java".to_string(),
            vec![LineCoverage {
                line: 0,
                status: CoverageStatus::Missed,
            }],
        ),
    ];
    let resolved = resolve_coverage_paths(dir.path(), parsed);
    assert_eq!(resolved.len(), 1);
    assert_eq!(resolved[0].0, src.join("Calc.java"));
}

/// Each module writes a report of its own; a Kotlin file may lie in a folder
/// without the packages' common root, and in any source set.
#[test]
fn the_reports_of_every_module_are_read() {
    let dir = tempfile::tempdir().unwrap();
    let write = |path: &str, text: &str| {
        let file = dir.path().join(path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, text).unwrap();
        dir.path().join(path)
    };
    let report = |file: &str| {
        format!("<report><package name=\"com/example\"><sourcefile name=\"{file}\"><line nr=\"1\" mi=\"0\" ci=\"1\" mb=\"0\" cb=\"0\"/></sourcefile></package></report>")
    };
    assert!(results(GRADLE, dir.path()).unwrap().is_err(), "nothing ran");
    let java = write("app/src/main/java/com/example/Calc.java", "package com.example;\n");
    let kotlin = write("shared/src/commonMain/kotlin/Clock.kt", "package com.example\n");
    let stale = write("app/build/reports/foxgarden-coverage.xml", &report("Calc.java"));
    write("shared/build/reports/foxgarden-coverage.xml", &report("Clock.kt"));

    let files: Vec<PathBuf> = results(GRADLE, dir.path()).unwrap().unwrap().into_iter().map(|(path, _)| path).collect();
    assert_eq!(files, [java, kotlin]);
    command(GRADLE, dir.path()).unwrap();
    assert!(!stale.exists(), "a run that fails early must not show the one before");
    assert!(results("npm", dir.path()).is_none());
}

/// `FOXGARDEN_COVERAGE_PROJECT` is a project with tests; prints what they cover.
#[test]
#[ignore = "needs a project and its build tool"]
fn a_real_project_is_measured() {
    let root = PathBuf::from(std::env::var("FOXGARDEN_COVERAGE_PROJECT").expect("set FOXGARDEN_COVERAGE_PROJECT"));
    let tool = if root.join("pom.xml").is_file() { MAVEN } else { GRADLE };
    let output = command(tool, &root).unwrap().to_command().output().unwrap();
    println!("{}{}", String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr));
    assert!(output.status.success());
    for (path, lines) in results(tool, &root).unwrap().unwrap() {
        println!("covered {}: {lines:?}", path.strip_prefix(&root).unwrap().display());
    }
}
