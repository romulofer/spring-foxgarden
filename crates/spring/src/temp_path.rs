//! Unique scratch-file paths for tools that only write their output to a
//! file (`mvn -Dmdep.outputFile`, SpotBugs `-output`) or only read their
//! input from one (Gradle `--init-script`).

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT: AtomicU64 = AtomicU64::new(0);

/// A path in the system temp directory, `foxgarden-<label>-<pid>-<n>.<ext>`,
/// that no other call in any process returns: the pid separates processes and
/// the counter separates calls within one, so a run resolving its classpath
/// while a background scan does too never truncates the other's file.
pub(crate) fn unique_temp_path(label: &str, extension: &str) -> PathBuf {
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    std::env::temp_dir().join(format!("foxgarden-{label}-{}-{n}.{extension}", std::process::id()))
}

#[cfg(test)]
#[path = "temp_path_test.rs"]
mod temp_path_test;
