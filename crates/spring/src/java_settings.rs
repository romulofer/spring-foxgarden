//! A project's own Java settings (Settings > Project Settings): which JDK
//! builds and runs it, its language level, and annotation processing. They
//! reach Maven and Gradle as command-line options and jdt.ls as settings, so
//! the project's build files are never edited.
//!
//! How each one gets there:
//! - Maven takes `-D` properties, which win over the POM's `<properties>`, but
//!   not over a value written straight into a plugin's `<configuration>`, and
//!   there is none for the processors. An extension of Maven's of our own
//!   (`maven/ProjectSettings.java`) changes the plugins of the project in memory.
//!   jdt.ls takes neither, so it gets the properties as a profile in a global
//!   settings file; the user's own `settings.xml` still applies.
//! - Gradle has no option for any of it, so both the build and jdt.ls run an
//!   init script.
//!
//! Kotlin's JVM target follows the level, as far as its compiler knows it.

use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};

use fg_extension::{
    CommandSpec, LocalizedText, PROJECT_CONFIG_FILE, PROJECT_SETTINGS_KEY, ProjectSettingContribution,
    ProjectSettingKind, ProjectSettingOption,
};

use crate::build_tools::{GRADLE, MAVEN};
use crate::java_release::parse_release_token;

const JDK_SETTING: &str = "java.jdk";
const LEVEL_SETTING: &str = "java.language_level";
const PROCESSING_SETTING: &str = "java.annotation_processing";
const PROCESSOR_PATH_SETTING: &str = "java.processor_path";
const PROCESSOR_OPTIONS_SETTING: &str = "java.processor_options";

const ON: &str = "on";
const OFF: &str = "off";

/// The levels offered: the ones a current JDK still compiles for.
const LEVELS: std::ops::RangeInclusive<u32> = 8..=27;

/// From this release on, `javac` runs processors found on the classpath only
/// when told to.
const PROCESSING_OFF_BY_DEFAULT: u32 = 23;

pub fn contributions() -> Vec<ProjectSettingContribution> {
    let both = || vec![MAVEN.to_string(), GRADLE.to_string()];
    let text = |en: &str, pt: &str| vec![LocalizedText::new("en-US", en), LocalizedText::new("pt-BR", pt)];
    let option = |value: &str, label| ProjectSettingOption {
        value: value.to_string(),
        label,
    };
    vec![
        ProjectSettingContribution {
            id: JDK_SETTING.to_string(),
            build_tool_ids: both(),
            label: text("JDK", "JDK"),
            hint: text(
                "Builds, runs and debugs the project. Set by the project: the JDK the build tool finds by itself.",
                "Compila, executa e depura o projeto. Definido pelo projeto: o JDK que a ferramenta de build encontra.",
            ),
            kind: ProjectSettingKind::Runtime {
                runtime_id: crate::JDK.to_string(),
            },
        },
        ProjectSettingContribution {
            id: LEVEL_SETTING.to_string(),
            build_tool_ids: both(),
            label: text("Java language level", "Nível da linguagem Java"),
            hint: text(
                "Used here instead of the one in the build file, which is not changed.",
                "Usado aqui no lugar do que está no arquivo de build, que não é alterado.",
            ),
            kind: ProjectSettingKind::Choice {
                options: LEVELS.map(|level| option(&level.to_string(), Vec::new())).collect(),
            },
        },
        ProjectSettingContribution {
            id: PROCESSING_SETTING.to_string(),
            build_tool_ids: both(),
            label: text("Annotation processing", "Processamento de anotações"),
            hint: text(
                "Used here instead of what the build file says, which is not changed.",
                "Usado aqui no lugar do que diz o arquivo de build, que não é alterado.",
            ),
            kind: ProjectSettingKind::Choice {
                options: vec![
                    option(ON, text("Enabled", "Ativado")),
                    option(OFF, text("Disabled", "Desativado")),
                ],
            },
        },
        ProjectSettingContribution {
            id: PROCESSOR_PATH_SETTING.to_string(),
            build_tool_ids: both(),
            label: text("Processor path", "Caminho dos processadores"),
            hint: text(
                "Jars added to the build file's own, separated like a classpath. With Maven, not where the POM has annotationProcessorPaths, and only in builds, not in the editor.",
                "Jars somados aos do arquivo de build, separados como em um classpath. Com Maven, não onde o POM tem annotationProcessorPaths, e só nos builds, não no editor.",
            ),
            kind: ProjectSettingKind::Text,
        },
        ProjectSettingContribution {
            id: PROCESSOR_OPTIONS_SETTING.to_string(),
            build_tool_ids: both(),
            label: text("Processor options", "Opções dos processadores"),
            hint: text(
                "key=value pairs separated by spaces, without the -A.",
                "Pares chave=valor separados por espaços, sem o -A.",
            ),
            kind: ProjectSettingKind::Text,
        },
    ]
}

/// The project's answers. The default is "nothing set", under which every
/// method here adds nothing.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub struct JavaSettings {
    /// The chosen JDK's home. A folder that is not on this machine (the file
    /// travels with the project) is dropped when read.
    pub jdk: Option<PathBuf>,
    pub level: Option<u32>,
    pub annotation_processing: Option<bool>,
    pub processor_path: Vec<PathBuf>,
    /// Without their `-A`.
    pub processor_options: Vec<String>,
    /// The project's `.mvn` folder has Maven load extensions of its own by the
    /// property ours would be loaded by.
    pub has_own_maven_extensions: bool,
}

/// `maven/ProjectSettings.java`, built by `maven/build.sh`.
const MAVEN_EXTENSION: &[u8] = include_bytes!("../maven/project-settings.jar");
/// The property naming the jars Maven loads as extensions of its own.
const MAVEN_EXTENSIONS_PROPERTY: &str = "maven.ext.class.path";

impl JavaSettings {
    /// What is saved for the project at `project_root`. A missing or unusable
    /// file reads as nothing set.
    pub fn load(project_root: &Path) -> Self {
        let Ok(text) = std::fs::read_to_string(project_root.join(PROJECT_CONFIG_FILE)) else {
            return Self::default();
        };
        let settings = Self::parse(&text, project_root);
        if settings.is_default() {
            return settings;
        }
        let names_extensions = |name: &str| {
            let options = std::fs::read_to_string(project_root.join(".mvn").join(name));
            options.is_ok_and(|options| options.contains(MAVEN_EXTENSIONS_PROPERTY))
        };
        let has_own_maven_extensions = ["maven.config", "jvm.config"].into_iter().any(names_extensions);
        Self { has_own_maven_extensions, ..settings }
    }

    /// Like [`Self::load`] for one module of a Maven build, whose settings are
    /// those of the project it belongs to: the nearest up the chain of folders
    /// that still hold a `pom.xml`.
    pub fn load_for_maven_module(module_root: &Path) -> Self {
        module_root
            .ancestors()
            .take_while(|dir| dir.join("pom.xml").is_file())
            .find(|dir| dir.join(PROJECT_CONFIG_FILE).is_file())
            .map(Self::load)
            .unwrap_or_default()
    }

    fn parse(text: &str, project_root: &Path) -> Self {
        let config: serde_json::Value = serde_json::from_str(text).unwrap_or_default();
        let value = |id: &str| {
            config[PROJECT_SETTINGS_KEY][id]
                .as_str()
                .map(str::trim)
                .filter(|value| !value.is_empty())
        };
        Self {
            jdk: value(JDK_SETTING).map(PathBuf::from).filter(|home| home.is_dir()),
            level: value(LEVEL_SETTING)
                .and_then(|level| level.parse().ok())
                .filter(|level| LEVELS.contains(level)),
            annotation_processing: value(PROCESSING_SETTING).and_then(|value| match value {
                ON => Some(true),
                OFF => Some(false),
                _ => None,
            }),
            processor_path: value(PROCESSOR_PATH_SETTING)
                .map(|path| std::env::split_paths(path).map(|entry| project_root.join(entry)).collect())
                .unwrap_or_default(),
            processor_options: value(PROCESSOR_OPTIONS_SETTING)
                .map(fg_extension::split_arguments)
                .unwrap_or_default()
                .into_iter()
                .map(|option| option.strip_prefix("-A").map(str::to_string).unwrap_or(option))
                .collect(),
            has_own_maven_extensions: false,
        }
    }

    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// The `java` to run the project's own program with.
    pub fn java_program(&self) -> PathBuf {
        match &self.jdk {
            Some(home) => home.join("bin").join(crate::installed_jdks::JAVA),
            None => PathBuf::from("java"),
        }
    }

    /// `command`, a Maven or Gradle invocation, made to honor the settings.
    pub fn apply(&self, tool_id: &str, mut command: CommandSpec) -> CommandSpec {
        // Maven reads a `-D` anywhere; Gradle's options go before its tasks,
        // which lets a task's own options (`--tests`) stay beside it.
        let args = if tool_id == GRADLE { self.gradle_args() } else { self.maven_args() };
        command.args.splice(0..0, args);
        match &self.jdk {
            Some(home) => command.env("JAVA_HOME", home.display().to_string()),
            None => command,
        }
    }

    /// The same for a process this extension runs itself. Call it before
    /// adding the tool's tasks.
    pub fn apply_to_process(&self, tool_id: &str, process: &mut std::process::Command) {
        process.args(if tool_id == GRADLE { self.gradle_args() } else { self.maven_args() });
        if let Some(home) = &self.jdk {
            process.env("JAVA_HOME", home);
        }
    }

    fn maven_args(&self) -> Vec<String> {
        self.maven_properties()
            .into_iter()
            .map(|(name, value)| format!("-D{name}={value}"))
            .chain(self.maven_extension_args())
            .collect()
    }

    /// Has Maven load our extension, with what it is to change.
    fn maven_extension_args(&self) -> Vec<String> {
        let settings = self.maven_extension_settings();
        if settings.is_empty() || self.has_own_maven_extensions {
            return Vec::new();
        }
        let extension = cached_file(&cache_dir(), "jar", MAVEN_EXTENSION);
        let settings = cached_file(&cache_dir(), "txt", settings.as_bytes());
        vec![
            format!("-D{MAVEN_EXTENSIONS_PROPERTY}={}", extension.display()),
            format!("-Dfoxgarden.settings={}", settings.display()),
        ]
    }

    /// The settings as `maven/ProjectSettings.java` reads them.
    fn maven_extension_settings(&self) -> String {
        let level = self.level.map(|level| ("level", level.to_string()));
        let proc = self.maven_proc().map(|proc| ("proc", proc.to_string()));
        // Maven takes a folder for no dependency.
        let jars = self.processor_path.iter().filter(|path| path.is_file()).map(|path| ("path", path.display().to_string()));
        let options = self.processor_options.iter().map(|option| ("option", option.clone()));
        let settings = level.into_iter().chain(proc).chain(jars).chain(options);
        settings.map(|(name, value)| format!("{name}={value}\n")).collect()
    }

    /// What Maven's compiler plugin is told about running processors.
    fn maven_proc(&self) -> Option<&'static str> {
        match self.annotation_processing? {
            false => Some("none"),
            // Older compilers process by default, and refuse the word `full`.
            true => self.compiler_major().filter(|major| *major >= PROCESSING_OFF_BY_DEFAULT).map(|_| "full"),
        }
    }

    /// `source` and `target` besides `release`: the compiler plugin ignores
    /// `release` on a JDK 8.
    fn maven_properties(&self) -> Vec<(&'static str, String)> {
        let mut properties = Vec::new();
        if let Some(level) = self.level {
            for name in ["maven.compiler.release", "maven.compiler.source", "maven.compiler.target"] {
                properties.push((name, level.to_string()));
            }
        }
        properties.extend(self.maven_proc().map(|proc| ("maven.compiler.proc", proc.to_string())));
        properties
    }

    /// The release of the JDK the build tool will run on: the chosen one, else
    /// `JAVA_HOME`'s, else the one on the `PATH`. `None` when none says.
    pub fn compiler_major(&self) -> Option<u32> {
        let ambient = || match std::env::var_os("JAVA_HOME") {
            Some(home) => Some(PathBuf::from(home)),
            None => Some(crate::java_on_path()?.parent()?.parent()?.to_path_buf()),
        };
        jdk_major(&self.jdk.clone().or_else(ambient)?)
    }

    fn gradle_args(&self) -> Vec<String> {
        let mut args = Vec::new();
        if let Some(home) = &self.jdk {
            // Wins over an `org.gradle.java.home` in gradle.properties. The
            // second one lets a toolchain request find a JDK that sits outside
            // the folders Gradle searches.
            args.push(format!("-Dorg.gradle.java.home={}", home.display()));
            args.push(format!("-Dorg.gradle.java.installations.paths={}", home.display()));
        }
        args.extend(self.gradle_init_script_args());
        args
    }

    /// `--init-script <file>`, or nothing when no setting needs one. A script
    /// that could not be written is still named: Gradle then fails saying so,
    /// where dropping it would build with the settings silently ignored.
    fn gradle_init_script_args(&self) -> Vec<String> {
        let Some(script) = self.gradle_init_script() else {
            return Vec::new();
        };
        let path = cached_file(&cache_dir(), "gradle", script.as_bytes());
        vec!["--init-script".to_string(), path.display().to_string()]
    }

    /// The init script that applies the settings to every Java project of a
    /// build, after its own build script had its say.
    ///
    /// A build that declares a toolchain compiles with that JDK whatever Gradle
    /// itself runs on, so the toolchain is what a chosen JDK, or a level newer
    /// than the toolchain, has to replace; the level it declared then stays as
    /// the level compiled for. The Eclipse part is for jdt.ls: the container
    /// naming the project's JRE is fixed before this script runs.
    fn gradle_init_script(&self) -> Option<String> {
        let only_gradle_args = Self {
            jdk: self.jdk.clone(),
            ..Self::default()
        };
        if self.is_default() || (*self == only_gradle_args && self.jdk_major().is_none()) {
            return None;
        }
        let number = |value: Option<u32>| value.map_or("null".to_string(), |value| value.to_string());
        let list = |values: Vec<String>| {
            let quoted: Vec<String> = values.iter().map(|value| groovy_string(value)).collect();
            format!("[{}]", quoted.join(", "))
        };
        Some(
            GRADLE_INIT_SCRIPT
                .replace("__LEVEL__", &number(self.level))
                .replace("__JDK__", &number(self.jdk_major()))
                .replace(
                    "__PROCESSING__",
                    match self.annotation_processing {
                        Some(true) => "true",
                        Some(false) => "false",
                        None => "null",
                    },
                )
                .replace(
                    "__PROCESSOR_PATH__",
                    &list(self.processor_path.iter().map(|path| path.display().to_string()).collect()),
                )
                .replace(
                    "__PROCESSOR_OPTIONS__",
                    &list(self.processor_options.iter().map(|option| format!("-A{option}")).collect()),
                ),
        )
    }

    fn jdk_major(&self) -> Option<u32> {
        self.jdk.as_deref().and_then(jdk_major)
    }

    /// The part of jdt.ls's `settings.java` these settings decide, for it to
    /// import the project the way the build tool will build it. `None` when
    /// nothing is set.
    pub fn jdtls_settings(&self) -> Option<serde_json::Value> {
        if self.is_default() {
            return None;
        }
        let mut gradle = serde_json::json!({
            "annotationProcessing": { "enabled": self.annotation_processing != Some(false) },
        });
        if let Some(home) = &self.jdk {
            gradle["java"] = serde_json::json!({ "home": home.display().to_string() });
        }
        let args = self.gradle_init_script_args();
        if !args.is_empty() {
            gradle["arguments"] = serde_json::json!(args);
        }
        let mut settings = serde_json::json!({ "import": { "gradle": gradle } });
        let properties = self.maven_properties();
        if !properties.is_empty() {
            let file = cached_file(&cache_dir(), "xml", maven_settings_file(&properties).as_bytes());
            settings["configuration"] =
                serde_json::json!({ "maven": { "globalSettings": file.display().to_string() } });
        }
        Some(settings)
    }

    /// The arguments giving jdt.ls a workspace of its own for these settings.
    /// It applies them only while it first imports a project, so in the
    /// workspace it already has they would change nothing. The project's
    /// Eclipse files are kept in that workspace too, not in the project.
    ///
    /// A project with `lombok` has one of its own as well. Adding the
    /// dependency restarts jdt.ls, for the Java agent, while it is still
    /// reading the changed build file: it then saves a workspace that takes
    /// the file for read but lacks the dependency, and the next server
    /// restores that and goes on reporting `lombok` as unresolved.
    pub fn jdtls_workspace_args(&self, project_root: &Path, lombok: bool) -> Vec<String> {
        if self.is_default() && !lombok {
            return Vec::new();
        }
        let project = project_cache_dir("workspaces", project_root);
        let key = if lombok { hash(&(self, "lombok")) } else { hash(self) };
        let workspace = project.join(format!("{key:016x}"));
        // Settings changed back and forth would otherwise leave one behind
        // each time.
        for old in std::fs::read_dir(&project).into_iter().flatten().flatten() {
            if old.path() != workspace {
                let _ = std::fs::remove_dir_all(old.path());
            }
        }
        vec![
            "-data".to_string(),
            workspace.display().to_string(),
            "--jvm-arg=-Djava.import.generatesMetadataFilesAtProjectRoot=false".to_string(),
        ]
    }
}

const GRADLE_INIT_SCRIPT: &str = r#"// Written by FoxGarden from this project's settings.
def level = __LEVEL__
def jdk = __JDK__
def processing = __PROCESSING__
def processorPath = __PROCESSOR_PATH__
def processorOptions = __PROCESSOR_OPTIONS__

allprojects { p ->
    p.plugins.withId('java-base') {
        p.afterEvaluate {
            def java = p.extensions.getByName('java')
            def compileFor = level
            def toolchain = java.toolchain.languageVersion
            def declared = toolchain.orNull?.asInt()
            def wanted = jdk ?: (level != null && declared != null && level > declared ? level : declared)
            if (declared != null && wanted != declared) {
                if (compileFor == null) compileFor = java.targetCompatibility.majorVersion as int
                toolchain.set(org.gradle.jvm.toolchain.JavaLanguageVersion.of(wanted))
            }
            if (compileFor != null) {
                java.sourceCompatibility = JavaVersion.toVersion(compileFor)
                java.targetCompatibility = JavaVersion.toVersion(compileFor)
            }
            p.tasks.withType(JavaCompile).configureEach {
                if (compileFor != null && jdk != 8) options.release.set(compileFor)
                if (processing == false) {
                    options.compilerArgs.remove('-proc:full')
                    options.compilerArgs.add('-proc:none')
                } else {
                    if (processing) options.compilerArgs.remove('-proc:none')
                    if (processorPath) {
                        options.annotationProcessorPath = p.files(options.annotationProcessorPath ?: [], processorPath)
                    }
                    options.compilerArgs.addAll(processorOptions)
                }
            }
        }
    }
}

// The plugin's classes are not known to this script: they are reached through its
// tasks.
if (level != null) {
    allprojects { p ->
        p.afterEvaluate {
            p.tasks.configureEach { task ->
                def options = task.hasProperty('compilerOptions') ? task.compilerOptions : null
                if (options?.hasProperty('jvmTarget')) {
                    def targets = options.getClass().classLoader.loadClass('org.jetbrains.kotlin.gradle.dsl.JvmTarget').enumConstants
                    def release = { it.target.replaceFirst('^1[.]', '') as int }
                    def known = targets.findAll { release(it) <= level }
                    if (known) options.jvmTarget.set(known.max(release))
                }
            }
        }
    }
    gradle.projectsEvaluated {
        allprojects { p ->
            def containers = p.extensions.findByName('eclipse')?.classpath?.containers
            def jre = containers?.findAll { it.startsWith('org.eclipse.jdt.launching.JRE_CONTAINER') }
            if (jre) {
                containers.removeAll(jre)
                containers.add('org.eclipse.jdt.launching.JRE_CONTAINER/org.eclipse.jdt.internal.debug.ui.launcher.StandardVMType/' + (level <= 8 ? 'JavaSE-1.' : 'JavaSE-') + level + '/')
            }
        }
    }
}
"#;

/// `value` as a Groovy string literal that interpolates nothing.
fn groovy_string(value: &str) -> String {
    let escaped = value.replace('\\', "\\\\").replace('\'', "\\'").replace('\n', "\\n").replace('\r', "\\r");
    format!("'{escaped}'")
}

/// A Maven settings file whose one profile sets `properties`. Profiles in a
/// settings file win over the POM's own properties.
fn maven_settings_file(properties: &[(&str, String)]) -> String {
    let properties: String = properties
        .iter()
        .map(|(name, value)| format!("        <{name}>{value}</{name}>\n"))
        .collect();
    format!(
        "<!-- Written by FoxGarden from this project's settings. -->
<settings>
  <profiles>
    <profile>
      <id>foxgarden</id>
      <activation><activeByDefault>true</activeByDefault></activation>
      <properties>
{properties}      </properties>
    </profile>
  </profiles>
  <activeProfiles><activeProfile>foxgarden</activeProfile></activeProfiles>
</settings>
"
    )
}

/// The release the JDK at `home` says it is, from its `release` file: no
/// process to start, unlike `java -version`.
pub(crate) fn jdk_major(home: &Path) -> Option<u32> {
    std::fs::read_to_string(home.join("release"))
        .ok()?
        .lines()
        .find_map(|line| line.strip_prefix("JAVA_VERSION="))
        .and_then(parse_release_token)
}

pub(crate) fn cache_dir() -> PathBuf {
    directories::ProjectDirs::from("", "", "foxgarden")
        .map(|dirs| dirs.cache_dir().to_path_buf())
        .unwrap_or_else(|| std::env::temp_dir().join("foxgarden"))
        .join("java-settings")
}

/// The folder for what is kept of the project at `project_root`, by `kind`.
pub(crate) fn project_cache_dir(kind: &str, project_root: &Path) -> PathBuf {
    cache_dir().join(kind).join(format!("{:016x}", hash(project_root)))
}

/// A file holding `content`, for a program that takes it by its path.
pub(crate) fn file_of_ours(extension: &str, content: &str) -> PathBuf {
    cached_file(&cache_dir(), extension, content.as_bytes())
}

/// A file in `dir` holding `content`, named after it, so that a command still
/// to run keeps reading what it was given after the settings change. Written
/// through a rename: no reader sees half of it. A failed write still returns
/// the path (see `gradle_init_script_args`).
fn cached_file(dir: &Path, extension: &str, content: &[u8]) -> PathBuf {
    let path = dir.join(format!("{:016x}.{extension}", hash(content)));
    if std::fs::read(&path).is_ok_and(|existing| existing == content) {
        return path;
    }
    let staging = dir.join(format!("{:016x}.{}.tmp", hash(content), std::process::id()));
    let written = std::fs::create_dir_all(dir)
        .and_then(|()| std::fs::write(&staging, content))
        .and_then(|()| std::fs::rename(&staging, &path));
    if written.is_err() {
        let _ = std::fs::remove_file(&staging);
    }
    path
}

fn hash<T: Hash + ?Sized>(value: &T) -> u64 {
    let mut hasher = DefaultHasher::new();
    value.hash(&mut hasher);
    hasher.finish()
}

#[cfg(test)]
#[path = "java_settings_test.rs"]
mod java_settings_test;
