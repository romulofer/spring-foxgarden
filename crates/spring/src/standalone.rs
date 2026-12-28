//! Running a source file in a folder that neither Maven nor Gradle builds: the
//! compiler makes its classes in a folder of our cache, and `java` runs them
//! from there, so nothing is written beside the sources.
//!
//! Not `java File.java`: that is only there from Java 11 on, runs the file's
//! first class whichever `main` was asked for, and knows no Kotlin.

use std::path::{Path, PathBuf};

use fg_extension::{CommandSpec, RunSpec};

use crate::build_tools::contributions;
use crate::installed_jdks::{JAVAC, has_compiler, installed_jdk_homes};
use crate::java_settings::{JavaSettings, project_cache_dir};
use crate::kotlin_server::jdk_for_the_server;

const KOTLINC: &str = if cfg!(windows) { "kotlinc.bat" } else { "kotlinc" };

/// Folders that hold no sources of the user's.
const NOT_SOURCES: [&str; 5] = ["build", "node_modules", "out", "target", "venv"];

/// The most folders looked into for the source of a class.
const MAX_FOLDERS: usize = 2000;

/// Whether `entry_point` is a class to run without a build tool: the project at
/// `project_root` has none. A script's path is no class, though `tool.py` looks
/// like one.
pub fn runs(project_root: &Path, entry_point: &str) -> bool {
    let is_name = |name: &str| {
        name.starts_with(|c: char| c.is_alphabetic() || c == '_') && name.chars().all(|c| c.is_alphanumeric() || c == '_')
    };
    entry_point.split(['.', '$']).all(is_name) && !project_root.join(entry_point).exists() && !has_build(project_root)
}

fn has_build(dir: &Path) -> bool {
    contributions().iter().any(|tool| tool.is_marked(dir))
}

/// What compiles the source of `run`, and the other Java files it uses, which
/// `javac` finds by the names of their classes. A Kotlin file is compiled alone.
pub fn compile_command(project_root: &Path, run: &RunSpec) -> Result<CommandSpec, String> {
    let source = source_of(project_root, run)?;
    let classes = classes_folder(project_root);
    // What was run before must not be found in place of what no longer compiles.
    let _ = std::fs::remove_dir_all(&classes);
    std::fs::create_dir_all(&classes).map_err(|error| format!("could not create {}: {error}", classes.display()))?;
    let classes = classes.display().to_string();
    if is_kotlin(&source) {
        let folder = source.parent().unwrap_or(project_root);
        let compiler = kotlin_compiler().ok_or("kotlinc was not found: a Kotlin file without a Maven or Gradle build needs it on the PATH")?;
        let command = CommandSpec::new(compiler, folder)
            .args(["-include-runtime", "-d"])
            .arg(kotlin_jar(project_root).display().to_string())
            .arg(relative(&source, folder));
        return Ok(match jdk_for_the_server() {
            Ok(Some(home)) => command.env("JAVA_HOME", home.display().to_string()),
            _ => command,
        });
    }
    let root = source_root(&source, &run.entry_point);
    Ok(CommandSpec::new(compiling_jdk(project_root)?.join("bin").join(JAVAC), root)
        .args(["-g", "-encoding", "UTF-8", "-sourcepath", ".", "-cp"])
        .arg(classes.clone())
        .arg("-d")
        .arg(classes)
        .arg(relative(&source, root)))
}

/// What launches `run` once [`compile_command`] has succeeded, waiting for a
/// debugger on `debug_port` when there is one.
pub fn run_command(project_root: &Path, run: &RunSpec, debug_port: Option<u16>) -> Result<CommandSpec, String> {
    if is_kotlin(&source_of(project_root, run)?) {
        return Ok(crate::run::launch_spec(project_root, run, &[kotlin_jar(project_root)], debug_port));
    }
    let mut command = crate::run::launch_spec(project_root, run, &[classes_folder(project_root)], debug_port);
    // An older `java` than the compiler's refuses its classes.
    command.program = compiling_jdk(project_root)?.join("bin").join(crate::installed_jdks::JAVA);
    Ok(command)
}

/// One for each project, which holds what was run last.
fn classes_folder(project_root: &Path) -> PathBuf {
    project_cache_dir("standalone", project_root)
}

fn kotlin_jar(project_root: &Path) -> PathBuf {
    classes_folder(project_root).join("program.jar")
}

fn is_kotlin(source: &Path) -> bool {
    source.extension().is_some_and(|extension| extension == "kt")
}

fn relative(source: &Path, folder: &Path) -> String {
    source.strip_prefix(folder).unwrap_or(source).display().to_string()
}

/// The project's JDK, else the first on this machine, that has a compiler: what
/// `java` on the `PATH` is of may be a JRE.
fn compiling_jdk(project_root: &Path) -> Result<PathBuf, String> {
    let homes = JavaSettings::load(project_root).jdk.into_iter().chain(installed_jdk_homes());
    homes.into_iter().find(|home| has_compiler(home)).ok_or_else(|| "no JDK with a compiler (javac) was found".to_string())
}

/// `kotlinc` of `KOTLIN_HOME`, of the `PATH`, or SDKMAN's, which an editor
/// started from the desktop does not have on its `PATH`.
fn kotlin_compiler() -> Option<PathBuf> {
    let home = std::env::var_os("KOTLIN_HOME").map(|home| PathBuf::from(home).join("bin"));
    let path = std::env::var_os("PATH").unwrap_or_default();
    let sdkman = directories::BaseDirs::new().map(|dirs| dirs.home_dir().join(".sdkman/candidates/kotlin/current/bin"));
    let folders = home.into_iter().chain(std::env::split_paths(&path)).chain(sdkman);
    folders.map(|folder| folder.join(KOTLINC)).find(|compiler| compiler.is_file())
}

/// The folder the packages of `source` begin in, by the name of its class: its
/// own where that is not in folders named after its package.
fn source_root<'a>(source: &'a Path, class: &str) -> &'a Path {
    let folder = source.parent().unwrap_or(source);
    let package: PathBuf = package_folders(class).collect();
    if !folder.ends_with(&package) {
        return folder;
    }
    folder.ancestors().nth(package.components().count()).unwrap_or(folder)
}

/// `com`, `example` of `com.example.App`.
fn package_folders(class: &str) -> impl Iterator<Item = &str> {
    class.rsplit_once('.').into_iter().flat_map(|(package, _)| package.split('.'))
}

/// The source of the class `run` names: the file it is known to be in, else the
/// one named after it. An error where a build inside the project has it, whose
/// libraries the compiler would miss.
fn source_of(project_root: &Path, run: &RunSpec) -> Result<PathBuf, String> {
    let known = run.file.clone().filter(|file| file.is_file());
    let source = known
        .or_else(|| find_source(project_root, &run.entry_point))
        .ok_or_else(|| format!("no source file of {} was found in the project", run.entry_point))?;
    let mut folders = source.ancestors().skip(1).take_while(|folder| folder.starts_with(project_root));
    match folders.find(|folder| has_build(folder)) {
        Some(folder) => Err(format!("{} belongs to the build in {}: open that folder to run it", run.entry_point, folder.display())),
        None => Ok(source),
    }
}

fn find_source(project_root: &Path, class: &str) -> Option<PathBuf> {
    let simple = class.rsplit('.').next()?.split('$').next()?;
    // `main.kt` and `Main.kt` both make a `MainKt`.
    let kotlin = simple.strip_suffix("Kt").map(|stem| format!("{stem}.kt").to_lowercase());
    let java = format!("{simple}.java");
    let package: PathBuf = package_folders(class).collect();
    let mut found = Vec::new();
    let mut folders = std::collections::VecDeque::from([project_root.to_path_buf()]);
    let mut looked_into = 0;
    while let Some(folder) = folders.pop_front().filter(|_| looked_into < MAX_FOLDERS) {
        looked_into += 1;
        for entry in std::fs::read_dir(&folder).into_iter().flatten().flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            // Not through a link, which may lead back.
            if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                if !name.starts_with('.') && !NOT_SOURCES.contains(&name.as_str()) {
                    folders.push_back(entry.path());
                }
            } else if name == java || kotlin.as_ref().is_some_and(|kotlin| name.to_lowercase() == *kotlin) {
                found.push(entry.path());
            }
        }
    }
    found.sort();
    found.into_iter().min_by_key(|file| !file.parent().is_some_and(|folder| folder.ends_with(&package)))
}

#[cfg(test)]
#[path = "standalone_test.rs"]
mod standalone_test;
