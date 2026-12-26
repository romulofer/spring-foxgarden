//! What a Gradle build tells of itself. Unlike `pom.xml`, a static document
//! that `maven.rs` reads, a Gradle build's shape exists only once its Groovy or
//! Kotlin scripts have been *evaluated*: a `dependencies { }` block can compute
//! its contents. So the project's own `gradle`/`gradlew` is run with an
//! `--init-script` that hooks every project and prints what it resolved as JSON,
//! rather than reading the scripts as text.

use std::path::{Path, PathBuf};
use std::process::Command;

use serde::Deserialize;

#[derive(Debug)]
pub enum GradleError {
    /// The `gradle`/`gradlew` process couldn't even be launched.
    Spawn(std::io::Error),
    /// The process ran, but its stdout wasn't the expected dump shape —
    /// a deliberate split between a launch failure and a bad/missing report,
    /// which need different messages.
    Report(String),
}

impl std::fmt::Display for GradleError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            GradleError::Spawn(e) => write!(f, "failed to run gradle: {e}"),
            GradleError::Report(msg) => write!(f, "{msg}"),
        }
    }
}

impl std::error::Error for GradleError {}

/// Picks `<project_root>/gradlew`/`gradlew.bat` when present (a project's
/// own pinned wrapper — the right version to actually build with) over a
/// bare `gradle` on `PATH`. Two platform-gated bodies, not
/// one that picks the extension internally: `gradlew` is a POSIX shell
/// script with no PE header, so `Command::new`ing it directly on Windows
/// fails outright rather than falling through to the bare-`gradle` branch —
/// the wrapper generator always emits *both* `gradlew`/`gradlew.bat`
/// together, so picking the right one per-OS, the same split
/// `../references/java`'s own `task_helper::build_tool::which_wrapper`
/// already uses, is correct rather than a guess.
#[cfg(windows)]
fn gradle_wrapper_command(project_root: &Path) -> Command {
    let wrapper = project_root.join("gradlew.bat");
    if wrapper.is_file() {
        Command::new(wrapper)
    } else {
        Command::new(crate::build_tools::GRADLE_ON_PATH)
    }
}

#[cfg(not(windows))]
fn gradle_wrapper_command(project_root: &Path) -> Command {
    let wrapper = project_root.join("gradlew");
    if wrapper.is_file() {
        Command::new(wrapper)
    } else {
        Command::new(crate::build_tools::GRADLE_ON_PATH)
    }
}

/// The project's Gradle, honoring its Java settings: the classpath this
/// resolves has to be the one the build and the run use.
fn gradle_command(project_root: &Path) -> Command {
    let mut command = gradle_wrapper_command(project_root);
    crate::java_settings::JavaSettings::load(project_root)
        .apply_to_process(crate::build_tools::GRADLE, &mut command);
    command
}

/// What a build is run with that prints something for us. `--no-parallel`,
/// whatever the project sets: with `org.gradle.parallel=true` the projects print
/// at the same time, and their lines get mixed. No configuration cache either, by
/// its property, as older versions refuse the option: our tasks ask the project
/// about itself, which that cache fails a build for.
pub(crate) const PRINTING_OPTIONS: [&str; 2] = ["--no-parallel", "-Dorg.gradle.configuration-cache=false"];

const CLASSPATH_TASK: &str = "foxgardenGradleClasspathDump";

/// One project's own resolved classpath — real jar files on disk, not
/// declared coordinates. `compile`/
/// `runtime` mirror Gradle's own `compileClasspath`/`runtimeClasspath`
/// configurations; a project with neither (a `frontend` module with no JVM
/// plugin applied, for instance) simply
/// never appears in `gradle_classpaths`' own result rather than appearing
/// with two empty lists, so a caller can't mistake "not a JVM module" for
/// "a JVM module with zero dependencies."
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct GradleClasspath {
    pub path: String,
    pub compile: Vec<PathBuf>,
    pub runtime: Vec<PathBuf>,
    /// Where this project's own compiled classes and processed resources land
    /// (the main source set's output; the JVM target's main compilation for
    /// Kotlin Multiplatform), which `runtime` leaves out. Empty when the script
    /// found none, in which case a caller guesses the tool's default directory.
    #[serde(default)]
    pub outputs: Vec<PathBuf>,
}

/// The init script `gradle_classpaths` uses: one task per project
/// (`allprojects { }` reaches the root and every subproject alike) that prints
/// one JSON object with the jar paths of `compileClasspath` and
/// `runtimeClasspath`, between two marker lines. Gradle's own log and whatever a
/// plugin prints stay outside of those. It resolves the dependencies, and
/// downloads what is not cached as a build would, so it is not run `--offline`.
const CLASSPATH_INIT_SCRIPT: &str = r#"
allprojects {
    tasks.register("__CLASSPATH_TASK__") {
        doLast {
            def compileCfg = project.configurations.findByName("compileClasspath")
            def runtimeCfg = project.configurations.findByName("runtimeClasspath")
            def compileFiles = []
            def runtimeFiles = []
            def outputs = []

            if (compileCfg != null || runtimeCfg != null) {
                if ((compileCfg != null && !compileCfg.canBeResolved) && (runtimeCfg != null && !runtimeCfg.canBeResolved)) return
                compileFiles = (compileCfg != null && compileCfg.canBeResolved) ? compileCfg.resolve().collect { it.toString() } : []
                runtimeFiles = (runtimeCfg != null && runtimeCfg.canBeResolved) ? runtimeCfg.resolve().collect { it.toString() } : []
                def main = project.extensions.findByName("java")?.sourceSets?.findByName("main")
                if (main != null) {
                    outputs.addAll(main.output.classesDirs.files.collect { it.toString() })
                    if (main.output.resourcesDir != null) outputs.add(main.output.resourcesDir.toString())
                }
            } else {
                // Kotlin Multiplatform has no `runtimeClasspath`: its JVM target
                // carries the classpath on its main compilation instead.
                def kotlin = project.extensions.findByName("kotlin")
                def targets = null
                try { targets = kotlin?.targets } catch (Exception ignored) {}
                def jvm = targets?.find { it.platformType.toString() == "jvm" }
                def main = jvm?.compilations?.findByName("main")
                if (main == null) return
                compileFiles = main.compileDependencyFiles.files.collect { it.toString() }
                runtimeFiles = main.runtimeDependencyFiles.files.collect { it.toString() }
                outputs = main.output.allOutputs.files.collect { it.toString() }
            }

            println("FOXGARDEN_CP_JSON_BEGIN")
            println(groovy.json.JsonOutput.toJson([path: project.path, compile: compileFiles, runtime: runtimeFiles, outputs: outputs]))
            println("FOXGARDEN_CP_JSON_END")
        }
    }
}
"#;

/// The classpath of every JVM project of the Gradle build rooted at
/// `project_root`.
pub fn gradle_classpaths(project_root: &Path) -> Result<Vec<GradleClasspath>, GradleError> {
    let content = CLASSPATH_INIT_SCRIPT.replace("__CLASSPATH_TASK__", CLASSPATH_TASK);
    let script_path = write_temp_script("classpath", &content).map_err(GradleError::Spawn)?;

    let output = gradle_command(project_root)
        .current_dir(project_root)
        .args(PRINTING_OPTIONS)
        .arg("--init-script")
        .arg(&script_path)
        .arg("-q")
        .arg(CLASSPATH_TASK)
        .output();
    let _ = std::fs::remove_file(&script_path);
    let output = output.map_err(GradleError::Spawn)?;

    parse_classpath_output(&String::from_utf8_lossy(&output.stdout)).map_err(GradleError::Report)
}

/// Pure parser for `gradle_classpaths`' own captured stdout — verified
/// against real captured output from a multi-module project
/// (this module's tests), not a guessed shape.
fn parse_classpath_output(stdout: &str) -> Result<Vec<GradleClasspath>, String> {
    split_marked_blocks(stdout, "FOXGARDEN_CP_JSON_BEGIN", "FOXGARDEN_CP_JSON_END")?
        .into_iter()
        .map(|json| serde_json::from_str(json).map_err(|e| e.to_string()))
        .collect()
}

/// Writes `content` to a fresh temp file named with `label`, unique per call
/// (`temp_path::unique_temp_path`: two concurrent scans never share a path), and
/// returns its path — a real file on disk since `--init-script` takes a
/// path, not stdin.
fn write_temp_script(label: &str, content: &str) -> std::io::Result<PathBuf> {
    let path = crate::temp_path::unique_temp_path(&format!("gradle-{label}"), "gradle");
    std::fs::write(&path, content)?;
    Ok(path)
}

/// Lets a filtered test run (`--tests`) pass in a module with no matching
/// test. Run from the root, `test --tests pkg.ATest` runs `test` in every
/// module, and Gradle fails each one where nothing matches ("No tests found
/// for given includes"), so a multi-module build could never run one test.
/// `failOnNoMatchingTests` has no command-line flag; an init script sets it
/// without touching the user's build files. KMP's `jvmTest` is a `Test` too.
///
/// It also hands the test JVMs the options `TEST_JVM_OPTION_PROPERTY` names,
/// such as how a debug run attaches: Gradle has no command-line counterpart
/// either.
const TEST_RUN_SCRIPT: &str = "\
def foxgardenJvmOptions = []
while (System.getProperty('foxgarden.test.jvm.option.' + foxgardenJvmOptions.size()) != null) {
    foxgardenJvmOptions << System.getProperty('foxgarden.test.jvm.option.' + foxgardenJvmOptions.size())
}
allprojects {
    tasks.withType(Test).configureEach {
        filter.failOnNoMatchingTests = false
        if (foxgardenJvmOptions) {
            jvmArgs(foxgardenJvmOptions)
        }
    }
}
";

/// The system properties (`-D`) `TEST_RUN_SCRIPT` reads JVM options from: this
/// name with `.0`, `.1` and so on after it.
pub(crate) const TEST_JVM_OPTION_PROPERTY: &str = "foxgarden.test.jvm.option";

/// The init script of a filtered or debugged test run ([`TEST_RUN_SCRIPT`]).
pub(crate) fn test_run_script() -> std::io::Result<PathBuf> {
    fixed_script("foxgarden-gradle-test-run.gradle", TEST_RUN_SCRIPT)
}

/// Writes `content` to the file `name` in the temp directory and returns its
/// path. Fixed, not per call, because the command naming it runs after this
/// returns, so a per-call file could never be cleaned up; replaced by a rename,
/// so a concurrent run never reads it half-written.
pub(crate) fn fixed_script(name: &str, content: &str) -> std::io::Result<PathBuf> {
    let path = std::env::temp_dir().join(name);
    if std::fs::read_to_string(&path).is_ok_and(|existing| existing == content) {
        return Ok(path);
    }
    let staging = crate::temp_path::unique_temp_path("gradle-script", "gradle");
    std::fs::write(&staging, content)?;
    std::fs::rename(&staging, &path).inspect_err(|_| {
        let _ = std::fs::remove_file(&staging);
    })?;
    Ok(path)
}

/// Splits `stdout` on every `begin`/`end`-delimited region, returning each
/// one's trimmed inner text in order.
fn split_marked_blocks<'a>(stdout: &'a str, begin: &str, end: &str) -> Result<Vec<&'a str>, String> {
    let mut blocks = Vec::new();
    let mut rest = stdout;

    while let Some(start) = rest.find(begin) {
        let after_begin = &rest[start + begin.len()..];
        let end_at = after_begin
            .find(end)
            .ok_or_else(|| format!("{begin} with no matching {end}"))?;
        blocks.push(after_begin[..end_at].trim());
        rest = &after_begin[end_at + end.len()..];
    }

    Ok(blocks)
}

#[cfg(test)]
#[path = "gradle_test.rs"]
mod gradle_test;
