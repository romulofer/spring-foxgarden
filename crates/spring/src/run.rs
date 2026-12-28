//! Assembling the real `java` invocation that runs a project's configured run
//! configuration. The tool's own compile command
//! ([`crate::build_tools::command`] with [`fg_extension::BuildTask::Compile`])
//! is expected to have already run and succeeded — this only adds the tool's
//! own *default* compiled-classes output directory to the front of the
//! resolved classpath, it never compiles anything itself.
//!
//! Deliberately **not** `mvn exec:java`/`gradle run`: `gradle run` only
//! exists when the target project applies Gradle's own `application` plugin,
//! which an arbitrary real project — including the editor's own scaffolded
//! Gradle template, which doesn't apply it — has no guarantee of declaring.
//! Launching `java` directly against the already-resolved classpath works
//! regardless of which plugins a project happens to have, the same thing
//! every mainstream IDE's own "Run" already does under the hood. Verified
//! live end-to-end (a real `mvn`/`gradle`-resolved classpath, a real compiled
//! class with a real dependency on it, a real `java -cp ... Main arg1 arg2`
//! launch reading both `System.getenv` and its own `args`), not assumed from
//! either tool's docs.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex, PoisonError};

use fg_extension::{FoundClasspath, CommandSpec, RunSpec};

use crate::build_tools::{classes_dir, GRADLE, MAVEN};
use crate::gradle::{gradle_classpaths, GradleClasspath};
use crate::java_settings::JavaSettings;
use crate::maven::{maven_classpath, maven_classpath_in_reactor};

/// Resolves `tool_id`'s own real classpath for `project_root` — every jar plus
/// the tool's default compiled-classes output directory, most-specific first.
/// Split out of [`command`] so a caller that needs the raw entry list rather
/// than a shell-ready `-cp` string (a DAP `launch` request, whose
/// `classPaths` argument is a real JSON array) doesn't duplicate this same
/// Maven/Gradle resolution branch a second time.
pub fn runtime_classpath(tool_id: &str, project_root: &Path) -> Option<Result<Vec<PathBuf>, String>> {
    let classes = classes_dir(tool_id, project_root)?;
    match tool_id {
        MAVEN => Some(maven_classpath(project_root).map_err(|e| e.to_string()).map(|mut cp| {
            cp.insert(0, classes);
            cp
        })),
        GRADLE => Some(
            gradle_classpaths(project_root)
                .map_err(|e| e.to_string())
                .and_then(|classpaths| gradle_run_classpath(classpaths, classes)),
        ),
        _ => None,
    }
}

/// The classpath to run `run` with: of the module that has its class, where that
/// is not the root.
fn classpath_of(tool_id: &str, project_root: &Path, run: &RunSpec) -> Option<Result<Vec<PathBuf>, String>> {
    let default_classes = classes_dir(tool_id, project_root)?;
    if tool_id == GRADLE {
        let classpaths = gradle_classpaths(project_root).map_err(|e| e.to_string());
        return Some(classpaths.and_then(|classpaths| {
            let of_module = gradle_module_classpath(&classpaths, run);
            of_module.map_or_else(|| gradle_run_classpath(classpaths, default_classes), Ok)
        }));
    }
    if tool_id == MAVEN && !has_class(&default_classes, &run.entry_point) {
        let modules = maven_module_dirs(project_root).into_iter().filter_map(|module| Some((classes_dir(MAVEN, &module)?, module)));
        let having_it: Vec<(PathBuf, PathBuf)> = modules.filter(|(classes, _)| has_class(classes, &run.entry_point)).collect();
        if let Some((classes, module)) = having_it.iter().min_by_key(|(classes, _)| distance(classes, run)) {
            let classpath = maven_classpath_in_reactor(project_root, module).map_err(|e| e.to_string());
            return Some(classpath.map(|classpath| std::iter::once(classes.clone()).chain(classpath).collect()));
        }
    }
    runtime_classpath(tool_id, project_root)
}

/// Whether the class called `name` was compiled into `classes`.
fn has_class(classes: &Path, name: &str) -> bool {
    !name.is_empty() && classes.join(format!("{}.class", name.replace('.', "/"))).is_file()
}

/// How far the source of what is run is from `classes`: two modules may have a
/// class of the same name, and the folder both have in common is then the
/// module's. All are as far where the source is not known.
fn distance(classes: &Path, run: &RunSpec) -> std::cmp::Reverse<usize> {
    let common = |file: &PathBuf| file.components().zip(classes.components()).take_while(|(a, b)| a == b).count();
    std::cmp::Reverse(run.file.as_ref().map_or(0, common))
}

/// The classpath of the Gradle module that has the class to run. What it has of
/// the other modules is the jar each would be packed into, which compiling does
/// not make, or an old one: their classes take its place.
fn gradle_module_classpath(classpaths: &[GradleClasspath], run: &RunSpec) -> Option<Vec<PathBuf>> {
    let class_in = |module: &GradleClasspath| module.outputs.iter().find(|output| has_class(output, &run.entry_point)).cloned();
    let having_it = classpaths.iter().filter_map(|module| Some((class_in(module)?, module)));
    let (_, module) = having_it.min_by_key(|(classes, _)| distance(classes, run))?;
    let jars_folder = |module: &GradleClasspath| {
        let of_classes = |dir: &&Path| dir.file_name().is_some_and(|name| name == "classes");
        module.outputs.iter().find_map(|output| Some(output.ancestors().find(of_classes)?.with_file_name("libs")))
    };
    let jars: Vec<(PathBuf, &[PathBuf])> =
        classpaths.iter().filter_map(|module| Some((jars_folder(module)?, module.outputs.as_slice()))).collect();
    let mut classpath = module.outputs.clone();
    for entry in &module.runtime {
        match jars.iter().find(|(folder, _)| entry.starts_with(folder)) {
            Some((_, outputs)) => classpath.extend_from_slice(outputs),
            None => classpath.push(entry.clone()),
        }
    }
    let mut seen = HashSet::new();
    classpath.retain(|entry| seen.insert(entry.clone()));
    Some(classpath)
}

/// The classpath a run of a Gradle build uses. The root project's own when it
/// has a resolvable one. A build whose root applies no JVM plugin (the usual
/// Kotlin Multiplatform layout, with `:shared` and `:composeApp` below an empty
/// root) has none, so the classes and dependencies of every module are joined:
/// the entry point lives in one of them, and the launch does not say which.
fn gradle_run_classpath(classpaths: Vec<GradleClasspath>, default_classes: PathBuf) -> Result<Vec<PathBuf>, String> {
    // The build's own answer for where its classes went; the default directory
    // is only a guess for a script reply that carried none.
    let (outputs, runtime): (Vec<PathBuf>, Vec<PathBuf>) = match classpaths.iter().position(|c| c.path == ":") {
        Some(root) => {
            let root = classpaths.into_iter().nth(root).expect("position found it");
            let outputs = if root.outputs.is_empty() { vec![default_classes] } else { root.outputs };
            (outputs, root.runtime)
        }
        None if classpaths.is_empty() => return Err("no Gradle module with a resolvable classpath".to_string()),
        None => (
            classpaths.iter().flat_map(|c| c.outputs.iter().cloned()).collect(),
            classpaths.iter().flat_map(|c| c.runtime.iter().cloned()).collect(),
        ),
    };
    let mut seen = std::collections::HashSet::new();
    Ok(outputs.into_iter().chain(runtime).filter(|entry| seen.insert(entry.clone())).collect())
}

/// A best-effort classpath for metadata scanning: a plain single-module
/// `pom.xml` resolves directly, but a multi-module *aggregator* `pom.xml`
/// (`<packaging>pom</packaging>`, real `<modules>`) has no dependencies of its
/// own to resolve at all — `mvn dependency:build-classpath` there would
/// resolve nothing useful, so this reads the aggregator's own `<modules>` and
/// resolves each real module directory's classpath instead, unioning the
/// results. Gradle needs no such split: a single invocation at the root
/// already walks the whole multi-module tree.
///
/// A module whose own classpath fails to resolve is skipped rather than
/// failing the whole scan; why the first of them did is told beside the rest.
pub fn analysis_classpath(tool_id: &str, project_root: &Path) -> FoundClasspath {
    let classpath = resolve_classpath(tool_id, project_root);
    remember_classpath(project_root, &classpath.entries);
    classpath
}

pub(crate) fn remember_classpath(project_root: &Path, classpath: &[PathBuf]) {
    let artifacts = classpath.iter().filter_map(|jar| artifact_of(jar)).collect();
    RESOLVED.lock().unwrap_or_else(PoisonError::into_inner).insert(project_root.to_path_buf(), artifacts);
}

/// The artifacts on the classpath of each project, as last resolved.
static RESOLVED: LazyLock<Mutex<HashMap<PathBuf, HashSet<String>>>> = LazyLock::new(Mutex::default);

/// Whether the project `file` is in was last seen to have one of `artifacts`,
/// declared or brought in by another. `false` where that is not known.
pub(crate) fn has_resolved_one_of(file: &Path, artifacts: &[&str]) -> bool {
    let resolved = RESOLVED.lock().unwrap_or_else(PoisonError::into_inner);
    let of_the_project = file.ancestors().find_map(|dir| resolved.get(dir));
    of_the_project.is_some_and(|known| artifacts.iter().any(|artifact| known.contains(*artifact)))
}

/// `mockito-core` of `.../mockito-core-5.14.2.jar`.
fn artifact_of(jar: &Path) -> Option<String> {
    let name = jar.file_name()?.to_str()?.strip_suffix(".jar")?;
    let version = name.match_indices('-').find(|(at, _)| name[at + 1..].starts_with(|c: char| c.is_ascii_digit()));
    Some(name[..version.map_or(name.len(), |(at, _)| at)].to_string())
}

fn resolve_classpath(tool_id: &str, project_root: &Path) -> FoundClasspath {
    let mut found = FoundClasspath::default();
    match tool_id {
        MAVEN => {
            for dir in maven_module_dirs(project_root) {
                match maven_classpath(&dir) {
                    Ok(classpath) => found.entries.extend(classpath),
                    Err(err) => drop(found.problem.get_or_insert(err.to_string())),
                }
            }
        }
        GRADLE => match gradle_classpaths(project_root) {
            Ok(classpaths) => found.entries = classpaths.into_iter().flat_map(|c| c.compile.into_iter().chain(c.runtime)).collect(),
            Err(err) => found.problem = Some(err.to_string()),
        },
        _ => {}
    }
    found
}

/// The folders of a Maven project's modules, also of those in one that only has
/// modules itself, or its own where it has none.
pub(crate) fn maven_module_dirs(project_root: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut to_read = std::collections::VecDeque::from([project_root.to_path_buf()]);
    let mut seen = HashSet::new();
    while let Some(dir) = to_read.pop_front() {
        // A module that names one around it would have no end.
        if !seen.insert(dir.canonicalize().unwrap_or_else(|_| dir.clone())) {
            continue;
        }
        let pom = std::fs::read_to_string(dir.join("pom.xml")).ok().and_then(|xml| crate::maven::parse_pom(&xml).ok());
        match pom {
            Some(project) if !project.modules.is_empty() => to_read.extend(project.modules.iter().map(|module| dir.join(module))),
            _ => found.push(dir),
        }
    }
    found
}

/// Assembles the real `java` launch for `run` against `tool_id`'s own
/// resolved classpath, cwd set to `run.working_dir` (or `project_root` when
/// unset).
pub fn command(tool_id: &str, project_root: &Path, run: &RunSpec) -> Option<Result<CommandSpec, String>> {
    let classpath = match classpath_of(tool_id, project_root, run)? {
        Ok(classpath) => classpath,
        Err(error) => return Some(Err(error)),
    };

    Some(Ok(launch_spec(project_root, run, &classpath, None)))
}

/// [`command`], with the program waiting for a debugger on `port`.
pub fn debug_command(
    tool_id: &str,
    project_root: &Path,
    run: &RunSpec,
    port: u16,
) -> Option<Result<CommandSpec, String>> {
    let classpath = classpath_of(tool_id, project_root, run)?;
    Some(classpath.map(|classpath| launch_spec(project_root, run, &classpath, Some(port))))
}

/// The `java` launch itself, split from [`command`] so the argument/
/// environment assembly is testable without a real `mvn`/`gradle` classpath
/// resolution behind it.
pub(crate) fn launch_spec(project_root: &Path, run: &RunSpec, classpath: &[PathBuf], debug_port: Option<u16>) -> CommandSpec {
    let separator = if cfg!(windows) { ';' } else { ':' };
    let classpath_str = classpath
        .iter()
        .map(|p| p.display().to_string())
        .collect::<Vec<_>>()
        .join(&separator.to_string());

    let cwd = run.working_dir.clone().unwrap_or_else(|| project_root.to_path_buf());
    let mut spec = CommandSpec::new(JavaSettings::load(project_root).java_program(), cwd)
        .args(debug_port.map(crate::jdwp_agent))
        .args(run.vm_arguments())
        .arg("-cp")
        .arg(classpath_str)
        .arg(run.entry_point.clone())
        .args(run.program_arguments());
    for (key, value) in &run.env {
        spec = spec.env(key.clone(), value.clone());
    }
    spec
}

#[cfg(test)]
#[path = "run_test.rs"]
mod run_test;
