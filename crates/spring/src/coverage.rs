//! Running "Run with Coverage" and parsing the resulting JaCoCo reports into
//! per-line hit/miss/partial marks.
//!
//! Gradle gets an init script that applies its own `jacoco` plugin and adds a
//! task for the report ([`GRADLE_SCRIPT`]); the project's build files stay as
//! they are. For Maven: no `pom.xml` edits and no standalone jar downloads: `jacoco-maven-
//! plugin`'s own `prepare-agent`/`report` goals, invoked as bare plugin-
//! goal coordinates alongside `test` on one `mvn` command line, compute and
//! inject the `-javaagent:...=destfile=...` argument themselves and
//! convert the resulting `.exec` to XML — the same "just ask Maven for the
//! goal" approach `build_tools::command` already uses for `test`/`compile`,
//! extended to a plugin that isn't already declared in
//! the project's own `pom.xml`. Maven resolves and caches the plugin jar
//! (and its own JaCoCo agent dependency) into `~/.m2` itself, the same way
//! it resolves every other plugin any `mvn` invocation needs — nothing for
//! this app to download or manage.
//!
//! The line-status algorithm below (`counter_status`/`line_status`) was
//! decompiled from the real `org.jacoco.core.internal.analysis.
//! {CounterImpl,LineImpl}.getStatus()` bytecode in a genuine
//! `org.jacoco.core` jar, not assumed from the report DTD's attribute list
//! (which documents what `mi`/`ci`/`mb`/`cb` count, not how they combine
//! into a status): the overall status is the bitwise OR of the
//! instruction-counter status and the branch-counter status, so a line
//! with `mi=0` (instructions fully covered) but a split branch (`mb>0 &&
//! cb>0`) is still `Partial`, not `Covered` — an easy detail to get
//! backwards.

use std::path::{Path, PathBuf};

use fg_extension::{CommandSpec, CoverageStatus, LineCoverage};
use quick_xml::Reader;
use quick_xml::events::Event;

use crate::build_tools::{GRADLE, MAVEN, gradle_program, gradle_test_tasks, maven_program};
use crate::test_report::{file_of_package, module_dirs};
use crate::xml::attr;

/// The pinned version of JaCoCo, whose Maven plugin is invoked via bare
/// plugin-goal coordinates — a specific, verified-working release, not
/// "whatever's latest," same "pin, don't float" rationale
/// `tool_manager::Tool::recommended_version` already established for
/// Checkstyle/PMD/SpotBugs.
const JACOCO_VERSION: &str = "0.8.12";

/// The process that runs the project's tests and writes the reports [`results`]
/// reads. `None` for a tool this extension does not own.
pub fn command(tool_id: &str, project_root: &Path) -> Option<CommandSpec> {
    // One from an earlier run would be taken for this one's.
    for report in report_paths(tool_id, project_root) {
        let _ = std::fs::remove_file(report);
    }
    match tool_id {
        MAVEN => Some(maven_command(project_root)),
        GRADLE => gradle_command(project_root),
        _ => None,
    }
}

/// Applies the `jacoco` plugin to every module with code for the JVM, and has
/// `foxgardenCoverage` write its report after the tests. The plugin's own report
/// task knows neither a multiplatform module's classes nor that it should write
/// XML. A test that fails must not end the run before the report. JaCoCo's jars
/// come from the project's repositories, in the project's version where it has
/// the plugin already, else in ours, unless Gradle's own is newer.
const GRADLE_SCRIPT: &str = r#"// Written by FoxGarden for "Run with Coverage".
allprojects { p ->
    def measure = { classes ->
        def hadJacoco = p.plugins.hasPlugin("jacoco")
        p.pluginManager.apply("jacoco")
        def parts = { it.tokenize(".-").take(3).collect { part -> part.isInteger() ? part.toInteger() : 0 } }
        def own = parts(p.jacoco.toolVersion), ours = parts("__VERSION__")
        def older = (0..2).findResult { own[it] == ours[it] ? null : own[it] < ours[it] }
        if (!hadJacoco && older) p.jacoco.toolVersion = "__VERSION__"
        p.tasks.withType(Test).configureEach { ignoreFailures = true }
        p.tasks.register("foxgardenCoverage", JacocoReport) {
            mustRunAfter(p.tasks.withType(Test))
            executionData.from(p.fileTree(p.layout.buildDirectory.dir("jacoco")) {
                include(System.getProperty("__TESTS__").tokenize(",").collect { it + ".exec" })
            })
            classDirectories.from(classes)
            reports {
                xml.required = true
                html.required = false
                csv.required = false
                xml.outputLocation = p.layout.buildDirectory.file("reports/foxgarden-coverage.xml")
            }
        }
    }
    p.plugins.withId("java") { measure(p.provider { p.sourceSets.main.output.classesDirs }) }
    p.plugins.withId("org.jetbrains.kotlin.multiplatform") {
        measure(p.provider {
            p.kotlin.targets.findAll { it.platformType.toString() == "jvm" }.collect { it.compilations.main.output.classesDirs }
        })
    }
}
"#;

/// The system property that names the tasks whose tests are measured.
const TESTS_PROPERTY: &str = "foxgarden.coverage.tests";

fn gradle_command(project_root: &Path) -> Option<CommandSpec> {
    let tests = gradle_test_tasks(project_root);
    let script = GRADLE_SCRIPT.replace("__VERSION__", JACOCO_VERSION).replace("__TESTS__", TESTS_PROPERTY);
    let script = match crate::gradle::fixed_script("foxgarden-gradle-coverage.gradle", &script) {
        Ok(script) => script,
        Err(error) => {
            eprintln!("coverage: {error}");
            return None;
        }
    };
    Some(
        CommandSpec::new(gradle_program(project_root), project_root)
            .args(["--console=plain", "--continue", "--init-script"])
            .arg(script.display().to_string())
            .arg(format!("-D{TESTS_PROPERTY}={}", tests.join(",")))
            .args(tests)
            .arg("foxgardenCoverage"),
    )
}

/// Assembles (but does not spawn) the real "Run with Coverage" invocation:
/// **one** `mvn` process running `prepare-agent`, `test`, then `report`
/// back to back in the same reactor session — Maven accepts a mixed goal/
/// phase list on one command line and executes it left to right within one
/// session, the same mechanism `mvn clean package` already relies on, so
/// this needs exactly one `BuildState` stage, not a chained pair.
///
/// `-Dmaven.test.failure.ignore=true` is required, not optional: without
/// it, a real test *failure* makes Maven's default fail-fast behavior
/// abort the whole multi-goal command before `report` ever runs, silently
/// producing no coverage data at all on the exact runs a user most wants
/// to see it for (some tests red, most green) — mirrors `test_command`'s
/// own sibling comment ("a test failure makes the process itself exit
/// non-zero, but the report is still written").
///
/// `-Djacoco.destFile`/`-Djacoco.dataFile` pin the `.exec` path explicitly
/// to `<project_root>/target/jacoco.exec` — explicit beats implicit for a
/// path nothing here reads back directly (only `coverage_report_path`'s
/// own file, written by the `report` goal, is read).
fn maven_command(project_root: &Path) -> CommandSpec {
    let exec_file = project_root.join("target").join("jacoco.exec");
    CommandSpec::new(maven_program(project_root), project_root)
        .arg("-B")
        .arg(format!("-Djacoco.destFile={}", exec_file.display()))
        .arg(format!("-Djacoco.dataFile={}", exec_file.display()))
        .arg("-Dmaven.test.failure.ignore=true")
        .arg(format!(
            "org.jacoco:jacoco-maven-plugin:{JACOCO_VERSION}:prepare-agent"
        ))
        .arg("test")
        .arg(format!(
            "org.jacoco:jacoco-maven-plugin:{JACOCO_VERSION}:report"
        ))
}

/// Where each module's report lands. In Maven's that is the `report` goal's own
/// default
/// (`target/site/jacoco/jacoco.xml`, from Maven's own Super POM default
/// `reporting.outputDirectory = ${project.build.directory}/site`), which
/// this can't override via `-D` when invoked as a bare goal (the real
/// `report` mojo's `outputDirectory`/`formats` have no bound user
/// property, only a `pom.xml` `<configuration>`, which this feature
/// deliberately never touches). Same "hardcode the tool's own well-known
/// convention" `test_report::test_report_dir` uses for Surefire's own
/// `target/surefire-reports`.
fn report_paths(tool_id: &str, project_root: &Path) -> Vec<PathBuf> {
    let within = if tool_id == MAVEN { "target/site/jacoco/jacoco.xml" } else { "build/reports/foxgarden-coverage.xml" };
    module_dirs(project_root).into_iter().map(|module| module.join(within)).collect()
}

/// `ICounter`'s own status bits, decompiled: `FULLY_COVERED = 2` when
/// `covered > 0`, OR'd with `NOT_COVERED = 1` when `missed > 0` — so
/// `covered=0,missed=0` is `0` (`EMPTY`), `covered>0,missed>0` is `3`.
fn counter_status(missed: u32, covered: u32) -> u8 {
    let mut status = if covered > 0 { 2 } else { 0 };
    if missed > 0 {
        status |= 1;
    }
    status
}

/// Decompiled from `LineImpl.getStatus()`: the overall line status is the
/// bitwise OR of the instruction-counter status and the branch-counter
/// status (a branchless line has `mb=cb=0`, contributing `0`/`EMPTY` to
/// the OR, so it never affects branch-free lines). `None` only for the
/// `EMPTY` case (`mi=ci=mb=cb=0`), which a real `jacoco.xml` never emits
/// as a `<line>` element at all — this only defends against a malformed
/// input, not something a genuine JaCoCo run produces.
fn line_status(mi: u32, ci: u32, mb: u32, cb: u32) -> Option<CoverageStatus> {
    match counter_status(mi, ci) | counter_status(mb, cb) {
        1 => Some(CoverageStatus::Missed),
        2 => Some(CoverageStatus::Covered),
        3 => Some(CoverageStatus::Partial),
        _ => None,
    }
}

/// Parses `jacoco.xml` into `(package/sourcefile.ext, lines)` pairs — the
/// first half already slash-joined VM notation straight from `<package
/// name="com/example">` + `<sourcefile name="Calc.java">`
/// (`"com/example/Calc.java"`), **not** a dotted classname needing
/// `.replace('.', "/")` the way `test_source_file`'s own classname-based
/// resolver needs — an easy detail to get backwards since every other
/// source-file resolver in this codebase starts from a dotted FQCN
/// instead. Pure/no I/O, `quick_xml::Reader` streaming parser, same idiom
/// as `parse_junit_xml`: `<class>`/`<method>`/`<counter>` elements are
/// read past via the catch-all arm, since only `<package>`, `<sourcefile>`,
/// and `<line>` carry anything this needs.
pub fn parse_jacoco_xml(xml: &str) -> Result<Vec<(String, Vec<LineCoverage>)>, String> {
    let mut reader = Reader::from_str(xml);
    let mut results = Vec::new();
    let mut package = String::new();
    let mut current: Option<(String, Vec<LineCoverage>)> = None;

    loop {
        match reader.read_event().map_err(|e| e.to_string())? {
            Event::Eof => break,
            Event::Start(e) if e.local_name().as_ref() == b"package" => {
                package = attr(&e, b"name")?.unwrap_or_default();
            }
            Event::Start(e) if e.local_name().as_ref() == b"sourcefile" => {
                let name = attr(&e, b"name")?.unwrap_or_default();
                let path = if package.is_empty() {
                    name
                } else {
                    format!("{package}/{name}")
                };
                current = Some((path, Vec::new()));
            }
            Event::Empty(e) if e.local_name().as_ref() == b"line" && current.is_some() => {
                let count =
                    |a: &[u8]| -> Result<u32, String> { Ok(attr(&e, a)?.and_then(|v| v.parse().ok()).unwrap_or(0)) };
                let Some(nr) = attr(&e, b"nr")?.and_then(|v| v.parse::<usize>().ok()) else {
                    continue;
                };
                if let Some(status) = line_status(count(b"mi")?, count(b"ci")?, count(b"mb")?, count(b"cb")?)
                    && let Some((_, lines)) = current.as_mut()
                {
                    lines.push(LineCoverage {
                        line: nr.saturating_sub(1),
                        status,
                    });
                }
            }
            Event::End(e) if e.local_name().as_ref() == b"sourcefile" => {
                if let Some(entry) = current.take() {
                    results.push(entry);
                }
            }
            _ => {}
        }
    }

    Ok(results)
}

/// The file of `module` that JaCoCo reports as `relative` (already slash-joined,
/// `"com/example/Calc.java"`): in the folder of its package in any source set,
/// `src/main` before `src/test` and `src/commonMain`. A Kotlin file's folder may
/// leave out the packages' common root, so one that says it is in the package is
/// taken else.
pub fn resolve_source_file(module: &Path, relative: &str) -> Option<PathBuf> {
    let roots: Vec<PathBuf> = source_sets(module).iter().flat_map(|set| ["java", "kotlin"].map(|language| set.join(language))).collect();
    let (package, name) = relative.rsplit_once('/').unwrap_or(("", relative));
    let conventional = roots.iter().map(|root| root.join(relative)).find(|path| path.is_file());
    conventional.or_else(|| {
        let is_kotlin = name.ends_with(".kt");
        roots.iter().filter(|_| is_kotlin).find_map(|root| file_of_package(root, name, &package.replace('/', ".")))
    })
}

fn source_sets(module: &Path) -> Vec<PathBuf> {
    let folders = std::fs::read_dir(module.join("src")).into_iter().flatten().flatten().map(|entry| entry.path());
    let mut sets: Vec<PathBuf> = folders.filter(|path| path.is_dir()).collect();
    sets.sort_by_key(|path| (!path.ends_with("main"), path.clone()));
    sets
}

/// Resolves every parsed entry's own relative path via
/// `resolve_source_file`, dropping any that don't resolve to a real file
/// (a generated/annotation-processed class, or a nonstandard layout).
pub fn resolve_coverage_paths(
    module: &Path,
    parsed: Vec<(String, Vec<LineCoverage>)>,
) -> Vec<FileCoverage> {
    parsed
        .into_iter()
        .filter_map(|(relative, lines)| resolve_source_file(module, &relative).map(|path| (path, lines)))
        .collect()
}

/// A source file and what is known of its lines.
type FileCoverage = (PathBuf, Vec<LineCoverage>);

/// The last coverage run's reports, one for each module that has any, resolved to
/// real source files: what the editor asks for once a coverage run exits
/// successfully. `None` for a tool this extension does not own.
pub fn results(tool_id: &str, project_root: &Path) -> Option<Result<Vec<FileCoverage>, String>> {
    if ![MAVEN, GRADLE].contains(&tool_id) {
        return None;
    }
    let mut found = Vec::new();
    let mut is_any = false;
    for (module, report) in module_dirs(project_root).iter().zip(report_paths(tool_id, project_root)) {
        let Ok(xml) = std::fs::read_to_string(&report) else { continue };
        is_any = true;
        match parse_jacoco_xml(&xml) {
            Ok(parsed) => found.extend(resolve_coverage_paths(module, parsed)),
            Err(error) => return Some(Err(format!("{}: {error}", report.display()))),
        }
    }
    Some(if is_any { Ok(found) } else { Err("no module wrote a coverage report".to_string()) })
}

#[cfg(test)]
#[path = "coverage_test.rs"]
mod coverage_test;
