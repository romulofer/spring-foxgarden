//! What a project's `lombok.config` files change of the members Lombok adds. The
//! questions about a source do not say which file it is, so the settings are
//! those of the whole project: of two files that disagree, the one nearer to the
//! project's folder counts.

use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};

pub(crate) const FILE_NAME: &str = "lombok.config";

/// How deep in the project one is looked for: a module of a module.
const MAX_DEPTH: usize = 3;

/// What holds no sources.
const SKIPPED: &[&str] = &["target", "build", "out", "node_modules", "src"];

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct LombokConfig {
    pub is_fluent: Option<bool>,
    pub is_chained: Option<bool>,
    pub prefixes: Option<Vec<String>>,
    /// Whether a `boolean`'s getter starts with `get` too.
    pub has_no_is: bool,
    /// The name of the logger's field, `None` for `log`.
    pub logger: Option<String>,
    /// The name of a builder, with `*` for the type it builds. `None` for
    /// `*Builder`.
    pub builder: Option<String>,
    pub makes_private: bool,
    pub makes_final: bool,
}

static CURRENT: RwLock<Option<Arc<LombokConfig>>> = RwLock::new(None);

#[cfg(test)]
thread_local! {
    /// The one the test on this thread wants.
    static OF_TEST: std::cell::RefCell<Option<Arc<LombokConfig>>> = const { std::cell::RefCell::new(None) };
}

/// Runs `test` as if a project had this `config`.
#[cfg(test)]
pub(crate) fn with_config<T>(config: &str, test: impl FnOnce() -> T) -> T {
    let mut parsed = LombokConfig::default();
    parsed.add(config);
    OF_TEST.set(Some(Arc::new(parsed)));
    let result = test();
    OF_TEST.set(None);
    result
}

/// That of the open project.
pub(crate) fn current() -> Arc<LombokConfig> {
    #[cfg(test)]
    return OF_TEST.with_borrow(Clone::clone).unwrap_or_default();
    #[cfg(not(test))]
    CURRENT.read().ok().and_then(|current| current.clone()).unwrap_or_default()
}

/// Has `current` answer for the project at `root` from now on.
pub(crate) fn open(root: &Path) {
    if let Ok(mut current) = CURRENT.write() {
        *current = Some(Arc::new(LombokConfig::of_project(root)));
    }
}

impl LombokConfig {
    pub fn of_project(root: &Path) -> Self {
        let mut config = Self::default();
        // The nearest last, which is the one that counts.
        for file in files_in(root).into_iter().rev() {
            if let Ok(text) = std::fs::read_to_string(file) {
                config.add(&text);
            }
        }
        config
    }

    /// Takes in the settings in `text`: `key = value`, `key += value`,
    /// `key -= value` and `clear key`, in any case.
    fn add(&mut self, text: &str) {
        for line in text.lines() {
            let line = line.split('#').next().unwrap_or_default().trim();
            if let Some(key) = line.strip_prefix("clear ") {
                self.set(key, None);
            } else if let Some((key, prefix)) = line.split_once("+=") {
                if is_prefixes(key) {
                    self.prefixes.get_or_insert_default().push(prefix.trim().to_string());
                }
            } else if let Some((key, prefix)) = line.split_once("-=") {
                if let Some(prefixes) = self.prefixes.as_mut().filter(|_| is_prefixes(key)) {
                    prefixes.retain(|known| known != prefix.trim());
                }
            } else if let Some((key, value)) = line.split_once('=') {
                self.set(key, Some(value.trim()));
            }
        }
    }

    fn set(&mut self, key: &str, value: Option<&str>) {
        let flag = value.map(|value| value.eq_ignore_ascii_case("true"));
        let name = value.filter(|value| !value.is_empty()).map(str::to_string);
        match key.trim().to_lowercase().as_str() {
            "lombok.accessors.fluent" => self.is_fluent = flag,
            "lombok.accessors.chain" => self.is_chained = flag,
            "lombok.accessors.prefix" => self.prefixes = name.map(|prefix| vec![prefix]),
            "lombok.getter.noisprefix" => self.has_no_is = flag == Some(true),
            "lombok.log.fieldname" => self.logger = name,
            "lombok.builder.classname" => self.builder = name,
            "lombok.fielddefaults.defaultprivate" => self.makes_private = flag == Some(true),
            "lombok.fielddefaults.defaultfinal" => self.makes_final = flag == Some(true),
            _ => {}
        }
    }
}

fn is_prefixes(key: &str) -> bool {
    key.trim().eq_ignore_ascii_case("lombok.accessors.prefix")
}

/// The files of `root` and the folders in it, the nearest first.
fn files_in(root: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut folders = vec![root.to_path_buf()];
    for _ in 0..=MAX_DEPTH {
        folders.sort_unstable();
        found.extend(folders.iter().map(|folder| folder.join(FILE_NAME)).filter(|file| file.is_file()));
        folders = folders.iter().flat_map(|folder| folders_in(folder)).collect();
    }
    found
}

fn folders_in(folder: &Path) -> Vec<PathBuf> {
    let entries = std::fs::read_dir(folder).into_iter().flatten().flatten();
    let is_wanted = |name: &str| !name.starts_with('.') && !SKIPPED.contains(&name);
    let folders = entries.filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()) && entry.file_name().to_str().is_some_and(is_wanted));
    folders.map(|entry| entry.path()).collect()
}

#[cfg(test)]
#[path = "lombok_config_test.rs"]
mod lombok_config_test;
