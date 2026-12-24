//! What a project's `lombok.config` files change of the members Lombok adds. One
//! counts for the folder it is in and those below, where another may say
//! otherwise. The questions about a source do not say which file it is: where
//! folders differ, its package and types tell.

use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::path::Path;
use std::sync::{Arc, RwLock};

use fg_extension::MemberKind;
use tree_sitter::Node;

use crate::JAVA;
use crate::declared_types::declared_types;
use crate::imports::package_of;
use crate::type_names::declared_name;

pub(crate) const FILE_NAME: &str = "lombok.config";

/// How deep in the project folders are gone through.
const MAX_DEPTH: usize = 40;

/// What holds no sources.
const SKIPPED: &[&str] = &["target", "build", "out", "node_modules"];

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
    /// Whether the folders around its own say nothing.
    is_alone: bool,
}

/// Those of a project.
#[derive(Debug, Default)]
pub(crate) struct LombokConfigs {
    /// That of its own folder, for whatever is not told below.
    of_project: Arc<LombokConfig>,
    /// By the names in full of the types outside of any other. Empty where one
    /// counts for all.
    of_types: HashMap<String, Arc<LombokConfig>>,
    /// The same by package, for a file that is new. None that differ from file
    /// to file.
    of_packages: HashMap<String, Option<Arc<LombokConfig>>>,
}

static CURRENT: RwLock<Option<Arc<LombokConfigs>>> = RwLock::new(None);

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

/// That which counts for the source that `root` is the root of, in the open
/// project.
pub(crate) fn of_source(root: Node, source: &str) -> Arc<LombokConfig> {
    #[cfg(test)]
    if let Some(config) = OF_TEST.with_borrow(Clone::clone) {
        return config;
    }
    let current = CURRENT.read().ok().and_then(|current| current.clone());
    current.map(|configs| configs.of_source(root, source)).unwrap_or_default()
}

/// Has `of_source` answer for the project at `root` from now on.
pub(crate) fn open(root: &Path) {
    // Tests run side by side, and their sources are of no project.
    if !cfg!(test) && let Ok(mut current) = CURRENT.write() {
        *current = Some(Arc::new(LombokConfigs::of_project(root)));
    }
}

impl LombokConfigs {
    pub fn of_project(root: &Path) -> Self {
        let mut sources = Vec::new();
        let of_project = Arc::new(LombokConfig::default().of_folder(root));
        go_through(root, &of_project, 0, &mut sources);
        let mut configs = Self { of_project, ..Self::default() };
        if sources.iter().all(|(_, config)| *config == configs.of_project) {
            return configs;
        }
        for (path, config) in sources {
            let Ok(source) = std::fs::read_to_string(&path) else { continue };
            let declared = declared_types(JAVA, &path, &source).into_iter();
            for type_ in declared.filter(|declared| declared.member.kind == MemberKind::Type) {
                let (package, _) = type_.qualified_name.rsplit_once('.').unwrap_or(("", &type_.qualified_name));
                match configs.of_packages.entry(package.to_string()) {
                    Entry::Vacant(entry) => {
                        entry.insert(Some(config.clone()));
                    }
                    Entry::Occupied(mut entry) if entry.get().as_ref() != Some(&config) => {
                        entry.insert(None);
                    }
                    Entry::Occupied(_) => {}
                }
                configs.of_types.insert(type_.qualified_name, config.clone());
            }
        }
        configs
    }

    pub fn of_source(&self, root: Node, source: &str) -> Arc<LombokConfig> {
        if self.of_types.is_empty() {
            return self.of_project.clone();
        }
        let package = package_of(root, source).unwrap_or_default();
        let in_full = |name: String| if package.is_empty() { name } else { format!("{package}.{name}") };
        let mut cursor = root.walk();
        let names = root.named_children(&mut cursor).filter_map(|node| declared_name(node, source));
        let of_type = names.into_iter().find_map(|name| self.of_types.get(&in_full(name)));
        of_type.or_else(|| self.of_packages.get(package)?.as_ref()).unwrap_or(&self.of_project).clone()
    }
}

/// Adds the Java files of `folder` and those in it to `sources`, each with what
/// counts for it: `config`, unless a folder below says otherwise.
fn go_through(folder: &Path, config: &Arc<LombokConfig>, depth: usize, sources: &mut Vec<(std::path::PathBuf, Arc<LombokConfig>)>) {
    let is_skipped = |name: &str| name.starts_with('.') || SKIPPED.contains(&name);
    for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        let (path, name) = (entry.path(), entry.file_name());
        // A link may lead back to where it is.
        if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            if depth < MAX_DEPTH && !name.to_str().is_none_or(is_skipped) {
                let own = path.join(FILE_NAME).is_file().then(|| Arc::new(config.of_folder(&path)));
                go_through(&path, own.as_ref().unwrap_or(config), depth + 1, sources);
            }
        } else if path.extension().is_some_and(|extension| extension == "java") {
            sources.push((path, config.clone()));
        }
    }
}

impl LombokConfig {
    /// What counts for `folder` where this one does for the folder around it.
    fn of_folder(&self, folder: &Path) -> Self {
        let text = std::fs::read_to_string(folder.join(FILE_NAME)).unwrap_or_default();
        let mut alone = Self::default();
        alone.add(&text);
        if alone.is_alone {
            return alone;
        }
        let mut config = self.clone();
        config.add(&text);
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
            "config.stopbubbling" => self.is_alone = flag == Some(true),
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

#[cfg(test)]
#[path = "lombok_config_test.rs"]
mod lombok_config_test;
