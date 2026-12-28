//! The JDKs installed on this computer.

use std::path::{Path, PathBuf};
use std::process::Command;

use fg_extension::InstalledRuntime;

/// The launcher in a JDK's `bin`.
pub(crate) const JAVA: &str = if cfg!(windows) { "java.exe" } else { "java" };

/// The compiler in a JDK's `bin`.
pub(crate) const JAVAC: &str = if cfg!(windows) { "javac.exe" } else { "javac" };

pub(super) fn java_command(java_home: &str) -> PathBuf {
    let home = if java_home.trim().is_empty() {
        std::env::var_os("JAVA_HOME").map(PathBuf::from)
    } else {
        Some(PathBuf::from(java_home.trim()))
    };
    match home {
        Some(home) => home.join("bin").join(JAVA),
        None => PathBuf::from("java"),
    }
}

pub(super) fn detect_major_version_at(java: &Path) -> Result<u32, String> {
    let output = Command::new(java)
        .arg("-version")
        .output()
        .map_err(|e| format!("couldn't run {}: {e}", java.display()))?;
    let banner = String::from_utf8_lossy(&output.stderr);
    java_major_version(&banner).ok_or_else(|| {
        format!("couldn't read a version out of `{} -version`", java.display())
    })
}

pub(super) fn java_major_version(version_output: &str) -> Option<u32> {
    let quoted = version_output.split('"').nth(1)?;
    let mut parts = quoted.split(['.', '_', '-', '+']);
    let first = parts.next()?;
    if first == "1" {
        parts.next()?.parse().ok()
    } else {
        first.parse().ok()
    }
}

// ──────────────────────────────────────────────────────────────────────────
// JDK discovery — background scan for the language server's runtime list

static INSTALLED_RUNTIMES: std::sync::OnceLock<std::sync::Mutex<Option<Vec<InstalledRuntime>>>> =
    std::sync::OnceLock::new();

static RUNTIME_SCAN_STARTED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

fn runtimes_cache() -> &'static std::sync::Mutex<Option<Vec<InstalledRuntime>>> {
    INSTALLED_RUNTIMES.get_or_init(|| std::sync::Mutex::new(None))
}

/// Non-blocking snapshot of the JDK scan result. Empty until the background
/// scan (started here on first call) completes.
pub(super) fn installed_runtimes_snapshot() -> Vec<InstalledRuntime> {
    if let Some(found) = runtimes_cache().lock().ok().and_then(|c| c.clone()) {
        return found;
    }
    if !RUNTIME_SCAN_STARTED.swap(true, std::sync::atomic::Ordering::SeqCst) {
        std::thread::spawn(|| {
            let found = scan_installed_runtimes();
            if let Ok(mut cached) = runtimes_cache().lock() {
                *cached = Some(found);
            }
        });
    }
    Vec::new()
}

/// The home of every JDK found on this machine, `JAVA_HOME`'s and the one on
/// the `PATH` before the others, and those without a compiler last.
pub(super) fn installed_jdk_homes() -> Vec<PathBuf> {
    let mut candidates = jdk_home_candidates(
        std::env::var_os("JAVA_HOME").map(PathBuf::from),
        java_on_path(),
        &jdk_search_roots(),
    );
    compilers_first(&mut candidates);
    candidates
}

pub(super) fn scan_installed_runtimes() -> Vec<InstalledRuntime> {
    let candidates = installed_jdk_homes();
    let mut runtimes: Vec<InstalledRuntime> = Vec::new();
    for home in candidates {
        let Some(major) = java_major_at(&home) else {
            continue;
        };
        if runtimes.iter().any(|r| r.major == major) {
            continue;
        }
        runtimes.push(InstalledRuntime {
            major,
            name: execution_environment_name(major),
            path: home,
        });
    }
    runtimes
}

/// Moves the homes without a compiler (a JRE, as Linux distributions package
/// separately) behind the others, which keep their order: only one install per
/// release is kept, and a project cannot be built with a JRE.
pub(super) fn compilers_first(homes: &mut [PathBuf]) {
    homes.sort_by_key(|home| !has_compiler(home));
}

pub(super) fn has_compiler(home: &Path) -> bool {
    let bin = home.join("bin");
    bin.join("javac").is_file() || bin.join("javac.exe").is_file()
}

pub(super) fn jdk_install(home: PathBuf, major: u32) -> fg_extension::RuntimeInstall {
    let label = if has_compiler(&home) { format!("Java {major}") } else { format!("Java {major} (JRE)") };
    fg_extension::RuntimeInstall {
        home,
        label,
        major_version: major,
    }
}

pub(super) fn execution_environment_name(major: u32) -> String {
    match major {
        0..=5 => "J2SE-1.5".to_string(),
        6..=8 => format!("JavaSE-1.{major}"),
        _ => format!("JavaSE-{major}"),
    }
}

pub(super) fn java_on_path() -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|dir| dir.join(JAVA))
        .find(|candidate| candidate.is_file())
        .and_then(|candidate| fg_extension::real_path(&candidate).ok())
}

fn jdk_search_roots() -> Vec<PathBuf> {
    let mut roots = vec![
        PathBuf::from("/usr/lib/jvm"),
        PathBuf::from("/usr/lib64/jvm"),
        PathBuf::from("/opt/java"),
        PathBuf::from("/Library/Java/JavaVirtualMachines"),
    ];
    if let Some(home) = directories::BaseDirs::new().map(|dirs| dirs.home_dir().to_path_buf()) {
        roots.push(home.join(".sdkman/candidates/java"));
        roots.push(home.join(".asdf/installs/java"));
        roots.push(home.join(".jdks"));
        roots.push(home.join("Library/Java/JavaVirtualMachines"));
    }
    #[cfg(windows)]
    {
        for program_files in [std::env::var_os("ProgramFiles"), std::env::var_os("ProgramFiles(x86)")]
            .into_iter()
            .flatten()
        {
            let base = PathBuf::from(program_files);
            roots.push(base.join("Java"));
            roots.push(base.join("Eclipse Adoptium"));
            roots.push(base.join("Amazon Corretto"));
            roots.push(base.join("Microsoft"));
            roots.push(base.join("Zulu"));
        }
    }
    roots
}

fn java_home_at(dir: &Path) -> Option<PathBuf> {
    [dir.to_path_buf(), dir.join("Contents").join("Home")]
        .into_iter()
        .find(|home| home.join("bin").join(JAVA).is_file())
}

pub(super) fn version_hint(name: &str) -> u32 {
    name.split(|c: char| !c.is_ascii_digit())
        .find(|part| !part.is_empty())
        .and_then(|part| part.parse().ok())
        .unwrap_or(0)
}

pub(super) fn jdk_home_candidates(
    env_home: Option<PathBuf>,
    path_java: Option<PathBuf>,
    roots: &[PathBuf],
) -> Vec<PathBuf> {
    let mut candidates = Vec::new();
    candidates.extend(env_home);
    candidates.extend(path_java.and_then(|java| java.parent()?.parent().map(Path::to_path_buf)));

    for root in roots {
        let Ok(entries) = std::fs::read_dir(root) else {
            continue;
        };
        let mut installs: Vec<_> = entries
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| path.is_dir())
            .collect();
        installs.sort_by(|a, b| {
            let hint =
                |path: &Path| version_hint(&path.file_name().unwrap_or_default().to_string_lossy());
            hint(b).cmp(&hint(a)).then_with(|| b.file_name().cmp(&a.file_name()))
        });
        candidates.extend(installs);
    }

    let mut seen = std::collections::HashSet::new();
    candidates
        .iter()
        .filter_map(|candidate| java_home_at(candidate))
        .filter(|home| seen.insert(fg_extension::real_path(home).unwrap_or_else(|_| home.clone())))
        .collect()
}

fn java_major_at(home: &Path) -> Option<u32> {
    detect_major_version_at(&home.join("bin").join(JAVA)).ok()
}
