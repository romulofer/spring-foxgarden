//! Adding the dependency an unresolved `import` comes from to the module's
//! `pom.xml` or Gradle build file: `import lombok.Data;` in a project without
//! Lombok. Also for a well-known name used without any import (`@Data`
//! alone, a test's `assertThat(...)`), which the fix then imports too. A
//! static method of a test library that is there already is only imported.
//!
//! Only libraries whose coordinates are certain are known here (`LIBRARIES`):
//! Lombok, and the Spring Boot starters where Spring Boot manages the
//! versions. The build file is edited as text, so its comments and layout
//! stay as they are.

use std::ops::Range;
use std::path::{Path, PathBuf};

use fg_extension::{LocalizedText, ProjectFix};
use quick_xml::Reader;
use quick_xml::events::Event;

use crate::maven::parse_pom;
use crate::java_settings::JavaSettings;
use crate::{JAVA, KOTLIN, annotations, java_release, lombok};

const GRADLE_FILES: [&str; 2] = ["build.gradle", "build.gradle.kts"];

/// Written where nothing manages Lombok's version for the project.
const LOMBOK_VERSION: &str = "1.18.48";

/// The first release whose `javac` runs a processor found on the classpath
/// only when told to.
pub(crate) const PROCESSING_OFF_BY_DEFAULT: u32 = 23;

/// How a dependency is used, which decides its Maven scope and its Gradle
/// configuration.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Usage {
    Compile,
    Test,
    /// Runs inside the compiler and is not needed afterwards.
    AnnotationProcessor,
}

pub(crate) struct Library {
    /// The packages it provides, their subpackages included.
    packages: &'static [&'static str],
    group: &'static str,
    pub artifact: &'static str,
    usage: Usage,
    /// Written when nothing manages the version. `None`: offered only where
    /// Spring Boot does.
    version: Option<&'static str>,
}

const BOOT: &str = "org.springframework.boot";

/// `spring-boot-starter-web`'s name from Spring Boot 4 on.
const WEB_STARTER_BOOT_4: &str = "spring-boot-starter-webmvc";

const TEST_STARTER: &str = "spring-boot-starter-test";

pub(crate) const LOMBOK: Library = Library {
    packages: &["lombok"],
    group: "org.projectlombok",
    artifact: "lombok",
    usage: Usage::AnnotationProcessor,
    version: Some(LOMBOK_VERSION),
};

const LIBRARIES: &[Library] = &[
    LOMBOK,
    starter(&["org.springframework.web", "org.springframework.http"], "spring-boot-starter-web", Usage::Compile),
    starter(&["org.springframework.web.reactive"], "spring-boot-starter-webflux", Usage::Compile),
    starter(&["jakarta.persistence", "org.springframework.data.jpa"], "spring-boot-starter-data-jpa", Usage::Compile),
    starter(&["jakarta.validation"], "spring-boot-starter-validation", Usage::Compile),
    starter(&["org.springframework.security"], "spring-boot-starter-security", Usage::Compile),
    starter(&["org.springframework.boot.actuate"], "spring-boot-starter-actuator", Usage::Compile),
    starter(
        &[
            "org.junit.jupiter",
            "org.assertj",
            "org.hamcrest",
            "org.mockito",
            "org.springframework.test",
            "org.springframework.boot.test",
        ],
        TEST_STARTER,
        Usage::Test,
    ),
    Library {
        packages: &["org.springframework.security.test"],
        group: "org.springframework.security",
        artifact: "spring-security-test",
        usage: Usage::Test,
        version: None,
    },
];

/// The artifacts the test starter's packages come from, for a module that
/// declares one by itself. The language server does not tell: jdt.ls has no
/// quick fix for a static method's import.
const TEST_LIBRARIES: &[(&str, &[&str])] = &[
    ("org.junit.jupiter", &["junit-jupiter", "junit-jupiter-api"]),
    ("org.assertj", &["assertj-core"]),
    ("org.hamcrest", &["hamcrest", "hamcrest-library"]),
    ("org.mockito", &["mockito-core", "mockito-junit-jupiter"]),
];

const fn starter(packages: &'static [&'static str], artifact: &'static str, usage: Usage) -> Library {
    Library {
        packages,
        group: BOOT,
        artifact,
        usage,
        version: None,
    }
}

/// Annotations recognized without an import. Lombok's are listed in `lombok`
/// and Spring's own in `annotations`.
const ANNOTATIONS: &[&str] = &[
    "jakarta.persistence.Embeddable",
    "jakarta.persistence.Entity",
    "jakarta.persistence.GeneratedValue",
    "jakarta.persistence.JoinColumn",
    "jakarta.persistence.JoinTable",
    "jakarta.persistence.ManyToMany",
    "jakarta.persistence.ManyToOne",
    "jakarta.persistence.MappedSuperclass",
    "jakarta.persistence.OneToMany",
    "jakarta.persistence.OneToOne",
    "jakarta.validation.Valid",
    "jakarta.validation.constraints.DecimalMax",
    "jakarta.validation.constraints.DecimalMin",
    "jakarta.validation.constraints.Digits",
    "jakarta.validation.constraints.Email",
    "jakarta.validation.constraints.Future",
    "jakarta.validation.constraints.FutureOrPresent",
    "jakarta.validation.constraints.Max",
    "jakarta.validation.constraints.Min",
    "jakarta.validation.constraints.NotBlank",
    "jakarta.validation.constraints.NotEmpty",
    "jakarta.validation.constraints.NotNull",
    "jakarta.validation.constraints.Past",
    "jakarta.validation.constraints.PastOrPresent",
    "jakarta.validation.constraints.Pattern",
    "jakarta.validation.constraints.Positive",
    "jakarta.validation.constraints.PositiveOrZero",
    "jakarta.validation.constraints.Size",
    "org.springframework.security.access.prepost.PostAuthorize",
    "org.springframework.security.access.prepost.PreAuthorize",
    "org.springframework.security.config.annotation.method.configuration.EnableMethodSecurity",
    "org.springframework.security.config.annotation.web.configuration.EnableWebSecurity",
    "org.springframework.security.test.context.support.WithMockUser",
    "org.junit.jupiter.api.AfterAll",
    "org.junit.jupiter.api.AfterEach",
    "org.junit.jupiter.api.BeforeAll",
    "org.junit.jupiter.api.BeforeEach",
    "org.junit.jupiter.api.Disabled",
    "org.junit.jupiter.api.DisplayName",
    "org.junit.jupiter.api.Nested",
    "org.junit.jupiter.api.Test",
    "org.junit.jupiter.api.extension.ExtendWith",
    "org.junit.jupiter.params.ParameterizedTest",
    "org.junit.jupiter.params.provider.CsvSource",
    "org.junit.jupiter.params.provider.ValueSource",
    "org.mockito.Captor",
    "org.mockito.InjectMocks",
    "org.mockito.Mock",
    "org.mockito.Spy",
    "org.springframework.boot.test.context.SpringBootTest",
    "org.springframework.test.context.ActiveProfiles",
    "org.springframework.test.context.TestPropertySource",
];

/// Annotations other libraries have one of the same name of (Spring Data's
/// `@Id`): the likeliest one, named in full in the fix's title, as
/// `lombok::SHARED_ANNOTATIONS` are. The editor lists an import the server
/// knows of before it.
const SHARED_ANNOTATIONS: &[&str] = &[
    "jakarta.persistence.Column",
    "jakarta.persistence.Id",
    "jakarta.persistence.Table",
    "jakarta.persistence.Version",
    "org.springframework.data.jpa.repository.Query",
];

/// Static methods recognized without an import, in Java: Kotlin has its own
/// `when`, `assertEquals` and Mockito functions. JUnit's and AssertJ's `fail`
/// is left out, and so are MockMvc's (`get`, `status`), whose names say too
/// little.
const STATIC_METHODS: &[&str] = &[
    "org.assertj.core.api.Assertions.assertThat",
    "org.assertj.core.api.Assertions.assertThatCode",
    "org.assertj.core.api.Assertions.assertThatExceptionOfType",
    "org.assertj.core.api.Assertions.assertThatNoException",
    "org.assertj.core.api.Assertions.assertThatThrownBy",
    "org.junit.jupiter.api.Assertions.assertAll",
    "org.junit.jupiter.api.Assertions.assertArrayEquals",
    "org.junit.jupiter.api.Assertions.assertDoesNotThrow",
    "org.junit.jupiter.api.Assertions.assertEquals",
    "org.junit.jupiter.api.Assertions.assertFalse",
    "org.junit.jupiter.api.Assertions.assertInstanceOf",
    "org.junit.jupiter.api.Assertions.assertIterableEquals",
    "org.junit.jupiter.api.Assertions.assertNotEquals",
    "org.junit.jupiter.api.Assertions.assertNotNull",
    "org.junit.jupiter.api.Assertions.assertNotSame",
    "org.junit.jupiter.api.Assertions.assertNull",
    "org.junit.jupiter.api.Assertions.assertSame",
    "org.junit.jupiter.api.Assertions.assertThrows",
    "org.junit.jupiter.api.Assertions.assertTimeout",
    "org.junit.jupiter.api.Assertions.assertTrue",
    "org.mockito.BDDMockito.given",
    "org.mockito.Mockito.doAnswer",
    "org.mockito.Mockito.doNothing",
    "org.mockito.Mockito.doReturn",
    "org.mockito.Mockito.doThrow",
    "org.mockito.Mockito.mock",
    "org.mockito.Mockito.never",
    "org.mockito.Mockito.spy",
    "org.mockito.Mockito.times",
    "org.mockito.Mockito.verify",
    "org.mockito.Mockito.verifyNoInteractions",
    "org.mockito.Mockito.verifyNoMoreInteractions",
    "org.mockito.Mockito.when",
];

/// More static methods, whose names say too little to add a library for, but
/// which a test that has the library is likely to mean.
const MORE_STATIC_METHODS: &[(&str, &[&str])] = &[
    ("org.assertj.core.api.Assertions", &["entry", "fail", "tuple", "within"]),
    (
        "org.junit.jupiter.api.Assertions",
        &["assertLinesMatch", "assertThrowsExactly", "assertTimeoutPreemptively", "fail"],
    ),
    ("org.junit.jupiter.api.Assumptions", &["assumeFalse", "assumeTrue", "assumingThat"]),
    ("org.junit.jupiter.api.DynamicTest", &["dynamicTest"]),
    (
        "org.mockito.ArgumentMatchers",
        &[
            "any", "anyBoolean", "anyCollection", "anyInt", "anyList", "anyLong", "anyMap", "anySet", "anyString",
            "argThat", "eq", "isNull", "notNull",
        ],
    ),
    ("org.mockito.BDDMockito", &["then", "willAnswer", "willDoNothing", "willReturn", "willThrow"]),
    (
        "org.mockito.Mockito",
        &[
            "atLeast", "atLeastOnce", "atMost", "clearInvocations", "doCallRealMethod", "inOrder", "mockStatic", "only",
            "reset", "timeout",
        ],
    ),
    (
        "org.springframework.test.web.servlet.request.MockMvcRequestBuilders",
        &["asyncDispatch", "delete", "get", "head", "multipart", "options", "patch", "post", "put"],
    ),
    (
        "org.springframework.test.web.servlet.result.MockMvcResultMatchers",
        &[
            "content", "cookie", "flash", "forwardedUrl", "handler", "header", "jsonPath", "model", "redirectedUrl",
            "redirectedUrlPattern", "request", "status", "view", "xpath",
        ],
    ),
    ("org.springframework.test.web.servlet.result.MockMvcResultHandlers", &["log", "print"]),
    (
        "org.springframework.security.test.web.servlet.request.SecurityMockMvcRequestPostProcessors",
        &["anonymous", "csrf", "httpBasic", "jwt", "user"],
    ),
    ("org.hamcrest.MatcherAssert", &["assertThat"]),
    (
        "org.hamcrest.Matchers",
        &[
            "allOf", "any", "anyOf", "closeTo", "contains", "containsInAnyOrder", "containsString", "empty", "endsWith",
            "equalTo", "everyItem", "greaterThan", "greaterThanOrEqualTo", "hasEntry", "hasItem", "hasItems", "hasKey",
            "hasProperty", "hasSize", "instanceOf", "is", "lessThan", "lessThanOrEqualTo", "matchesPattern", "not",
            "notNullValue", "nullValue", "startsWith",
        ],
    ),
];

/// Other types recognized without an import.
const TYPES: &[&str] = &[
    "org.springframework.data.jpa.repository.JpaRepository",
    "org.springframework.http.HttpStatus",
    "org.springframework.http.ResponseEntity",
    "org.springframework.security.config.annotation.web.builders.HttpSecurity",
    "org.springframework.security.web.SecurityFilterChain",
    "org.springframework.web.reactive.function.client.WebClient",
];

/// The first Spring Boot whose Jakarta EE packages are `jakarta.*`; they were
/// `javax.*` before.
const FIRST_JAKARTA_BOOT: u32 = 3;

/// The fix for the unresolved name at `byte` in `file`, when it comes from a
/// library the module does not declare, or the imports of the static methods
/// of that name in the test libraries it does.
pub fn fixes(language_id: &str, file: &Path, source: &str, byte: usize) -> Vec<ProjectFix> {
    if language_id != JAVA && language_id != KOTLIN {
        return Vec::new();
    }
    let imports = static_imports(language_id, file, source, byte);
    if !imports.is_empty() {
        return imports;
    }
    // Before any file is read: most errors are not about a library's name.
    let (path, import) = match imported_name_at(source, byte) {
        Some(path) => (path.to_string(), None),
        None => match well_known_name_at(language_id, source, byte) {
            Some(path) if imports_all_of_its_package(source, &path) => (path, None),
            Some(path) => (path.clone(), Some(path)),
            None => return Vec::new(),
        },
    };
    let Some(library) = library_providing(&path) else {
        return Vec::new();
    };
    // Kotlin code does not see what Lombok generates.
    if library.usage == Usage::AnnotationProcessor && language_id == KOTLIN {
        return Vec::new();
    }
    if library.usage == Usage::Test && !is_test_source(file) {
        return Vec::new();
    }
    let Some(build_file) = file.parent().and_then(module_build_file) else {
        return Vec::new();
    };
    let Ok(text) = std::fs::read_to_string(&build_file) else {
        return Vec::new();
    };
    let Some(build) = Build::around(&build_file, &text) else {
        return Vec::new();
    };
    if import.as_deref().is_some_and(|path| path.starts_with("jakarta."))
        && build.boot_major().is_none_or(|major| major < FIRST_JAKARTA_BOOT)
    {
        return Vec::new();
    }
    if build.declares_test_library_of(&path) {
        return Vec::new();
    }
    let Some(artifact) = build.artifact_to_add(library) else {
        return Vec::new();
    };
    let name = build_file.file_name().unwrap_or_default().to_string_lossy();
    let (mut english, mut portuguese) =
        (format!("Add {artifact} to {name}"), format!("Adicionar {artifact} ao {name}"));
    if let Some(path) = &import {
        let name = name_in_title(path);
        english.push_str(&format!(" and import {name}"));
        portuguese.push_str(&format!(" e importar {name}"));
    }
    vec![ProjectFix {
        id: library.artifact.to_string(),
        title: vec![LocalizedText::new("en-US", &english), LocalizedText::new("pt-BR", &portuguese)],
        file: Some(build_file),
        import,
    }]
}

/// The imports of the static methods called like the one at `byte`, of the
/// test libraries the module declares. jdt.ls has no quick fix for these.
fn static_imports(language_id: &str, file: &Path, source: &str, byte: usize) -> Vec<ProjectFix> {
    if language_id != JAVA || !is_test_source(file) || !is_unqualified_call(source, byte) {
        return Vec::new();
    }
    let Some(name) = name_at(source, byte) else {
        return Vec::new();
    };
    let more = MORE_STATIC_METHODS
        .iter()
        .filter(|(_, methods)| methods.contains(&name))
        .map(|(class, _)| format!("{class}.{name}"));
    let mut paths: Vec<String> = STATIC_METHODS
        .iter()
        .filter(|path| simple_name(path) == name)
        .map(|path| path.to_string())
        .chain(more)
        // `get` and the like mean MockMvc's only next to one.
        .filter(|path| !path.contains("MockMvc") || source.contains("MockMvc"))
        .collect();
    // An error on a name that is imported is about something else.
    let is_imported = |path: &String| {
        imports_all_of_its_package(source, path) || source.lines().filter_map(import_path).any(|import| import == path)
    };
    if paths.is_empty() || paths.iter().any(is_imported) {
        return Vec::new();
    }
    let Some(build) = file.parent().and_then(module_build_file).and_then(|build_file| {
        let text = std::fs::read_to_string(&build_file).ok()?;
        Build::around(&build_file, &text)
    }) else {
        return Vec::new();
    };
    paths.retain(|path| {
        let declared = library_providing(path).is_some_and(|library| build.declares(library.artifact) == Some(true));
        declared || build.declares_test_library_of(path)
    });
    let short = |path: &str| class_and_method(path).to_string();
    let titles: Vec<String> = paths
        .iter()
        .map(|path| {
            let is_shared = paths.iter().filter(|other| short(other) == short(path)).count() > 1;
            if is_shared { path.clone() } else { short(path) }
        })
        .collect();
    paths
        .into_iter()
        .zip(titles)
        .map(|(path, title)| ProjectFix {
            id: "static-import".to_string(),
            title: vec![
                LocalizedText::new("en-US", &format!("Import {title}")),
                LocalizedText::new("pt-BR", &format!("Importar {title}")),
            ],
            file: None,
            import: Some(path),
        })
        .collect()
}

/// `text`, the current text of `fix.file`, with the dependency added. `None`
/// when it already has it, or cannot be edited safely. Also for a fix that
/// names no file, which only imports: `text` is then no build file to touch.
pub fn apply(fix: &ProjectFix, text: &str) -> Option<String> {
    let module = fix.file.as_deref()?.parent()?;
    apply_with(fix, text, JavaSettings::load_for_maven_module(module).compiler_major())
}

/// `apply`, where the build runs on a JDK of release `compiler`.
fn apply_with(fix: &ProjectFix, text: &str, compiler: Option<u32>) -> Option<String> {
    let file = fix.file.as_deref()?;
    let library = LIBRARIES.iter().find(|library| library.artifact == fix.id)?;
    let build = Build::around(file, text)?;
    let artifact = build.artifact_to_add(library)?;
    match build.tool {
        Tool::Maven => add_to_pom(text, library, artifact, &build, compiler),
        Tool::Gradle => add_to_gradle(text, library, artifact, &build, file.extension().is_some_and(|e| e == "kts")),
    }
}

/// The dotted path of the import the name at `byte` stands for: the one on
/// its own line, or the one that brings in the name used there.
fn imported_name_at(source: &str, byte: usize) -> Option<&str> {
    let before = source.get(..byte)?;
    let line_start = before.rfind('\n').map_or(0, |at| at + 1);
    let line = source[line_start..].lines().next()?;
    if let Some(path) = import_path(line) {
        return Some(path);
    }
    let name = name_at(source, byte)?;
    source.lines().filter_map(import_path).find(|path| simple_name(path) == name)
}

/// The name starting at `byte`, or right after an `@` there: jdt.ls's range
/// for an annotation starts at its `@`.
fn name_at(source: &str, byte: usize) -> Option<&str> {
    let rest = source.get(byte..)?.trim_start_matches('@');
    let end = rest.find(|c: char| !c.is_alphanumeric() && c != '_').unwrap_or(rest.len());
    (end > 0).then(|| &rest[..end])
}

/// The qualified name of the well-known annotation, type or static method
/// used at `byte`.
fn well_known_name_at(language_id: &str, source: &str, byte: usize) -> Option<String> {
    let name = name_at(source, byte)?;
    let named = |paths: &[&str]| paths.iter().find(|path| simple_name(path) == name).map(|path| path.to_string());
    let before = source.get(..byte)?;
    // Kotlin's `@field:NotNull`.
    let before = before.strip_suffix(':').map_or(before, |before| before.trim_end_matches(char::is_alphanumeric));
    if source[byte..].starts_with('@') || before.ends_with('@') {
        return named(lombok::ANNOTATIONS)
            .filter(|path| path != lombok::VALUE || lombok::is_value(source, byte))
            .or_else(|| named(ANNOTATIONS))
            .or_else(|| named(SHARED_ANNOTATIONS))
            .or_else(|| annotations::spring_annotation(name).map(str::to_string));
    }
    // Not a member, nor the end of a qualified name.
    if before.trim_end().ends_with('.') {
        return None;
    }
    named(TYPES).or_else(|| named(STATIC_METHODS).filter(|_| language_id == JAVA && is_unqualified_call(source, byte)))
}

/// Whether a method is called at `byte` by its name alone.
fn is_unqualified_call(source: &str, byte: usize) -> bool {
    let (Some(before), Some(name)) = (source.get(..byte), name_at(source, byte)) else {
        return false;
    };
    let is_name = source[byte..].starts_with(name) && !before.trim_end().ends_with('.');
    is_name && source[byte + name.len()..].trim_start().starts_with('(')
}

/// How the fix's title names what it imports: in full where the simple name
/// does not say which one, and a static method with its class.
fn name_in_title(path: &str) -> &str {
    if SHARED_ANNOTATIONS.contains(&path) || lombok::SHARED_ANNOTATIONS.contains(&path) {
        return path;
    }
    if STATIC_METHODS.contains(&path) { class_and_method(path) } else { simple_name(path) }
}

/// `Assertions.fail` of `org.junit.jupiter.api.Assertions.fail`.
fn class_and_method(path: &str) -> &str {
    let class = path.rsplit_once('.').map_or(path, |(class, _)| class);
    &path[class.len() - simple_name(class).len()..]
}

pub(crate) fn simple_name(path: &str) -> &str {
    path.rsplit('.').next().unwrap_or(path)
}

/// Whether `source` has the `import lombok.*` that covers `path`.
fn imports_all_of_its_package(source: &str, path: &str) -> bool {
    let package = path.strip_suffix(simple_name(path)).unwrap_or(path);
    source.lines().filter_map(import_path).any(|import| import.strip_suffix('*') == Some(package))
}

fn import_path(line: &str) -> Option<&str> {
    let path = line.trim_start().strip_prefix("import ")?.trim_start();
    let path = path.strip_prefix("static ").unwrap_or(path).trim_start();
    let end = path.find([';', ' ', '/']).unwrap_or(path.len());
    Some(path[..end].trim_end())
}

/// Whether `path` is in `package` or a subpackage of it.
fn is_in_package(path: &str, package: &str) -> bool {
    path.strip_prefix(package).is_some_and(|rest| rest.starts_with('.'))
}

/// The library with the longest package `path` is in.
fn library_providing(path: &str) -> Option<&'static Library> {
    LIBRARIES
        .iter()
        .filter_map(|library| {
            let longest = library.packages.iter().filter(|package| is_in_package(path, package)).map(|package| package.len()).max()?;
            Some((longest, library))
        })
        .max_by_key(|(length, _)| *length)
        .map(|(_, library)| library)
}

fn is_test_source(file: &Path) -> bool {
    let parts: Vec<_> = file.components().map(|part| part.as_os_str()).collect();
    parts.windows(2).any(|pair| pair[0] == "src" && pair[1] == "test")
}

/// The build file of the module `dir` is in: the nearest one up.
pub(crate) fn module_build_file(dir: &Path) -> Option<PathBuf> {
    dir.ancestors().find_map(build_file_in)
}

fn build_file_in(dir: &Path) -> Option<PathBuf> {
    ["pom.xml"]
        .iter()
        .chain(&GRADLE_FILES)
        .map(|name| dir.join(name))
        .find(|path| path.is_file())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Tool {
    Maven,
    Gradle,
}

/// A module's build file and those of the folders above it, which a
/// multi-module build shares dependencies and versions through.
pub(crate) struct Build {
    pub tool: Tool,
    /// The module's own first.
    pub texts: Vec<String>,
    pub dirs: Vec<PathBuf>,
}

impl Build {
    /// `None` for a build file this module has no safe edit for.
    pub fn around(build_file: &Path, text: &str) -> Option<Self> {
        let tool = if build_file.file_name()? == "pom.xml" { Tool::Maven } else { Tool::Gradle };
        // A Kotlin Multiplatform module declares dependencies per source set.
        if tool == Tool::Gradle && text.contains("multiplatform") {
            return None;
        }
        let module = build_file.parent()?;
        let mut texts = vec![text.to_string()];
        let mut dirs = vec![module.to_path_buf()];
        for dir in module.ancestors().skip(1) {
            let same_tool = build_file_in(dir).filter(|path| path.ends_with("pom.xml") == (tool == Tool::Maven));
            let Some(text) = same_tool.and_then(|path| std::fs::read_to_string(path).ok()) else { break };
            texts.push(text);
            dirs.push(dir.to_path_buf());
        }
        Some(Self { tool, texts, dirs })
    }

    /// `library`'s artifact when the module lacks it and its version is
    /// known.
    fn artifact_to_add(&self, library: &Library) -> Option<&'static str> {
        let artifact = match self.boot_major() {
            Some(major) if major >= 4 && library.artifact == "spring-boot-starter-web" => WEB_STARTER_BOOT_4,
            _ => library.artifact,
        };
        if library.version.is_none() && !self.has_boot_versions() {
            return None;
        }
        (!self.declares(library.artifact)? && !self.declares(artifact)?).then_some(artifact)
    }

    /// Whether the module or one it inherits from declares `artifact`. `None`
    /// when a POM cannot be read.
    fn declares(&self, artifact: &str) -> Option<bool> {
        for at in 0..self.texts.len() {
            if self.declares_in(at, artifact)? {
                return Some(true);
            }
        }
        Some(false)
    }

    /// Whether the build file `at` declares `artifact`. `None` when it is a POM
    /// that cannot be read.
    pub fn declares_in(&self, at: usize, artifact: &str) -> Option<bool> {
        let text = &self.texts[at];
        Some(match self.tool {
            Tool::Maven => {
                let dependencies = parse_pom(text).ok()?.dependencies;
                dependencies.iter().any(|d| d.artifact_id == artifact || brings_in(&d.artifact_id, artifact))
            }
            // Also a version catalog's `libs.lombok` and Lombok's own
            // Gradle plugin.
            Tool::Gradle => {
                let code = without_comments(text);
                let mut words = code.split(|c: char| !c.is_alphanumeric() && c != '-');
                mentions(&code, artifact) || words.any(|word| brings_in(word, artifact))
            }
        })
    }

    /// Whether it declares by itself the library of the test starter's that
    /// `path` is in.
    fn declares_test_library_of(&self, path: &str) -> bool {
        TEST_LIBRARIES
            .iter()
            .filter(|(package, _)| is_in_package(path, package))
            .flat_map(|(_, artifacts)| *artifacts)
            .any(|artifact| self.declares(artifact) == Some(true))
    }

    /// Whether Spring Boot decides the versions of the libraries it knows.
    fn has_boot_versions(&self) -> bool {
        let signs: &[&str] = match self.tool {
            Tool::Maven => &["spring-boot-starter-parent", "spring-boot-dependencies"],
            Tool::Gradle => &["io.spring.dependency-management", "spring-boot-dependencies", "BOM_COORDINATES"],
        };
        self.texts.iter().any(|text| signs.iter().any(|sign| text.contains(sign)))
    }

    /// Spring Boot's major version, where a build file states it.
    fn boot_major(&self) -> Option<u32> {
        let signs: &[&str] = match self.tool {
            Tool::Maven => &["spring-boot-starter-parent", "spring-boot-dependencies"],
            Tool::Gradle => &["org.springframework.boot", "spring-boot-dependencies"],
        };
        self.texts.iter().find_map(|text| {
            signs.iter().find_map(|sign| {
                let rest = &text[text.find(sign)? + sign.len()..];
                let statement = match self.tool {
                    Tool::Maven => {
                        let version = &rest[rest.find("<version>")? + "<version>".len()..];
                        // Not the version of whatever comes after this element.
                        let closes = rest.find("</parent>").or_else(|| rest.find("</dependency>"))?;
                        (rest.len() - version.len() < closes).then_some(version)?
                    }
                    Tool::Gradle => rest.lines().next()?,
                };
                let digits = statement.trim_start_matches(|c: char| !c.is_ascii_digit() && c != '$');
                digits.split(|c: char| !c.is_ascii_digit()).next()?.parse().ok()
            })
        })
    }

    /// The version to write for `library`, if one has to be.
    fn version_to_write(&self, library: &Library) -> Option<&'static str> {
        let managed_here = self.tool == Tool::Maven
            && self.texts.iter().any(|text| text.contains(&format!("<artifactId>{}</artifactId>", library.artifact)));
        library.version.filter(|_| !self.has_boot_versions() && !managed_here)
    }

    /// The Java release the module is compiled for.
    fn release(&self) -> Option<u32> {
        let own = match self.tool {
            Tool::Maven => java_release::release_from_pom(&self.texts[0]).map(|(major, _)| major),
            Tool::Gradle => None,
        };
        own.or_else(|| self.dirs.iter().find_map(|dir| java_release::detect(dir)).map(|release| release.major))
    }
}

/// Whether `declared` is one of Spring Boot 4's test starters
/// (`spring-boot-starter-webmvc-test`), which all depend on the general one.
fn brings_in(declared: &str, artifact: &str) -> bool {
    artifact == TEST_STARTER && declared.starts_with("spring-boot-starter-") && declared.ends_with("-test")
}

/// Whether `text` names `artifact` as a whole: `spring-boot-starter-web` is
/// not in `spring-boot-starter-webflux`.
fn mentions(text: &str, artifact: &str) -> bool {
    text.match_indices(artifact)
        .any(|(at, _)| !text[at + artifact.len()..].starts_with(|c: char| c.is_alphanumeric() || c == '-'))
}

fn line_ending(text: &str) -> &'static str {
    if text.contains("\r\n") { "\r\n" } else { "\n" }
}

const COMPILER_PLUGIN: &str = "maven-compiler-plugin";

/// Where the elements an edit needs are in a POM, as byte offsets.
#[derive(Default)]
pub(crate) struct PomLayout {
    /// The project's own dependencies: not `<dependencyManagement>`'s, a
    /// plugin's or a profile's.
    dependencies_start: Option<usize>,
    dependencies_end: Option<usize>,
    /// Every `</annotationProcessorPaths>` of the project's own build.
    pub processor_paths_ends: Vec<usize>,
    build_start: Option<usize>,
    build_end: Option<usize>,
    /// `</plugins>` of the build itself, not of its `<pluginManagement>`.
    plugins_end: Option<usize>,
    compiler_plugin: Option<PluginLayout>,
    project_end: Option<usize>,
    /// `<proc>` or `<maven.compiler.proc>`: the project already says whether
    /// to run annotation processors.
    pub says_proc: bool,
}

/// Where one of the build's `<plugin>`s ends.
#[derive(Default)]
struct PluginLayout {
    end: usize,
    configuration_end: Option<usize>,
    /// It has a `<configuration/>`, with no end tag to write before.
    is_configuration_empty: bool,
}

pub(crate) fn pom_layout(xml: &str) -> Option<PomLayout> {
    let mut reader = Reader::from_str(xml);
    let mut path: Vec<String> = Vec::new();
    let mut layout = PomLayout::default();
    let mut plugin = PluginLayout::default();
    let (mut content_start, mut is_compiler) = (0, false);
    loop {
        let start = reader.buffer_position() as usize;
        let event = reader.read_event().ok()?;
        match event {
            Event::Eof => break,
            Event::Start(element) => {
                path.push(String::from_utf8_lossy(element.local_name().as_ref()).into_owned());
                content_start = reader.buffer_position() as usize;
                let names: Vec<&str> = path.iter().map(String::as_str).collect();
                match names.as_slice() {
                    ["project", "build"] => layout.build_start = Some(start),
                    ["project", "build", "plugins", "plugin"] => (plugin, is_compiler) = (PluginLayout::default(), false),
                    ["project", "dependencies"] => layout.dependencies_start = Some(start),
                    ["project", "build", .., "proc"] | ["project", "properties", "maven.compiler.proc"] => {
                        layout.says_proc = true;
                    }
                    _ => {}
                }
            }
            // Rare enough not to have an edit of its own.
            Event::Empty(element) if path == ["project"] && matches!(element.local_name().as_ref(), b"dependencies" | b"build") => {
                return None;
            }
            Event::Empty(element) if path == ["project", "build"] && element.local_name().as_ref() == b"plugins" => return None,
            Event::Empty(element) if path == ["project", "build", "plugins", "plugin"] => {
                plugin.is_configuration_empty |= element.local_name().as_ref() == b"configuration";
            }
            Event::End(_) => {
                let names: Vec<&str> = path.iter().map(String::as_str).collect();
                match names.as_slice() {
                    ["project"] => layout.project_end = Some(start),
                    ["project", "dependencies"] => layout.dependencies_end = Some(start),
                    ["project", "build"] => layout.build_end = Some(start),
                    ["project", "build", "plugins"] => layout.plugins_end = Some(start),
                    ["project", "build", "plugins", "plugin", "artifactId"] => {
                        is_compiler = xml[content_start..start].trim() == COMPILER_PLUGIN;
                    }
                    ["project", "build", "plugins", "plugin", "configuration"] => plugin.configuration_end = Some(start),
                    ["project", "build", "plugins", "plugin"] if is_compiler => {
                        plugin.end = start;
                        layout.compiler_plugin = Some(std::mem::take(&mut plugin));
                    }
                    ["project", "build", .., "annotationProcessorPaths"] => layout.processor_paths_ends.push(start),
                    _ => {}
                }
                path.pop();
            }
            _ => {}
        }
    }
    Some(layout)
}

/// One change to a build file: `text` in place of `range`.
pub(crate) struct Splice {
    range: Range<usize>,
    text: String,
}

/// `lines` as the last children of the element whose end tag starts at
/// `end`, each one level (`unit`) further in than that tag. A line's own
/// leading tabs are more levels.
pub(crate) fn insert_before_end_tag(text: &str, end: usize, unit: &str, lines: &[String]) -> Splice {
    let newline = line_ending(text);
    let line_start = text[..end].rfind('\n').map_or(0, |at| at + 1);
    let before = &text[line_start..end];
    let own_line = before.trim().is_empty();
    let indent: String = before.chars().take_while(|c| *c == ' ' || *c == '\t').collect();
    let mut inserted: String = lines
        .iter()
        .map(|line| {
            let content = line.trim_start_matches('\t');
            format!("{indent}{unit}{}{content}{newline}", unit.repeat(line.len() - content.len()))
        })
        .collect();
    // `<dependencies></dependencies>`: the end tag moves to a line of its own.
    if !own_line {
        inserted = format!("{newline}{inserted}{indent}");
    }
    let at = if own_line { line_start } else { end };
    Splice {
        range: at..at,
        text: inserted,
    }
}

fn add_to_pom(xml: &str, library: &Library, artifact: &str, build: &Build, compiler: Option<u32>) -> Option<String> {
    let layout = pom_layout(xml)?;
    let unit = pom_indent(xml);
    let version = build.version_to_write(library);

    let mut dependency = vec![
        "<dependency>".to_string(),
        format!("\t<groupId>{}</groupId>", library.group),
        format!("\t<artifactId>{artifact}</artifactId>"),
    ];
    dependency.extend(version.map(|version| format!("\t<version>{version}</version>")));
    match library.usage {
        Usage::Compile => {}
        Usage::Test => dependency.push("\t<scope>test</scope>".to_string()),
        Usage::AnnotationProcessor => dependency.push("\t<optional>true</optional>".to_string()),
    }
    dependency.push("</dependency>".to_string());

    // Several at one place end up in the reverse of the order listed here.
    let mut splices = vec![match layout.dependencies_end {
        Some(end) => insert_before_end_tag(xml, end, &unit, &dependency),
        None => new_element(xml, &layout, "dependencies", &dependency)?,
    }];

    if library.usage == Usage::AnnotationProcessor {
        if !layout.processor_paths_ends.is_empty() {
            // With this list present, `javac` looks for processors nowhere
            // else. The compiler plugin takes a managed version for a path
            // only from 3.12 on, so the one Spring Boot's parent sets as a
            // property is named.
            let from_boot_parent = build.texts.iter().any(|text| text.contains("spring-boot-starter-parent"));
            let version = version.or(from_boot_parent.then_some("${lombok.version}"));
            let path = processor_path(version);
            for end in layout.processor_paths_ends {
                splices.push(insert_before_end_tag(xml, end, &unit, &path));
            }
        } else if !layout.says_proc
            && [build.release(), compiler].into_iter().flatten().any(|release| release >= PROCESSING_OFF_BY_DEFAULT)
        {
            // First: a new `<build>` then comes after new `<dependencies>`.
            splices.splice(0..0, processing_turned_on(xml, &layout));
        }
    }
    Some(splice_all(xml, splices))
}

/// Lombok among the `<annotationProcessorPaths>`.
pub(crate) fn processor_path(version: Option<&str>) -> Vec<String> {
    let mut path = vec![
        "<path>".to_string(),
        format!("\t<groupId>{}</groupId>", LOMBOK.group),
        format!("\t<artifactId>{}</artifactId>", LOMBOK.artifact),
    ];
    path.extend(version.map(|version| format!("\t<version>{version}</version>")));
    path.push("</path>".to_string());
    path
}

/// What has `javac` run the processors on the classpath, in the compiler
/// plugin's own configuration: the property `maven.compiler.proc` says the same
/// only from version 3.13 of the plugin on, and Maven 3.9.3 still brings 3.11.
pub(crate) fn processing_turned_on(xml: &str, layout: &PomLayout) -> Option<Splice> {
    let mut lines = vec!["<proc>full</proc>".to_string()];
    let mut wrap = |element: &str, before: &[String]| {
        let inside = before.iter().chain(&lines).map(|line| format!("\t{line}"));
        lines = [format!("<{element}>")].into_iter().chain(inside).chain([format!("</{element}>")]).collect();
    };
    let end = match &layout.compiler_plugin {
        Some(plugin) if plugin.is_configuration_empty => return None,
        Some(plugin) => plugin.configuration_end.unwrap_or_else(|| {
            wrap("configuration", &[]);
            plugin.end
        }),
        None => {
            wrap("configuration", &[]);
            let name = [
                "<groupId>org.apache.maven.plugins</groupId>".to_string(),
                format!("<artifactId>{COMPILER_PLUGIN}</artifactId>"),
            ];
            wrap("plugin", &name);
            match (layout.plugins_end, layout.build_end) {
                (Some(end), _) => end,
                (None, Some(end)) => {
                    wrap("plugins", &[]);
                    end
                }
                (None, None) => {
                    wrap("plugins", &[]);
                    wrap("build", &[]);
                    layout.project_end?
                }
            }
        }
    };
    Some(insert_before_end_tag(xml, end, &pom_indent(xml), &lines))
}

/// An element the project does not have yet, with `children` in it: before its
/// dependencies or its build, else at its end.
fn new_element(xml: &str, layout: &PomLayout, name: &str, children: &[String]) -> Option<Splice> {
    let (unit, newline) = (pom_indent(xml), line_ending(xml));
    let next = layout.dependencies_start.or(layout.build_start);
    let children: String = children
        .iter()
        .map(|line| {
            let content = line.trim_start_matches('\t');
            format!("{}{content}{newline}", unit.repeat(2 + line.len() - content.len()))
        })
        .collect();
    let element = format!("<{name}>{newline}{children}{unit}</{name}>");
    let at = next.or(layout.project_end)?;
    Some(Splice {
        range: at..at,
        text: match next {
            Some(_) => format!("{element}{newline}{unit}"),
            None => format!("{unit}{element}{newline}"),
        },
    })
}

/// The POM's own indentation: what its first indented element starts with.
pub(crate) fn pom_indent(xml: &str) -> String {
    xml.lines()
        .skip_while(|line| !line.contains("<project"))
        .find_map(|line| {
            let content = line.trim_start_matches([' ', '\t']);
            let element = content.starts_with('<') && !content.starts_with("<project") && !content.starts_with("<!--");
            (element && content.len() < line.len()).then(|| line[..line.len() - content.len()].to_string())
        })
        .unwrap_or_else(|| "    ".to_string())
}

pub(crate) fn splice_all(text: &str, mut splices: Vec<Splice>) -> String {
    splices.sort_by_key(|splice| std::cmp::Reverse(splice.range.start));
    let mut out = text.to_string();
    for splice in splices {
        out.replace_range(splice.range, &splice.text);
    }
    out
}

fn add_to_gradle(text: &str, library: &Library, artifact: &str, build: &Build, kotlin_dsl: bool) -> Option<String> {
    let newline = line_ending(text);
    let mut coordinates = format!("{}:{artifact}", library.group);
    if let Some(version) = build.version_to_write(library) {
        coordinates.push_str(&format!(":{version}"));
    }
    let configurations: &[&str] = match library.usage {
        Usage::Compile => &["implementation"],
        Usage::Test => &["testImplementation"],
        Usage::AnnotationProcessor => &["compileOnly", "annotationProcessor"],
    };
    let lines: Vec<String> = configurations
        .iter()
        .map(|configuration| {
            if kotlin_dsl {
                format!("{configuration}(\"{coordinates}\")")
            } else {
                format!("{configuration} '{coordinates}'")
            }
        })
        .collect();

    // Same length as `text`, so its offsets are `text`'s too.
    let code = without_comments(text);
    if let Some(block) = dependencies_block(&code) {
        let unit = text[block.clone()]
            .lines()
            .skip(1)
            .find(|line| !line.trim().is_empty())
            .map(|line| line[..line.len() - line.trim_start().len()].to_string())
            .filter(|indent| !indent.is_empty())
            .unwrap_or_else(|| "    ".to_string());
        return Some(splice_all(text, vec![insert_before_end_tag(text, block.end, &unit, &lines)]));
    }
    let body: String = lines.iter().map(|line| format!("    {line}{newline}")).collect();
    let gap = if text.is_empty() || text.ends_with('\n') { "" } else { newline };
    Some(format!("{text}{gap}{newline}dependencies {{{newline}{body}}}{newline}"))
}

/// The inside of the script's top-level `dependencies { }`, up to its closing
/// brace; not `buildscript`'s, nor a `subprojects` one.
fn dependencies_block(code: &str) -> Option<Range<usize>> {
    let mut depth = 0usize;
    let mut open = None;
    let mut quote = None;
    let mut escaped = false;
    for (at, c) in code.char_indices() {
        if let Some(end) = quote {
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == end {
                quote = None;
            }
            continue;
        }
        match c {
            '"' | '\'' => quote = Some(c),
            '{' => {
                let before = code[..at].trim_end();
                let word = before.rfind(|c: char| !c.is_alphanumeric() && c != '_').map_or(0, |at| at + 1);
                if depth == 0 && &before[word..] == "dependencies" {
                    open = Some(at + 1);
                }
                depth += 1;
            }
            '}' => {
                depth = depth.checked_sub(1)?;
                if depth == 0
                    && let Some(open) = open
                {
                    return Some(open..at);
                }
            }
            _ => {}
        }
    }
    None
}

/// `text` with each comment's bytes replaced by spaces, line breaks kept.
pub(crate) fn without_comments(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.char_indices().peekable();
    let mut quote = None;
    let blank = |out: &mut String, c: char| match c {
        '\n' | '\r' => out.push(c),
        _ => out.extend(std::iter::repeat_n(' ', c.len_utf8())),
    };
    while let Some((_, c)) = chars.next() {
        if let Some(end) = quote {
            out.push(c);
            if c == '\\' {
                if let Some((_, escaped)) = chars.next() {
                    out.push(escaped);
                }
            } else if c == end {
                quote = None;
            }
            continue;
        }
        let next = chars.peek().map(|(_, next)| *next);
        match (c, next) {
            ('/', Some('/')) => {
                blank(&mut out, c);
                while let Some((_, c)) = chars.next_if(|(_, c)| *c != '\n') {
                    blank(&mut out, c);
                }
            }
            ('/', Some('*')) => {
                blank(&mut out, c);
                let mut previous = ' ';
                // The `*` that opens the comment does not also close it.
                if let Some((_, star)) = chars.next() {
                    blank(&mut out, star);
                }
                for (_, c) in chars.by_ref() {
                    blank(&mut out, c);
                    if previous == '*' && c == '/' {
                        break;
                    }
                    previous = c;
                }
            }
            _ => {
                if c == '"' || c == '\'' {
                    quote = Some(c);
                }
                out.push(c);
            }
        }
    }
    out
}

#[cfg(test)]
#[path = "missing_dependency_test.rs"]
mod missing_dependency_test;
