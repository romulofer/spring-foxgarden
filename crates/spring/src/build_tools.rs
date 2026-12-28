//! Maven and Gradle as contributed build tools (and what runs a source file that
//! neither builds, [`crate::standalone`]): how each one is detected,
//! what process performs each of the core's standard tasks, where it drops
//! compiled output, and what its diagnostic output looks like.
//!
//! Spawning and streaming the process stays on the editor's side — this only
//! describes what to run, which is why everything here returns a
//! [`CommandSpec`] rather than a live `Command`.

use std::path::{Path, PathBuf};

use fg_extension::{BuildProblem, BuildTask, BuildToolContribution, CommandSpec, ProblemSeverity, RunKind, RunTarget};
use foxgarden_gradle_logic::{BuildLogic, Kind};

use crate::coverage;
use crate::java_settings::JavaSettings;

/// The build tool ids this extension registers. Public because a caller that
/// needs to look one up by id should use these rather than a string literal.
pub const MAVEN: &str = "maven";
pub const GRADLE: &str = "gradle";
/// The JDK's or Kotlin's compiler alone, for a file in a folder with no build.
pub const STANDALONE: &str = "java";

/// What the registry detects projects with: the same `pom.xml` vs
/// `build.gradle[.kts]` file-presence check the editor's core used to
/// hardcode, now stated as data.
pub fn contributions() -> Vec<BuildToolContribution> {
    vec![
        BuildToolContribution {
            id: MAVEN.to_string(),
            display_name: "Maven".to_string(),
            marker_files: vec!["pom.xml".to_string()],
        },
        BuildToolContribution {
            id: GRADLE.to_string(),
            display_name: "Gradle".to_string(),
            // The root of several modules needs no build file of its own.
            marker_files: ["build.gradle.kts", "build.gradle", "settings.gradle.kts", "settings.gradle"].map(str::to_string).to_vec(),
        },
        // Claims no folder: `Extension::run_tool` names it.
        BuildToolContribution { id: STANDALONE.to_string(), display_name: "Java".to_string(), marker_files: Vec::new() },
    ]
}

/// The names the tools have on `PATH`. On Windows both are scripts, and
/// starting a program by its bare name finds only an `.exe`.
pub(crate) const MAVEN_ON_PATH: &str = if cfg!(windows) { "mvn.cmd" } else { "mvn" };
pub(crate) const GRADLE_ON_PATH: &str = if cfg!(windows) { "gradle.bat" } else { "gradle" };

/// Prefers a project-pinned `mvnw`/`mvnw.cmd` over a bare `mvn` on `PATH`,
/// mirroring `gradle_program`'s own "prefer what the project actually
/// specifies" wrapper-first choice. The wrapper matters for more than the
/// Maven version: an editor started from a desktop launcher does not get
/// the login shell's `PATH` (sdkman, asdf), so a bare `mvn` may not be found
/// at all while the project's own `mvnw` always is.
pub(crate) fn maven_program(project_root: &Path) -> PathBuf {
    maven_wrapper(project_root).unwrap_or_else(|| PathBuf::from(MAVEN_ON_PATH))
}

/// The wrapper for `module_root` in a Maven build: `module_root`'s own, or
/// the nearest one up the chain of directories that still hold a `pom.xml`
/// (a multi-module project ships one `mvnw`, at its root). A bare `mvn` when
/// none is found.
pub(crate) fn maven_program_for_module(module_root: &Path) -> PathBuf {
    module_root
        .ancestors()
        .take_while(|dir| dir.join("pom.xml").is_file())
        .find_map(maven_wrapper)
        .unwrap_or_else(|| PathBuf::from(MAVEN_ON_PATH))
}

/// `dir`'s own `mvnw`/`mvnw.cmd`, if it has one. Two platform-gated bodies,
/// not one that picks the extension internally: `mvnw` is a POSIX shell
/// script with no PE header, so launching it directly on Windows fails
/// outright (`CreateProcess` has no shebang support) rather than falling
/// through to the bare-`mvn` branch — the wrapper generator always emits
/// *both* `mvnw`/`mvnw.cmd`, so picking the right one per-OS, the same split
/// `../references/java`'s own `task_helper::build_tool::which_wrapper` uses,
/// is correct rather than a guess.
#[cfg(windows)]
fn maven_wrapper(dir: &Path) -> Option<PathBuf> {
    let wrapper = dir.join("mvnw.cmd");
    wrapper.is_file().then_some(wrapper)
}

#[cfg(not(windows))]
fn maven_wrapper(dir: &Path) -> Option<PathBuf> {
    let wrapper = dir.join("mvnw");
    wrapper.is_file().then_some(wrapper)
}

/// Picks `<project_root>/gradlew`/`gradlew.bat` when present (a project's own
/// pinned wrapper — the right version to actually build with) over a bare
/// `gradle` on `PATH`. Platform-split for the same reason `maven_program` is.
#[cfg(windows)]
pub(crate) fn gradle_program(project_root: &Path) -> PathBuf {
    let wrapper = project_root.join("gradlew.bat");
    if wrapper.is_file() {
        wrapper
    } else {
        PathBuf::from(GRADLE_ON_PATH)
    }
}

#[cfg(not(windows))]
pub(crate) fn gradle_program(project_root: &Path) -> PathBuf {
    let wrapper = project_root.join("gradlew");
    if wrapper.is_file() {
        wrapper
    } else {
        PathBuf::from(GRADLE_ON_PATH)
    }
}

/// Have a failed test in one module not keep the others from being tested.
/// Maven still skips the modules that depend on that one.
const MAVEN_GO_ON: &str = "--fail-at-end";
const GRADLE_GO_ON: &str = "--continue";

/// The process for one standard task. Verified against real `mvn 3.9.3`/
/// `gradle 9.6.1` runs, not assumed: `-B` (Maven's own batch/non-interactive
/// mode) and `--console=plain` (Gradle) both keep the output free of the
/// interactive progress noise a piped, non-TTY stdout doesn't automatically
/// get stripped of in every configuration.
///
/// Coverage is JaCoCo's, without a change to the project ([`crate::coverage`]).
pub fn command(tool_id: &str, project_root: &Path, task: BuildTask) -> Option<CommandSpec> {
    // The command is built to be run at once.
    if [BuildTask::Test, BuildTask::Coverage].contains(&task) {
        crate::test_report::remove_reports(tool_id, project_root);
    }
    let command = match (tool_id, task) {
        (MAVEN, BuildTask::Compile) => Some(
            CommandSpec::new(maven_program(project_root), project_root)
                .arg("-B")
                .arg("compile"),
        ),
        (MAVEN, BuildTask::Rebuild) => Some(
            CommandSpec::new(maven_program(project_root), project_root).args(["-B", "clean", "compile"]),
        ),
        (MAVEN, BuildTask::Test) => Some(
            CommandSpec::new(maven_program(project_root), project_root)
                .arg("-B")
                .arg(MAVEN_GO_ON)
                .arg("test"),
        ),
        (_, BuildTask::Coverage) => coverage::command(tool_id, project_root),
        (GRADLE, BuildTask::Compile) => Some(
            CommandSpec::new(gradle_program(project_root), project_root)
                .arg("--console=plain")
                .args(gradle_compile_tasks(project_root)),
        ),
        (GRADLE, BuildTask::Rebuild) => Some(
            CommandSpec::new(gradle_program(project_root), project_root)
                .args(["--console=plain", "clean"])
                .args(gradle_compile_tasks(project_root)),
        ),
        (GRADLE, BuildTask::Test) => Some(
            CommandSpec::new(gradle_program(project_root), project_root)
                .arg("--console=plain")
                .arg(GRADLE_GO_ON)
                .args(gradle_test_tasks(project_root)),
        ),
        _ => None,
    };
    command.map(|command| JavaSettings::load(project_root).apply(tool_id, command))
}

/// The process running only the tests `filter` names — `pkg.Class`, or
/// `pkg.Class#method` for one, or several of those separated by commas —
/// through the same wrapper the whole-project test task uses. `None` for a tool
/// this extension does not own.
///
/// Maven's `-Dtest` takes `Class#method`, and Surefire is told not to fail
/// where a module has no match, since a multi-module run only matches in one of
/// them. Gradle gets the same through an init script
/// (`gradle::test_run_script`); its `--tests` writes the method after
/// a dot, after each task it is meant for (`gradle_test_tasks`).
pub fn test_command(tool_id: &str, project_root: &Path, filter: &str) -> Option<CommandSpec> {
    tests_command(tool_id, project_root, Some(filter))
}

/// [`test_command`], or all of the project's tests without a `filter`.
fn tests_command(tool_id: &str, project_root: &Path, filter: Option<&str>) -> Option<CommandSpec> {
    // The command is built to be run at once.
    crate::test_report::remove_reports(tool_id, project_root);
    let command = match tool_id {
        // Surefire's method patterns have no room for the spaces of a Kotlin
        // backtick name, and take `*` for any run of characters.
        MAVEN => Some(
            CommandSpec::new(maven_program(project_root), project_root)
                .arg("-B")
                .arg(MAVEN_GO_ON)
                .args(filter.map(|filter| format!("-Dtest={}", filter.replace(' ', "*"))))
                .arg("-Dsurefire.failIfNoSpecifiedTests=false")
                .arg("-DfailIfNoSpecifiedTests=false")
                .arg("test"),
        ),
        GRADLE => {
            let mut command = CommandSpec::new(gradle_program(project_root), project_root).args(["--console=plain", GRADLE_GO_ON]);
            // Without it the run still works in a single-module build, so a
            // temp directory that cannot be written only costs multi-module.
            if let Ok(script) = crate::gradle::test_run_script() {
                command = command.arg("--init-script").arg(script.to_string_lossy());
            }
            for task in gradle_test_tasks(project_root) {
                command = command.arg(task);
                for test in filter.into_iter().flat_map(|filter| filter.split(',')) {
                    command = command.arg("--tests").arg(test.replace('#', "."));
                }
            }
            Some(command)
        }
        _ => None,
    };
    command.map(|command| JavaSettings::load(project_root).apply(tool_id, command))
}

/// Maven or Gradle with `arguments`, the goals or tasks and options a user
/// would write after its name. `None` for a tool this extension does not own.
pub fn task_command(tool_id: &str, project_root: &Path, arguments: &[String]) -> Option<CommandSpec> {
    let command = match tool_id {
        MAVEN => CommandSpec::new(maven_program(project_root), project_root).arg("-B"),
        GRADLE => CommandSpec::new(gradle_program(project_root), project_root).arg("--console=plain"),
        _ => return None,
    };
    Some(JavaSettings::load(project_root).apply(tool_id, command.args(arguments)))
}

/// The tasks a Gradle build file declares. A target's tests are
/// `kmp-foxgarden`'s to mark.
pub fn task_targets(file: &Path, source: &str) -> Vec<RunTarget> {
    if !foxgarden_gradle_logic::is_build_file(file) {
        return Vec::new();
    }
    let tasks = foxgarden_gradle_logic::declared_tasks(source).into_iter();
    tasks.map(|(line, name)| RunTarget { line, kind: RunKind::Task, entry_point: name.clone(), label: name }).collect()
}

/// `command` with the project's Java settings, if it starts the project's Maven
/// or Gradle.
pub fn with_project_settings(project_root: &Path, command: CommandSpec) -> CommandSpec {
    let tools = [(MAVEN, maven_program(project_root)), (GRADLE, gradle_program(project_root))];
    match tools.into_iter().find(|(_, program)| *program == command.program) {
        Some((tool_id, _)) => JavaSettings::load(project_root).apply(tool_id, command),
        None => command,
    }
}

/// [`test_command`], or all of the project's tests without a `filter`, with
/// every test JVM waiting for a debugger on `port`.
/// `None` for a tool this extension does not own.
///
/// Surefire takes the agent as `maven.surefire.debug`, added to whatever
/// `argLine` the POM has. Gradle has only `--debug-jvm`, tied to port 5005 and
/// a listening JVM, so the init script adds the option instead; the port being
/// new each time also keeps the test task from being up to date.
pub fn debug_test_command(tool_id: &str, project_root: &Path, filter: Option<&str>, port: u16) -> Option<Result<CommandSpec, String>> {
    let command = tests_command(tool_id, project_root, filter)?;
    Some(match tool_id {
        MAVEN => Ok(command.arg(format!("{SUREFIRE_JVM_OPTIONS}{}", crate::jdwp_agent(port)))),
        _ => with_gradle_test_jvm_options(command, &[crate::jdwp_agent(port)]),
    })
}

/// `command`, a test run of this extension's, debugged or not, with `options`
/// for the JVMs the tests run in, added to those the project's build gives
/// them. `None` for a tool this extension does not own.
pub fn with_test_jvm_options(tool_id: &str, mut command: CommandSpec, options: &[String]) -> Option<Result<CommandSpec, String>> {
    match tool_id {
        MAVEN => {
            let options = options.iter().map(|option| surefire_quoted(option)).collect::<Vec<_>>().join(" ");
            match command.args.iter_mut().find(|arg| arg.starts_with(SUREFIRE_JVM_OPTIONS)) {
                Some(debugged) => *debugged = format!("{debugged} {options}"),
                None => command = command.arg(format!("{SUREFIRE_JVM_OPTIONS}{options}")),
            }
            Some(Ok(command))
        }
        GRADLE => Some(with_gradle_test_jvm_options(command, options)),
        _ => None,
    }
}

/// What Surefire adds to the command line of each test JVM, after the
/// `argLine` of the POM. `-DargLine` instead does nothing where the POM has one.
const SUREFIRE_JVM_OPTIONS: &str = "-Dmaven.surefire.debug=";

/// `option` as Surefire, which splits its line of options again, takes it for
/// one. Its quotes have no escapes; an option with both kinds goes as it is.
fn surefire_quoted(option: &str) -> String {
    let quote = if option.contains('\'') { '"' } else { '\'' };
    if option.contains([' ', '\'', '"']) && !option.contains(quote) { format!("{quote}{option}{quote}") } else { option.to_string() }
}

/// `command`, a Gradle one, with `options` where `gradle::test_run_script`
/// looks for them: a property for each, numbered from 0.
fn with_gradle_test_jvm_options(mut command: CommandSpec, options: &[String]) -> Result<CommandSpec, String> {
    let script = crate::gradle::test_run_script().map_err(|error| format!("could not write the Gradle init script: {error}"))?;
    let script = script.to_string_lossy().into_owned();
    if !command.args.contains(&script) {
        command = command.arg("--init-script").arg(script);
    }
    let property = format!("-D{}.", crate::gradle::TEST_JVM_OPTION_PROPERTY);
    let given = command.args.iter().filter(|arg| arg.starts_with(&property)).count();
    Ok(command.args(options.iter().enumerate().map(|(index, option)| format!("{property}{}={option}", given + index))))
}

/// The Gradle tasks that compile the main code: `compileJava`, except in a
/// build with a Kotlin Multiplatform module that has a JVM target, which has no
/// such task (`compileJava` is ambiguous there) and compiles through
/// `jvmMainClasses`, after the target's name. Selected by name from the root,
/// that task runs in every module that has it, so a root applying no plugin
/// over `:shared` and `:composeApp` compiles both. An ordinary module beside
/// them (`:server`) has only `compileJava`, which is not ambiguous then.
fn gradle_compile_tasks(project_root: &Path) -> Vec<String> {
    let modules = GradleModules::below(project_root);
    let mut tasks = modules.compile_tasks;
    if tasks.is_empty() || modules.has_other_code {
        tasks.push("compileJava".to_string());
    }
    tasks
}

/// The Gradle tasks that run the tests on the JVM: `test`, or in a build with
/// Kotlin Multiplatform modules `jvmTest`, after the name of each JVM target,
/// and `test` only if one of the other modules has tests. An Android module's run
/// in `testDebugUnitTest`: its `test` is all variants', and takes no filter. Gradle
/// refuses a task no module has.
pub(crate) fn gradle_test_tasks(project_root: &Path) -> Vec<String> {
    let modules = GradleModules::below(project_root);
    let mut tasks = modules.test_tasks;
    if tasks.is_empty() || modules.has_other_tests {
        tasks.push("test".to_string());
    }
    tasks
}

/// How far below the root a Gradle module is looked for, as in `:libs:core`.
const MODULE_SEARCH_DEPTH: usize = 2;

/// Directories that are never modules.
const NOT_MODULES: [&str; 7] = [".git", ".gradle", ".idea", "build", "node_modules", "out", "target"];

/// What a build's scripts say of its modules, the build logic they use included.
#[derive(Default)]
struct GradleModules {
    /// The tasks that compile its Kotlin Multiplatform modules for the JVM, else
    /// for Android, each once, sorted.
    compile_tasks: Vec<String>,
    /// The tasks that run the tests of those and of Android modules, likewise.
    test_tasks: Vec<String>,
    /// Whether another kind of module has code that `compileJava` compiles. An
    /// Android one has no such task.
    has_other_code: bool,
    /// Whether another kind of module has tests.
    has_other_tests: bool,
}

impl GradleModules {
    /// Those of `project_root` and the directories below it.
    fn below(project_root: &Path) -> Self {
        let mut found = Self::default();
        found.add(&BuildLogic::new(project_root), project_root, 0);
        for tasks in [&mut found.compile_tasks, &mut found.test_tasks] {
            tasks.sort();
            tasks.dedup();
        }
        found
    }

    fn add(&mut self, logic: &BuildLogic, dir: &Path, depth: usize) {
        if ["build.gradle.kts", "build.gradle"].iter().any(|name| dir.join(name).is_file()) {
            // The build logic of a module with an ordinary one's sources is not
            // read, so that most builds never wait for it.
            let is_ordinary = ["src/main", "src/test"].iter().any(|sources| dir.join(sources).is_dir());
            let build = if is_ordinary && !logic.names_multiplatform(dir) { None } else { logic.multiplatform_build(dir) };
            let targets = build.map(|build| foxgarden_gradle_logic::targets(&build)).unwrap_or_default();
            let has_jvm = targets.iter().any(|target| target.kind == Kind::Jvm);
            let has_android_tests = ["androidUnitTest", "androidHostTest"].iter().any(|set| dir.join("src").join(set).is_dir());
            for target in &targets {
                // What runs on the JVM is not compiled for Android as well.
                let is_android = target.kind == Kind::Android;
                if target.kind == Kind::Jvm || (is_android && !has_jvm) {
                    self.compile_tasks.push(target.compile_task.clone());
                }
                if target.kind == Kind::Jvm || (is_android && (!has_jvm || has_android_tests)) {
                    self.test_tasks.extend(target.test_task().map(str::to_string));
                }
            }
            if !targets.iter().any(|target| [Kind::Jvm, Kind::Android].contains(&target.kind)) {
                self.add_ordinary(dir);
            }
        }
        if depth == MODULE_SEARCH_DEPTH {
            return;
        }
        for path in std::fs::read_dir(dir).into_iter().flatten().flatten().map(|entry| entry.path()).filter(|path| path.is_dir()) {
            let name = path.file_name().and_then(|n| n.to_str()).unwrap_or_default();
            if !name.starts_with('.') && !NOT_MODULES.contains(&name) && !logic.is_other_build(&path) {
                self.add(logic, &path, depth + 1);
            }
        }
    }

    /// The module in `dir`, which is not multiplatform.
    fn add_ordinary(&mut self, dir: &Path) {
        let main = dir.join("src/main");
        let is_android = main.join("AndroidManifest.xml").is_file();
        let has_code = ["java", "kotlin"].iter().any(|sources| main.join(sources).is_dir());
        self.has_other_code |= has_code && !is_android;
        if !dir.join("src/test").is_dir() {
            return;
        }
        // With flavors the task of each has a name of its own.
        let has_flavors = || {
            let scripts = ["build.gradle.kts", "build.gradle"].map(|name| std::fs::read_to_string(dir.join(name)).unwrap_or_default());
            scripts.iter().any(|script| script.contains("productFlavors"))
        };
        if is_android && !has_flavors() {
            self.test_tasks.push("testDebugUnitTest".to_string());
        } else {
            self.has_other_tests = true;
        }
    }
}

/// Each tool's own default compiled-classes output directory. Not verified to
/// exist on disk — a build that hasn't run yet (or that failed) simply means
/// a missing directory; callers decide what that means for them.
pub fn classes_dir(tool_id: &str, project_root: &Path) -> Option<PathBuf> {
    match tool_id {
        MAVEN => Some(project_root.join("target").join("classes")),
        GRADLE => Some(project_root.join("build").join("classes").join("java").join("main")),
        _ => None,
    }
}

/// Parses one line of `mvn`/`gradle` build output into a [`BuildProblem`], if
/// that line names a compiler diagnostic. Two independent shapes, verified
/// against real `mvn 3.9.3 -B compile`/`gradle 9.6.1 --console=plain
/// compileJava` runs against a deliberately broken two-error fixture (not
/// assumed from either tool's docs):
///
/// - Maven wraps javac's own line in `[LEVEL] `: `[ERROR] /abs/path/
///   Foo.java:[12,34] message text` (also `[WARNING]`) — emitted on
///   **stdout**.
/// - Gradle's `compileJava` prints javac's own unwrapped format instead:
///   `/abs/path/Foo.java:12: error: message text` (also `: warning:`), also
///   indented by 2 spaces in the "What went wrong" summary that repeats it —
///   emitted on **stderr**, unlike Maven's own shape. No column at all here
///   (javac instead points at it with a `^` under a repeated source line on
///   the two lines that follow); `column` is reported as `1` rather than
///   parsing the caret line, since landing on the right *line* is what
///   click-to-jump needs, not the exact column.
///
/// Kotlin's compiler has shapes of its own (checked against Kotlin 2.0.21 in
/// Maven and 2.4.21 in Gradle):
///
/// - Maven: `[ERROR] /abs/path/Foo.kt: (12, 34) message text` as the compiler
///   finds it, and `[ERROR] /abs/path/Foo.kt:[12,34] message text` in the list
///   of errors at the end.
/// - Gradle: `e: file:///abs/path/Foo.kt:12:34 message text` (`w:` for a
///   warning).
///
/// - `kotlinc` itself: `Foo.kt:12:34: error: message text` (1.9.24).
///
/// Every shape is tried for either tool. A wrapper script, a plugin, or a
/// `mvn` invocation that happens to print raw javac output is common enough
/// that keying each parser to one tool id would just lose diagnostics.
pub fn parse_output_line(line: &str) -> Option<BuildProblem> {
    parse_maven_line(line).or_else(|| parse_javac_line(line)).or_else(|| parse_kotlinc_line(line)).or_else(|| parse_plain_kotlinc_line(line))
}

fn parse_maven_line(line: &str) -> Option<BuildProblem> {
    let (severity, rest) = if let Some(rest) = line.strip_prefix("[ERROR] ") {
        (ProblemSeverity::Error, rest)
    } else {
        let rest = line.strip_prefix("[WARNING] ")?;
        (ProblemSeverity::Warning, rest)
    };

    let (path, after, close) = [(".java:[", ']'), (".kt:[", ']'), (".kts:[", ']'), (".kt: (", ')'), (".kts: (", ')')]
        .into_iter()
        .find_map(|(marker, close)| {
            let marker_at = rest.find(marker)?;
            let extension = marker.find(':')?;
            Some((&rest[..marker_at + extension], &rest[marker_at + marker.len()..], close))
        })?;
    let close_at = after.find(close)?; // "12,34] message"
    let (line_str, col_str) = after[..close_at].split_once(',')?;
    let line_no: usize = line_str.trim().parse().ok()?;
    let col_no: usize = col_str.trim().parse().ok()?;
    let message = after[close_at + 1..].trim();
    if message.is_empty() {
        return None;
    }
    Some(BuildProblem {
        path: PathBuf::from(path),
        line: line_no,
        column: col_no,
        severity,
        message: message.to_string(),
    })
}

fn parse_kotlinc_line(line: &str) -> Option<BuildProblem> {
    let (severity, rest) = match line.split_once(": file://")? {
        ("e", rest) => (ProblemSeverity::Error, rest),
        ("w", rest) => (ProblemSeverity::Warning, rest),
        _ => return None,
    };
    let (path, after) = [".kt:", ".kts:"].into_iter().find_map(|marker| {
        let end = rest.find(marker)? + marker.len();
        Some((&rest[..end - 1], &rest[end..]))
    })?;
    let (position, message) = after.split_once(' ')?;
    let (line_no, column) = position.split_once(':')?;
    // `file:///C:/a.kt` names `C:/a.kt`.
    let path = path.strip_prefix('/').filter(|path| path.as_bytes().get(1) == Some(&b':')).unwrap_or(path);
    Some(BuildProblem {
        path: PathBuf::from(percent_decoded(path)),
        line: line_no.parse().ok()?,
        column: column.parse().ok()?,
        severity,
        message: message.trim().to_string(),
    })
}

fn parse_plain_kotlinc_line(line: &str) -> Option<BuildProblem> {
    let (path, after) = [".kt:", ".kts:"].into_iter().find_map(|marker| {
        let end = line.find(marker)? + marker.len();
        Some((&line[..end - 1], &line[end..]))
    })?;
    // As in `parse_javac_line`.
    if path.contains([' ', ':']) {
        return None;
    }
    let mut parts = after.splitn(4, ':');
    let (line_no, column) = (parts.next()?.parse().ok()?, parts.next()?.parse().ok()?);
    let severity = match parts.next()?.trim() {
        "error" => ProblemSeverity::Error,
        "warning" => ProblemSeverity::Warning,
        _ => return None,
    };
    let message = parts.next()?.trim().to_string();
    Some(BuildProblem { path: PathBuf::from(path), line: line_no, column, severity, message })
}

/// `text` with each `%20` of a URL as what it stands for.
fn percent_decoded(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let escaped = (bytes[at] == b'%').then(|| text.get(at + 1..at + 3)).flatten();
        match escaped.and_then(|hex| u8::from_str_radix(hex, 16).ok()) {
            Some(byte) => {
                out.push(byte);
                at += 3;
            }
            None => {
                out.push(bytes[at]);
                at += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn parse_javac_line(line: &str) -> Option<BuildProblem> {
    let trimmed = line.trim_start();
    let marker = ".java:";
    let marker_at = trimmed.find(marker)?;
    let path = &trimmed[..marker_at + ".java".len()];
    // A real path never contains a space or an early ':' — guards against
    // misreading an unrelated prose line that merely happens to contain the
    // substring ".java:" somewhere past its start.
    if path.is_empty() || path.contains(' ') || path.contains(':') {
        return None;
    }
    let after = &trimmed[marker_at + marker.len()..]; // "12: error: message"
    let (line_str, rest) = after.split_once(':')?;
    let line_no: usize = line_str.trim().parse().ok()?;
    let rest = rest.trim_start();
    let (severity, message) = if let Some(m) = rest.strip_prefix("error:") {
        (ProblemSeverity::Error, m)
    } else {
        let m = rest.strip_prefix("warning:")?;
        (ProblemSeverity::Warning, m)
    };
    let message = message.trim();
    if message.is_empty() {
        return None;
    }
    Some(BuildProblem {
        path: PathBuf::from(path),
        line: line_no,
        column: 1,
        severity,
        message: message.to_string(),
    })
}

#[cfg(test)]
#[path = "build_tools_test.rs"]
mod build_tools_test;
