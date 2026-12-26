//! ktlint and google-java-format, for the projects whose build or
//! `.editorconfig` names them. Neither is installed here: ktlint has to be on
//! the `PATH`, and google-java-format's jars are those the project's own plugin
//! downloaded, where it is not.

use std::path::{Path, PathBuf};

use fg_extension::CommandSpec;

use crate::installed_jdks::installed_jdk_homes;
use crate::java_settings::jdk_major;
use crate::local_jars::local_jars;
use crate::{JAVA, KOTLIN};

const BUILD_FILES: [&str; 4] = ["pom.xml", "build.gradle.kts", "build.gradle", "gradle/libs.versions.toml"];

/// Since then ktlint logs to its standard output unless told not to, which the
/// versions before do not know.
const KTLINT_THAT_LOGS: (u32, u32) = (0, 48);

/// What google-java-format opens of the compiler it parses with.
const COMPILER_PACKAGES: [&str; 6] = ["api", "code", "file", "parser", "tree", "util"];

/// What formats `file`, given its text on the standard input. `None` in a
/// project that names no formatter, `Err` where the one it names is not on this
/// machine.
pub(crate) fn formatter(language_id: &str, project_root: &Path, file: &Path) -> Option<Result<CommandSpec, String>> {
    match language_id {
        KOTLIN if uses_ktlint(project_root, file) => Some(ktlint(file, on_path("ktlint"))),
        JAVA => {
            let build = google_build(project_root, file)?;
            Some(google_java_format(&build, project_root, file))
        }
        _ => None,
    }
}

fn folders<'a>(project_root: &'a Path, file: &'a Path) -> impl Iterator<Item = &'a Path> {
    file.ancestors().skip(1).take_while(move |folder| folder.starts_with(project_root))
}

fn uses_ktlint(project_root: &Path, file: &Path) -> bool {
    let names_it = |path: PathBuf| std::fs::read_to_string(path).is_ok_and(|text| text.contains("ktlint"));
    folders(project_root, file).any(|folder| names_it(folder.join(".editorconfig")) || BUILD_FILES.iter().any(|name| names_it(folder.join(name))))
}

/// `program` starts in the file's folder, from where it looks for its
/// `.editorconfig`.
fn ktlint(file: &Path, program: Option<PathBuf>) -> Result<CommandSpec, String> {
    let program = program.ok_or("the project is formatted by ktlint, which is not on the PATH")?;
    let logs = ktlint_version(&program).is_none_or(|version| version >= KTLINT_THAT_LOGS);
    let folder = file.parent().unwrap_or(file);
    // It ends with 1 where a problem is left that only a person can put right.
    let command = CommandSpec::new(program, folder).args(["--stdin", "--format"]).fine_exit_code(1);
    Ok(if logs { command.arg("--log-level=none") } else { command })
}

/// Of the jar that ktlint's program is, with a script in front.
fn ktlint_version(program: &Path) -> Option<(u32, u32)> {
    let mut jar = zip::ZipArchive::new(std::fs::File::open(program).ok()?).ok()?;
    let manifest = std::io::read_to_string(jar.by_name("META-INF/MANIFEST.MF").ok()?).ok()?;
    let version = manifest.lines().find_map(|line| line.strip_prefix("Implementation-Version: "))?;
    let mut numbers = version.trim().split('.').map(str::parse);
    Some((numbers.next()?.ok()?, numbers.next()?.ok()?))
}

/// The text of the nearest build file that has google-java-format format the
/// project: Spotless's `googleJavaFormat()`, or a plugin of its own.
fn google_build(project_root: &Path, file: &Path) -> Option<String> {
    let names_it = |text: &String| {
        let plain = text.to_lowercase().replace('-', "");
        plain.contains("googlejavaformat") || plain.contains("fmtmavenplugin")
    };
    folders(project_root, file).find_map(|folder| BUILD_FILES.iter().filter_map(|name| std::fs::read_to_string(folder.join(name)).ok()).find(names_it))
}

fn google_java_format(build: &str, project_root: &Path, file: &Path) -> Result<CommandSpec, String> {
    let command = match on_path("google-java-format") {
        Some(program) => CommandSpec::new(program, project_root),
        None => {
            let jars = google_jars(build, &local_jars("com.google.googlejavaformat", "google-java-format"), &local_jars("com.google.guava", "guava"));
            let jars = jars.ok_or("the project is formatted by google-java-format, which is neither on the PATH nor downloaded by its build yet")?;
            let java = compiler_home(&installed_jdk_homes()).ok_or("google-java-format needs a JDK 21 or newer")?;
            with_jars(CommandSpec::new(java.join("bin").join(format!("java{}", std::env::consts::EXE_SUFFIX)), project_root), &jars)
        }
    };
    let command = if build.to_lowercase().contains("aosp") { command.arg("--aosp") } else { command };
    Ok(command.arg(format!("--assume-filename={}", file.display())).arg("-"))
}

/// The jar of the version the build names, else of the newest, and the newest
/// Guava, the one library it needs.
fn google_jars(build: &str, formatters: &[(String, PathBuf)], guavas: &[(String, PathBuf)]) -> Option<[PathBuf; 2]> {
    let is_named = |version: &str| build.contains(&format!("\"{version}\"")) || build.contains(&format!("'{version}'")) || build.contains(&format!(">{version}<"));
    let named = formatters.iter().rev().find(|(version, _)| is_named(version));
    let (_, formatter) = named.or_else(|| formatters.last())?;
    // The Android one lacks what is newer than Java 7.
    let (_, guava) = guavas.iter().rev().find(|(version, _)| !version.contains("android"))?;
    Some([formatter.clone(), guava.clone()])
}

fn with_jars(command: CommandSpec, jars: &[PathBuf]) -> CommandSpec {
    let class_path = std::env::join_paths(jars).unwrap_or_default().to_string_lossy().into_owned();
    let exports = COMPILER_PACKAGES.map(|package| format!("--add-exports=jdk.compiler/com.sun.tools.javac.{package}=ALL-UNNAMED"));
    command.args(exports).args(["-cp", &class_path, "com.google.googlejavaformat.java.Main"])
}

/// The oldest JDK that runs every version of the formatter: it goes by the
/// inside of the compiler, which a newer one may have changed.
fn compiler_home(homes: &[PathBuf]) -> Option<PathBuf> {
    let has_compiler = |home: &&PathBuf| home.join("bin").join(format!("javac{}", std::env::consts::EXE_SUFFIX)).is_file();
    let known = homes.iter().filter(has_compiler).filter_map(|home| Some((jdk_major(home)?, home)));
    known.filter(|(major, _)| *major >= 21).min_by_key(|(major, _)| *major).map(|(_, home)| home.clone())
}

fn on_path(name: &str) -> Option<PathBuf> {
    let endings: &[&str] = if cfg!(windows) { &[".exe", ".bat", ".cmd"] } else { &[""] };
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path).flat_map(|folder| endings.iter().map(move |ending| folder.join(format!("{name}{ending}")))).find(|program| program.is_file())
}

#[cfg(test)]
#[path = "formatters_test.rs"]
mod formatters_test;
