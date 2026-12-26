//! How the Kotlin language server is started.
//!
//! It takes the first classpath it finds, and looks first for a script in its
//! configuration folder. Without one it asks the build itself, and then takes the
//! project's `kotlin-stdlib`, which its own compiler (2.1) refuses to read from
//! Kotlin 2.4 on: not even `println` is known. So each project gets a folder with
//! a script that prints the server's own `kotlin-stdlib` and the project's other
//! jars.
//!
//! That compiler does not know the version of Java 25 either, and the server ends
//! before it answers. It is started on another installed JDK then.

use std::collections::HashMap;
use std::ops::RangeInclusive;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex, PoisonError};
use std::time::{Duration, Instant};

use fg_extension::{CommandSpec, ResolvedServerStart, ServerStartContext};

use crate::build_tools::{GRADLE, MAVEN, gradle_program, maven_program};
use crate::installed_jdks::installed_jdk_homes;
use crate::java_settings::{JavaSettings, jdk_major};

/// The starts told last, by the server's binary and the project. The editor asks
/// on every frame, and telling one reads the project's files.
static TOLD: LazyLock<Mutex<ToldStarts>> = LazyLock::new(Mutex::default);

type ToldStarts = HashMap<(PathBuf, PathBuf), (Instant, ResolvedServerStart)>;

const TOLD_FOR: Duration = Duration::from_secs(2);

/// The releases of Java the server runs on.
const JAVA_RELEASES: RangeInclusive<u32> = 11..=24;

pub(super) fn resolve_kotlin_ls(ctx: &ServerStartContext) -> Result<ResolvedServerStart, String> {
    let binary = PathBuf::from(ctx.configured_binary.trim());
    let key = (binary.clone(), ctx.root().map(Path::to_path_buf).unwrap_or_default());
    let mut told = TOLD.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some((_, start)) = told.get(&key).filter(|(at, _)| at.elapsed() < TOLD_FOR) {
        return Ok(start.clone());
    }
    let start = start_of(binary, ctx.root(), jdk_for_the_server()?);
    told.insert(key, (Instant::now(), start.clone()));
    Ok(start)
}

/// The JDK to start the server on: the user's own if it can be, else another one.
/// `None` where none is known, which leaves it to the server's launcher.
pub(super) fn jdk_for_the_server() -> Result<Option<PathBuf>, String> {
    jdk_among(&installed_jdk_homes())
}

fn jdk_among(homes: &[PathBuf]) -> Result<Option<PathBuf>, String> {
    let releases: Vec<Option<u32>> = homes.iter().map(|home| jdk_major(home)).collect();
    let fits = releases.iter().position(|release| release.is_some_and(|release| JAVA_RELEASES.contains(&release)));
    if let Some(at) = fits {
        return Ok(Some(homes[at].clone()));
    }
    // One that does not tell its release may well be right.
    if releases.is_empty() || releases.contains(&None) {
        return Ok(None);
    }
    Err(format!(
        "kotlin-language-server runs on Java {} to {} only, and no such JDK was found — install one, for example JDK 21, next to the others",
        JAVA_RELEASES.start(),
        JAVA_RELEASES.end()
    ))
}

fn start_of(binary: PathBuf, root: Option<&Path>, jdk: Option<PathBuf>) -> ResolvedServerStart {
    let settings = root.map(JavaSettings::load).unwrap_or_default();
    let mut env = match root.map(|root| write_configuration(&binary, root, &settings)) {
        Some(Ok(folder)) => vec![("XDG_CONFIG_HOME".to_string(), folder.display().to_string())],
        Some(Err(error)) => {
            eprintln!("kotlin-language-server's classpath: {error}");
            Vec::new()
        }
        None => Vec::new(),
    };
    let restart_key = format!("{settings:?}{jdk:?}");
    env.extend(jdk.map(|jdk| ("JAVA_HOME".to_string(), jdk.display().to_string())));
    ResolvedServerStart {
        binary,
        args: Vec::new(),
        env,
        initialization_options: Some("{}".to_string()),
        // The JDK the build runs on may add to the classpath.
        restart_key,
    }
}

/// Writes the script for the project at `root` and returns the folder to give the
/// server for the user's configuration.
fn write_configuration(binary: &Path, root: &Path, settings: &JavaSettings) -> Result<PathBuf, String> {
    let lib = binary.parent().and_then(Path::parent).map(|server| server.join("lib"));
    let lib = lib.ok_or_else(|| format!("no lib folder next to {}", binary.display()))?;
    let stdlib = kotlin_stdlib_jars(&lib)?;
    if stdlib.is_empty() {
        return Err(format!("no kotlin-stdlib*.jar in {}", lib.display()));
    }
    if let Ok(global) = xdg_config_root() {
        remove_the_shared_script(&global, &stdlib);
    }
    let folder = crate::java_settings::project_cache_dir("kotlin", root);
    let ours = folder.join("kotlin-language-server");
    std::fs::create_dir_all(&ours).map_err(|e| format!("could not create {}: {e}", ours.display()))?;
    write_if_changed(&ours.join("classpath.gradle"), CLASSPATH_SCRIPT)?;
    let script = ours.join(SCRIPT_NAME);
    write_if_changed(&script, &classpath_script(&stdlib, root, &ours, settings))?;
    ensure_executable(&script)?;
    Ok(folder)
}

const SCRIPT_NAME: &str = if cfg!(windows) { "classpath.bat" } else { "classpath" };

/// Between two entries. One at the end of each line lets several be printed.
const SEPARATOR: char = if cfg!(windows) { ';' } else { ':' };

/// What the server runs, waits for and splits at each `SEPARATOR`. It does not
/// read what goes to the standard error, which must not fill up then.
fn classpath_script(stdlib: &[PathBuf], root: &Path, folder: &Path, settings: &JavaSettings) -> String {
    let mut lines: Vec<String> = Vec::new();
    if cfg!(windows) {
        lines.push("@echo off".to_string());
    } else {
        lines.push("#!/bin/sh".to_string());
        // This one is the server's alone.
        lines.push(match std::env::var("XDG_CONFIG_HOME") {
            Ok(own) => format!("export XDG_CONFIG_HOME={}", quoted(&own)),
            Err(_) => "unset XDG_CONFIG_HOME".to_string(),
        });
    }
    // So is its JDK, which may be too old for the build.
    lines.push(match (std::env::var("JAVA_HOME"), cfg!(windows)) {
        (Ok(own), true) => format!("set \"JAVA_HOME={own}\""),
        (Err(_), true) => "set JAVA_HOME=".to_string(),
        (Ok(own), false) => format!("export JAVA_HOME={}", quoted(&own)),
        (Err(_), false) => "unset JAVA_HOME".to_string(),
    });
    lines.extend(stdlib.iter().map(|jar| print_line(&format!("{}{SEPARATOR}", jar.display()))));
    let is_gradle = ["settings.gradle.kts", "settings.gradle", "build.gradle.kts", "build.gradle"].iter().any(|name| root.join(name).is_file());
    if root.join("pom.xml").is_file() {
        let printed = folder.join("maven-classpath.txt");
        for module in crate::run::maven_module_dirs(root) {
            let command = CommandSpec::new(maven_program(root), &module)
                .arg("-q")
                .arg("dependency:build-classpath")
                .arg(format!("-DexcludeArtifactIds={}", STDLIB_ARTIFACTS.join(",")))
                .arg(format!("-Dmdep.outputFile={}", printed.display()));
            let show = if cfg!(windows) { "type" } else { "cat" };
            lines.push(format!("{} && {show} {}", run_line(&settings.apply(MAVEN, command)), quoted(&printed.display().to_string())));
            lines.push(print_line(&SEPARATOR.to_string()));
        }
    } else if is_gradle {
        let mut command = CommandSpec::new(gradle_program(root), root).arg("-q");
        for option in crate::gradle::PRINTING_OPTIONS {
            command = command.arg(option);
        }
        let script = folder.join("classpath.gradle").display().to_string();
        let command = command.arg("--init-script").arg(script).arg("foxgardenKotlinClasspath");
        lines.push(run_line(&settings.apply(GRADLE, command)));
    }
    // One module without an answer does not take the others' away.
    lines.push(if cfg!(windows) { "exit /b 0" } else { "exit 0" }.to_string());
    let end = if cfg!(windows) { "\r\n" } else { "\n" };
    lines.join(end) + end
}

/// The artifacts that make up the standard library, by their names.
const STDLIB_ARTIFACTS: [&str; 4] = ["kotlin-stdlib", "kotlin-stdlib-jdk7", "kotlin-stdlib-jdk8", "kotlin-stdlib-common"];

/// Prints the jars every module compiles against, of each target and variant but
/// a release's, which are the debug one's again. An Android library is an archive
/// with its classes in a jar, which only asking for that kind of artifact gives.
const CLASSPATH_SCRIPT: &str = r#"// Written by FoxGarden for kotlin-language-server.
allprojects {
    tasks.register("foxgardenKotlinClasspath") {
        doLast {
            def type = org.gradle.api.attributes.Attribute.of("artifactType", String)
            def jars = new LinkedHashSet()
            project.configurations.matching {
                it.canBeResolved && it.name ==~ /(?i).*compileClasspath/ && !(it.name ==~ /(?i).*release.*/)
            }.toList().each { classpath ->
                [null, "android-classes-jar"].each { wanted ->
                    jars.addAll(classpath.incoming.artifactView {
                        lenient(true)
                        if (wanted != null) attributes { attribute(type, wanted) }
                    }.files.files)
                }
            }
            try { jars.addAll(project.extensions.findByName("android")?.bootClasspath ?: []) } catch (Exception ignored) {}
            try {
                def sdk = project.extensions.findByName("androidComponents")?.sdkComponents
                jars.addAll(sdk?.bootClasspath?.get()?.collect { it.asFile } ?: [])
            } catch (Exception ignored) {}
            jars.findAll { it.name.endsWith(".jar") && !it.name.startsWith("kotlin-stdlib") }.each {
                println(it.toString() + File.pathSeparator)
            }
        }
    }
}
"#;

fn print_line(text: &str) -> String {
    // The batch language takes quotes for part of the text.
    if cfg!(windows) { format!("echo {text}") } else { format!("echo {}", quoted(text)) }
}

/// `command` as a line of the script, run in its folder.
fn run_line(command: &CommandSpec) -> String {
    let program = command.program.display().to_string();
    let words: Vec<String> = std::iter::once(&program).chain(&command.args).map(|word| quoted(word)).collect();
    let cwd = quoted(&command.cwd.display().to_string());
    if cfg!(windows) {
        let set: String = command.env.iter().map(|(name, value)| format!("set \"{name}={value}\" && ")).collect();
        // Without `call` the script would end with the wrapper's.
        return format!("cd /d {cwd} && {set}call {} 2>nul", words.join(" "));
    }
    let set: String = command.env.iter().map(|(name, value)| format!("{name}={} ", quoted(value))).collect();
    format!("cd {cwd} && {set}{} 2>/dev/null </dev/null", words.join(" "))
}

fn quoted(text: &str) -> String {
    if cfg!(windows) { format!("\"{text}\"") } else { format!("'{}'", text.replace('\'', r"'\''")) }
}

/// Removes the script that earlier versions wrote into the user's own
/// configuration, where it left every project, and any other editor, without the
/// project's libraries. Only if it still is exactly what they wrote.
fn remove_the_shared_script(config_root: &Path, stdlib: &[PathBuf]) {
    let path = config_root.join("kotlin-language-server").join(SCRIPT_NAME);
    let joined = stdlib.iter().map(|jar| jar.display().to_string()).collect::<Vec<_>>().join(&SEPARATOR.to_string());
    let written = if cfg!(windows) { format!("@echo off\r\necho {joined}\r\n") } else { format!("#!/bin/sh\necho \"{joined}\"\n") };
    if std::fs::read_to_string(&path).is_ok_and(|text| text == written) {
        let _ = std::fs::remove_file(&path);
    }
}

fn kotlin_stdlib_jars(lib_dir: &Path) -> Result<Vec<PathBuf>, String> {
    let entries = std::fs::read_dir(lib_dir).map_err(|e| format!("couldn't read {}: {e}", lib_dir.display()))?;
    let mut jars: Vec<PathBuf> = entries
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.path())
        .filter(|path| {
            let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
            name.starts_with("kotlin-stdlib")
                && name.ends_with(".jar")
                && !name.contains("-common")
                && !name.contains("-sources")
        })
        .collect();
    jars.sort();
    Ok(jars)
}

fn write_if_changed(path: &Path, text: &str) -> Result<(), String> {
    if std::fs::read_to_string(path).is_ok_and(|old| old == text) {
        return Ok(());
    }
    std::fs::write(path, text).map_err(|e| format!("could not write {}: {e}", path.display()))
}

fn xdg_config_root() -> Result<PathBuf, String> {
    if let Some(dir) = std::env::var_os("XDG_CONFIG_HOME") {
        return Ok(PathBuf::from(dir));
    }
    directories::UserDirs::new()
        .map(|dirs| dirs.home_dir().join(".config"))
        .ok_or_else(|| "couldn't determine a home directory".to_string())
}

// ──────────────────────────────────────────────────────────────────────────
// Shared utilities

pub(super) fn lsp_cache_dir() -> Result<PathBuf, String> {
    let base = directories::ProjectDirs::from("", "", "foxgarden")
        .map(|dirs| dirs.data_local_dir().to_path_buf())
        .or_else(|| directories::BaseDirs::new().map(|dirs| dirs.data_local_dir().join("foxgarden")))
        .ok_or("could not resolve data dir")?;
    Ok(base.join("lsp"))
}

#[cfg(unix)]
fn ensure_executable(path: &Path) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    let mut perms = std::fs::metadata(path)
        .map_err(|e| format!("couldn't read {}: {e}", path.display()))?
        .permissions();
    perms.set_mode(perms.mode() | 0o111);
    std::fs::set_permissions(path, perms)
        .map_err(|e| format!("couldn't make {} executable: {e}", path.display()))
}

/// Windows tells a program by its extension.
#[cfg(not(unix))]
fn ensure_executable(_path: &Path) -> Result<(), String> {
    Ok(())
}

#[cfg(test)]
#[path = "kotlin_server_test.rs"]
mod kotlin_server_test;
