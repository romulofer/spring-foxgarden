//! The build of a file's module: what it declares, and in which version.

use std::path::{Path, PathBuf};

use super::gradle_edit::without_comments;
use super::libraries::{Library, TEST_LIBRARIES, TEST_STARTER, WEB_STARTER_BOOT_4};
use super::{build_file_in, is_in_package};
use crate::java_release;
use crate::maven::parse_pom;

pub(super) const GRADLE_FILES: [&str; 2] = ["build.gradle", "build.gradle.kts"];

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
    pub(super) fn artifact_to_add(&self, library: &Library) -> Option<&'static str> {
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
    pub(super) fn declares(&self, artifact: &str) -> Option<bool> {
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
    pub(super) fn declares_test_library_of(&self, path: &str) -> bool {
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
    pub(super) fn boot_major(&self) -> Option<u32> {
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
    pub(super) fn version_to_write(&self, library: &Library) -> Option<&'static str> {
        let managed_here = self.tool == Tool::Maven
            && self.texts.iter().any(|text| text.contains(&format!("<artifactId>{}</artifactId>", library.artifact)));
        library.version.filter(|_| !self.has_boot_versions() && !managed_here)
    }

    /// The Java release the module is compiled for.
    pub(super) fn release(&self) -> Option<u32> {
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
pub(super) fn mentions(text: &str, artifact: &str) -> bool {
    text.match_indices(artifact)
        .any(|(at, _)| !text[at + artifact.len()..].starts_with(|c: char| c.is_alphanumeric() || c == '-'))
}
