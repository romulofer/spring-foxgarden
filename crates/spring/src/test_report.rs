//! Parsing a test run's own JUnit-XML report: Maven Surefire's `target/
//! surefire-reports/TEST-<FQCN>.xml` and Gradle's `build/test-results/
//! test/TEST-<FQCN>.xml` are, once actually compared side by side against
//! real output (not assumed from either tool's docs), the *same* JUnit-XML
//! schema at the structural level both tools happen to have converged
//! on — one `<testsuite>` per test class, one `<testcase name="" classname=
//! "">` per test method, a nested `<failure>`/`<error>`/`<skipped>` marking
//! anything that isn't a plain pass. `parse_junit_xml` reads either shape
//! with the same code.
//!
//! Two real, found-not-assumed differences between the two tools' own
//! reports, both handled here:
//! - Maven wraps a `<failure>`/`<error>`'s own text in `<![CDATA[...]]>`;
//!   Gradle's is plain element text. `quick_xml` surfaces these as two
//!   different event kinds (`Event::CData` vs. `Event::Text`) — both are
//!   read into the same `detail` field.
//! - Gradle's own `<testcase name="...">` keeps JUnit 5's `()` suffix on a
//!   parameterless test method's display name (`"addIsBroken()"`); Maven's
//!   Surefire report strips it (`"addIsBroken"`). `parse_junit_xml` strips
//!   a trailing `"()"` unconditionally so a case's `name` reads the same
//!   regardless of which tool produced the report.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use fg_extension::{TestCase, TestFailureLocation, TestOutcome};
use quick_xml::Reader;
use quick_xml::events::Event;

use crate::build_tools::{GRADLE, MAVEN};
use crate::xml::attr;

/// Where a test run of `tool_id` writes its JUnit-XML reports in `module`, one
/// of `project_root`'s: `TEST-<FQCN>.xml` per test class for both tools. Gradle
/// has a directory for each task.
fn test_report_dirs(tool_id: &str, project_root: &Path) -> Vec<PathBuf> {
    let within: Vec<PathBuf> = match tool_id {
        MAVEN => vec![Path::new("target").join("surefire-reports")],
        GRADLE => {
            let results = Path::new("build").join("test-results");
            crate::build_tools::gradle_test_tasks(project_root).iter().map(|task| results.join(task)).collect()
        }
        _ => return Vec::new(),
    };
    module_dirs(project_root).iter().flat_map(|module| within.iter().map(|dir| module.join(dir))).collect()
}

/// Where any task of `tool_id` run in `dir` may have written such reports:
/// Failsafe's of the integration tests too, and those of each Gradle task.
fn task_report_dirs(tool_id: &str, dir: &Path) -> Vec<PathBuf> {
    let modules = module_dirs(dir);
    match tool_id {
        MAVEN => modules
            .iter()
            .flat_map(|module| ["surefire-reports", "failsafe-reports"].map(|name| module.join("target").join(name)))
            .collect(),
        GRADLE => modules
            .iter()
            .flat_map(|module| std::fs::read_dir(module.join("build").join("test-results")).into_iter().flatten().flatten())
            .map(|entry| entry.path())
            .collect(),
        _ => Vec::new(),
    }
}

/// Directories a module is not looked for in.
const SKIPPED_DIRS: [&str; 6] = ["build", "target", "node_modules", "out", "bin", "src"];

/// How far below the project root a subproject is looked for: `app`, then
/// `libs/core`-style layouts.
const MODULE_DEPTH: usize = 2;

/// `project_root` and the subproject directories below it, root first. A
/// multi-module build keeps each module's reports and test sources in its own
/// directory, so both are looked for in every one of these.
pub(crate) fn module_dirs(project_root: &Path) -> Vec<PathBuf> {
    let mut found = vec![project_root.to_path_buf()];
    let mut level = vec![project_root.to_path_buf()];
    for _ in 0..MODULE_DEPTH {
        let mut next = Vec::new();
        for dir in &level {
            let Ok(entries) = std::fs::read_dir(dir) else { continue };
            let mut children: Vec<PathBuf> = entries
                .flatten()
                .map(|e| e.path())
                .filter(|p| {
                    p.is_dir()
                        && p.file_name()
                            .and_then(|n| n.to_str())
                            .is_some_and(|n| !n.starts_with('.') && !SKIPPED_DIRS.contains(&n))
                })
                .collect();
            children.sort();
            next.extend(children);
        }
        found.extend(next.iter().cloned());
        level = next;
    }
    found
}

/// Reads and parses every `TEST-*.xml` report the last test run of `tool_id`
/// left behind. A report that can't be read or fails to parse is silently
/// skipped rather than failing the whole scan — a leftover file from a
/// differently-shaped older run shouldn't hide every other class's real
/// results. Empty (no reports directory at all, e.g. the test task never
/// ran) degrades to an empty `Vec`, not an error.
pub fn scan_test_reports(tool_id: &str, project_root: &Path) -> Vec<TestCase> {
    reports_in(&test_report_dirs(tool_id, project_root)).filter_map(|path| read_report(&path)).flatten().collect()
}

/// How far a file's time may be behind the clock: Linux takes it from the last
/// timer tick.
const FILE_CLOCK_LAG: Duration = Duration::from_millis(50);

/// The tests a task of `tool_id`, run in `dir` from `since` on, reported. Those
/// of an earlier run stay out: a task need not run any (`package -DskipTests`).
pub fn scan_task_reports(tool_id: &str, dir: &Path, since: SystemTime) -> Vec<TestCase> {
    let since = since.checked_sub(FILE_CLOCK_LAG).unwrap_or(since);
    reports_in(&task_report_dirs(tool_id, dir))
        .filter(|path| std::fs::metadata(path).and_then(|file| file.modified()).is_ok_and(|written| written >= since))
        .filter_map(|path| Some(without_the_tasks_name(read_report(&path)?, &path)))
        .flatten()
        .collect()
}

/// `cases` of the report at `path` with their classes' own names. Outside of the
/// JVM a Kotlin class is reported with the task before it, which the report's
/// folder is called after: `linuxX64Test.app.ClockTest`.
fn without_the_tasks_name(mut cases: Vec<TestCase>, path: &Path) -> Vec<TestCase> {
    let task = path.parent().and_then(Path::file_name).map(|name| format!("{}.", name.to_string_lossy())).unwrap_or_default();
    for case in &mut cases {
        if let Some(class) = case.classname.strip_prefix(&task) {
            case.classname = class.to_string();
        }
    }
    cases
}

/// The report files in `dirs`.
fn reports_in(dirs: &[PathBuf]) -> impl Iterator<Item = PathBuf> {
    dirs.iter().flat_map(|dir| std::fs::read_dir(dir).into_iter().flatten().flatten()).map(|entry| entry.path()).filter(|path| is_report(path))
}

fn read_report(path: &Path) -> Option<Vec<TestCase>> {
    parse_junit_xml(&std::fs::read_to_string(path).ok()?).ok()
}

/// The longest [`failed_filter`]: Windows takes a command line of 8,191.
const MAX_FILTER_LENGTH: usize = 6000;

/// The filter of `build_tools::test_command` that runs `failed` again.
///
/// A report has the name a test is shown by, which may not be its method's:
/// `@DisplayName`'s in Gradle's, `[2] 2` for a parameterized one's second value.
/// The trace says whether it is, as it goes through that method; where it does
/// not (nor for a failing `@BeforeEach`), all of the class runs.
pub fn failed_filter(failed: &[&TestCase]) -> Option<String> {
    let mut classes: Vec<&str> = Vec::new();
    let mut methods: Vec<(&str, &str)> = Vec::new();
    for case in failed {
        match method_of(case) {
            Some(method) => methods.push((&case.classname, method)),
            None => classes.push(&case.classname),
        }
    }
    let every_class = failed.iter().map(|case| case.classname.as_str()).collect();
    let within = |class: &str, outer: &str| class.strip_prefix(outer).is_some_and(|rest| rest.is_empty() || rest.starts_with('$'));
    let joined = |mut classes: Vec<&str>, methods: &[(&str, &str)]| {
        classes.sort_unstable();
        classes.dedup();
        let whole = classes.iter().filter(|class| !classes.iter().any(|outer| outer != *class && within(class, outer)));
        let mut tests: Vec<String> = whole.map(|class| class.to_string()).collect();
        let single = methods.iter().filter(|(class, _)| !classes.iter().any(|outer| within(class, outer)));
        tests.extend(single.map(|(class, method)| format!("{class}#{method}")));
        tests.sort_unstable();
        tests.dedup();
        tests.join(",")
    };
    [joined(classes, &methods), joined(every_class, &[])]
        .into_iter()
        .find(|filter| !filter.is_empty() && filter.len() <= MAX_FILTER_LENGTH)
}

/// The method `case` is of, if its name tells it and a filter can.
fn method_of(case: &TestCase) -> Option<&str> {
    let method = case.name.split(['(', '[', '{']).next()?.trim_end();
    let is_in_trace = || case.detail.as_ref().is_some_and(|trace| trace.contains(&format!(".{method}(")));
    (!method.is_empty() && !method.contains([',', '+', '#', '%', '!', '*']) && is_in_trace()).then_some(method)
}

/// Forgets what earlier runs reported, so that one that does not get as far as
/// testing, its code not compiling, shows no results. Gradle then runs tests
/// again that it would otherwise take as done.
pub fn remove_reports(tool_id: &str, project_root: &Path) {
    for path in reports_in(&test_report_dirs(tool_id, project_root)) {
        let _ = std::fs::remove_file(path);
    }
}

fn is_report(path: &Path) -> bool {
    path.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with("TEST-") && n.ends_with(".xml"))
}

/// Whether `case` is one a run narrowed to `filter` (`class` or
/// `class#method`, or several separated by commas) covers: the class itself or
/// a nested one, and for a method the test of that name, with the argument list
/// or index a parameterized or repeated test appends.
pub fn matches_filter(case: &TestCase, filter: &str) -> bool {
    filter.split(',').any(|test| matches_test(case, test))
}

fn matches_test(case: &TestCase, filter: &str) -> bool {
    let (class, method) = match filter.split_once('#') {
        Some((class, method)) => (class, Some(method)),
        None => (filter, None),
    };
    let in_class = case.classname == class || case.classname.strip_prefix(class).is_some_and(|rest| rest.starts_with('$'));
    in_class
        && method.is_none_or(|method| {
            case.name.strip_prefix(method).is_some_and(|rest| rest.is_empty() || rest.starts_with(['(', '[', ' ']))
        })
}

/// Parses one JUnit-XML report (either tool's own shape — see this
/// module's own doc comment) into its `TestCase`s. Pure/no I/O.
pub fn parse_junit_xml(xml: &str) -> Result<Vec<TestCase>, String> {
    let mut reader = Reader::from_str(xml);
    let mut cases = Vec::new();
    let mut pending: Option<TestCase> = None;
    let mut capturing_detail = false;

    loop {
        match reader.read_event().map_err(|e| e.to_string())? {
            Event::Eof => break,
            Event::Start(e) if e.local_name().as_ref() == b"testcase" => {
                let classname = attr(&e, b"classname")?.unwrap_or_default();
                let name = attr(&e, b"name")?.unwrap_or_default();
                pending = Some(TestCase {
                    classname,
                    name: strip_parens(&name),
                    outcome: TestOutcome::Passed,
                    detail: None,
                });
            }
            Event::Empty(e) if e.local_name().as_ref() == b"testcase" => {
                let classname = attr(&e, b"classname")?.unwrap_or_default();
                let name = attr(&e, b"name")?.unwrap_or_default();
                cases.push(TestCase {
                    classname,
                    name: strip_parens(&name),
                    outcome: TestOutcome::Passed,
                    detail: None,
                });
            }
            Event::Start(e) if matches!(e.local_name().as_ref(), b"failure" | b"error") && pending.is_some() => {
                let outcome = if e.local_name().as_ref() == b"failure" {
                    TestOutcome::Failed
                } else {
                    TestOutcome::Errored
                };
                if let Some(case) = pending.as_mut() {
                    case.outcome = outcome;
                    case.detail = Some(String::new());
                }
                capturing_detail = true;
            }
            Event::Empty(e) if matches!(e.local_name().as_ref(), b"failure" | b"error") && pending.is_some() => {
                let outcome = if e.local_name().as_ref() == b"failure" {
                    TestOutcome::Failed
                } else {
                    TestOutcome::Errored
                };
                if let Some(case) = pending.as_mut() {
                    case.outcome = outcome;
                    case.detail = Some(attr(&e, b"message")?.unwrap_or_default());
                }
            }
            Event::Empty(e) if e.local_name().as_ref() == b"skipped" && pending.is_some() => {
                if let Some(case) = pending.as_mut() {
                    case.outcome = TestOutcome::Skipped;
                }
            }
            Event::Text(t) if capturing_detail => {
                let text = t.decode().map_err(|e| e.to_string())?;
                if let Some(case) = pending.as_mut()
                    && let Some(detail) = case.detail.as_mut()
                {
                    detail.push_str(&text);
                }
            }
            Event::CData(t) if capturing_detail => {
                let text = t.decode().map_err(|e| e.to_string())?;
                if let Some(case) = pending.as_mut()
                    && let Some(detail) = case.detail.as_mut()
                {
                    detail.push_str(&text);
                }
            }
            Event::End(e) if matches!(e.local_name().as_ref(), b"failure" | b"error") => {
                capturing_detail = false;
            }
            Event::End(e) if e.local_name().as_ref() == b"testcase" => {
                if let Some(case) = pending.take() {
                    cases.push(case);
                }
            }
            _ => {}
        }
    }

    Ok(cases)
}

fn strip_parens(name: &str) -> String {
    name.strip_suffix("()").unwrap_or(name).to_string()
}

/// Source languages a test class can be written in, as `(source directory,
/// file extension)`. A Kotlin class may sit under `src/test/java` and a Java
/// one under `src/test/kotlin`, so every pairing is tried.
const TEST_SOURCES: [(&str, &str); 4] = [("java", "java"), ("kotlin", "kt"), ("kotlin", "java"), ("java", "kt")];

/// The most likely source file for `classname`'s own test — standard
/// Maven/Gradle layout (`src/test/java/<package/path>/<ClassName>.java`, or
/// `src/test/kotlin/...` with `.kt`), the convention both tools' own
/// scaffolding uses, in the project root or one of its modules, then in their
/// other folders of tests (`test_source_sets`). `None` when no such file exists rather than guessing
/// further (a nonstandard source layout, a generated class, or a Kotlin file
/// named after something other than its class, which only a failure's stack trace
/// tells: `test_source_file_named`) — the caller shows the
/// pass/fail summary regardless, just without a click-to-jump for that one row.
pub fn test_source_file(project_root: &Path, classname: &str) -> Option<PathBuf> {
    let relative = classname.split('$').next().unwrap_or(classname).replace('.', "/");
    module_dirs(project_root).into_iter().find_map(|module| {
        test_source_sets(&module).iter().find_map(|sources| {
            TEST_SOURCES
                .iter()
                .map(|(dir, extension)| sources.join(dir).join(format!("{relative}.{extension}")))
                .find(|candidate| candidate.is_file())
        })
    })
}

/// The folders of `module` that hold tests: `src/test` first, then `src/it`,
/// `src/integrationTest`, a Multiplatform module's `src/jvmTest`.
fn test_source_sets(module: &Path) -> Vec<PathBuf> {
    let named = |path: &Path| path.file_name().and_then(|name| name.to_str()).unwrap_or_default().to_lowercase();
    let folders = std::fs::read_dir(module.join("src")).into_iter().flatten().flatten().map(|entry| entry.path());
    let mut sets: Vec<PathBuf> = folders.filter(|path| named(path).contains("test") || named(path) == "it").collect();
    sets.sort_by_key(|path| (named(path) != "test", named(path)));
    sets
}

/// The file and the 1-based line a failing/errored test's own stack trace
/// blames: those of the first frame in its class or in one nested there, e.g. `at
/// com.example.CalcTest.addIsBroken(CalcTest.java:14)`. JUnit under Maven and
/// under Gradle both print this shape. The *first* such frame is the
/// right one, since every frame above it in the trace belongs to the
/// assertion framework's own internals, not the test itself. `None` when no
/// such frame is found (an exception with no stack trace, or one that never
/// actually re-enters the test's own class, both possible, if rare).
pub fn failure_frame<'d>(detail: &'d str, classname: &str) -> Option<(&'d str, usize)> {
    let class = classname.split('$').next().unwrap_or(classname);
    detail.lines().find_map(|line| {
        let (method, rest) = line.trim_start().strip_prefix("at ")?.split_once('(')?;
        // `app//com.example.CalcTest.add`, after the class loader and the module.
        let method = method.rsplit('/').next()?;
        method.strip_prefix(class).filter(|rest| rest.starts_with(['.', '$']))?;
        let (file, line) = rest.split_once(')')?.0.rsplit_once(':')?;
        Some((file, line.parse().ok()?))
    })
}

/// The source file named `file` of the tests' class `classname`, which has
/// another name: a Kotlin file may declare several classes. Looked for in the
/// folder of the class's package, then in every other one, since Kotlin's folders
/// may leave out the packages' common root, or all of them.
fn test_source_file_named(project_root: &Path, classname: &str, file: &str) -> Option<PathBuf> {
    let package = classname.rsplit_once('.').map_or("", |(package, _)| package);
    let folder: PathBuf = package.split('.').collect();
    let roots: Vec<PathBuf> = module_dirs(project_root)
        .iter()
        .flat_map(|module| test_source_sets(module))
        .flat_map(|sources| ["kotlin", "java"].map(|dir| sources.join(dir)))
        .collect();
    let in_package = roots.iter().map(|root| root.join(&folder).join(file)).find(|path| path.is_file());
    in_package.or_else(|| roots.iter().find_map(|root| file_of_package(root, file, package)))
}

/// The file named `name` anywhere below `dir` that says it is in `package`.
pub(crate) fn file_of_package(dir: &Path, name: &str, package: &str) -> Option<PathBuf> {
    let mut pending = vec![dir.to_path_buf()];
    while let Some(dir) = pending.pop() {
        for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            // Not through a link, which may lead back up.
            if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                pending.push(entry.path());
            } else if entry.file_name() == name && declared_package(&entry.path()) == package {
                return Some(entry.path());
            }
        }
    }
    None
}

/// The package `file` says it is in; empty where it says none.
fn declared_package(file: &Path) -> String {
    let text = std::fs::read_to_string(file).unwrap_or_default();
    let declared = text.lines().find_map(|line| line.trim().strip_prefix("package "));
    declared.map_or_else(String::new, |package| package.trim().trim_end_matches(';').replace('`', ""))
}

/// Where a failing `case` actually lives, for click-to-jump: the file and the
/// line its own stack trace blames, else the standard Maven/Gradle test source
/// path for its class, at the test function (a native trace has no lines), or at
/// line 1.
pub fn failure_location(project_root: &Path, case: &TestCase) -> Option<TestFailureLocation> {
    let frame = case.detail.as_deref().and_then(|detail| failure_frame(detail, &case.classname));
    let of_class = test_source_file(project_root, &case.classname);
    let Some((file, line)) = frame else {
        return of_class.map(|path| TestFailureLocation { line: line_of_function(&path, &case.name).unwrap_or(1), path });
    };
    if let Some(path) = of_class.as_ref().filter(|path| path.file_name().is_some_and(|name| name == file)) {
        return Some(TestFailureLocation { path: path.clone(), line });
    }
    match test_source_file_named(project_root, &case.classname, file) {
        Some(path) => Some(TestFailureLocation { path, line }),
        None => of_class.map(|path| TestFailureLocation { path, line: 1 }),
    }
}

/// The 1-based line of `path` that declares the Kotlin function a test is
/// reported by, whose name may come with its target: `tells[linuxX64]`.
fn line_of_function(path: &Path, test: &str) -> Option<usize> {
    let text = std::fs::read_to_string(path).ok()?;
    let name = test.split_once('[').map_or(test, |(name, _)| name).trim_end_matches("()");
    let declared = [format!("fun {name}("), format!("fun `{name}`(")];
    text.lines().position(|line| declared.iter().any(|function| line.contains(function))).map(|at| at + 1)
}

#[cfg(test)]
#[path = "test_report_test.rs"]
mod test_report_test;
