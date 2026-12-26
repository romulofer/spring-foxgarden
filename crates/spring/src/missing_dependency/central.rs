//! The library of a class nobody here knows, from Maven Central: its search tells
//! which artifacts have the class, and each one's metadata its newest version. The
//! class's name is sent there, so only when the user asks for it.

use std::cmp::Reverse;
use std::path::Path;

use fg_extension::{FetchText, LibrarySearch, LocalizedText, ProjectFix};

use super::libraries::WIDELY_USED;
use super::{Build, Library, Tool, Usage, fix_adding, imported_name_at, is_in_package, is_test_source, library_providing, module_build_file};
use crate::{JAVA, KOTLIN};

/// Where the artifacts are.
const REPOSITORY: &str = "https://repo1.maven.org/maven2";
/// How many libraries are offered.
const MAX_OFFERED: usize = 5;
/// Parts of a package that say nothing about whose it is.
const COMMON_PARTS: &[&str] = &["apache", "app", "br", "com", "de", "dev", "github", "io", "me", "net", "org"];

/// The search for the library of the import at `byte`, or of the one that brings
/// in the name there. A name alone is not looked for: hundreds of artifacts have
/// a class called alike, and nothing tells which is meant.
pub(crate) fn search(language_id: &str, file: &Path, source: &str, byte: usize) -> Option<LibrarySearch> {
    if ![JAVA, KOTLIN].contains(&language_id) {
        return None;
    }
    let path = imported_name_at(source, byte)?;
    let is_known = library_providing(path).is_some() || ["java", "javafx", "jdk", "kotlin", "sun"].iter().any(|own| is_in_package(path, own));
    if is_known || is_of_the_project(path, source) {
        return None;
    }
    let name = match class_of(path) {
        Some(class) => class,
        // A function, which only the package tells.
        None => widely_used(path).map(|_| path)?,
    };
    file.parent().and_then(module_build_file)?;
    let simple_name = name.rsplit('.').next()?;
    Some(LibrarySearch {
        title: vec![
            LocalizedText::new("en-US", &format!("Search Maven Central for {simple_name}")),
            LocalizedText::new("pt-BR", &format!("Buscar {simple_name} no Maven Central")),
        ],
        name: name.to_string(),
        file: file.to_path_buf(),
    })
}

/// What adds each library `search` finds to the module of its file.
pub(crate) fn found(search: &LibrarySearch, fetch: &FetchText) -> Result<Vec<ProjectFix>, String> {
    // Another extension's: a web project may be in the folder of a Maven one.
    if !search.file.extension().is_some_and(|extension| ["java", "kt", "kts"].iter().any(|own| extension == *own)) {
        return Ok(Vec::new());
    }
    let read = || {
        let build_file = search.file.parent().and_then(module_build_file)?;
        let build = Build::around(&build_file, &std::fs::read_to_string(&build_file).ok()?)?;
        Some((build_file, build))
    };
    let Some((build_file, build)) = read() else { return Ok(Vec::new()) };
    let artifacts = match widely_used(&search.name) {
        Some(module) => vec![module.to_string()],
        None => ranked(&documents(&search.name, fetch)?, &search.name),
    };
    let managed = build.has_boot_versions().then(|| build.boot_version()).flatten().and_then(|version| {
        fetch(&format!("{REPOSITORY}/org/springframework/boot/spring-boot-dependencies/{version}/spring-boot-dependencies-{version}.pom")).ok()
    });
    let newest = |module: &str| {
        let (group, artifact) = module.split_once(':').unwrap_or_default();
        fetch(&format!("{REPOSITORY}/{}/{artifact}/maven-metadata.xml", group.replace('.', "/"))).map(|text| newest_version(&text))
    };
    let versions: Vec<Result<Option<String>, String>> = std::thread::scope(|scope| {
        let asked: Vec<_> = artifacts.iter().map(|module| scope.spawn(|| newest(module))).collect();
        asked.into_iter().map(|asked| asked.join().unwrap_or_else(|_| Err(String::new()))).collect()
    });
    if let Some(Err(error)) = versions.first().filter(|_| versions.iter().all(Result::is_err)) {
        return Err(error.clone());
    }
    let usage = if is_test_source(&search.file) { Usage::Test } else { Usage::Compile };
    let fixes = artifacts.iter().zip(versions).filter_map(|(module, version)| {
        let (group, artifact) = module.split_once(':')?;
        // Gradle finds the one for the JVM by itself.
        let artifact = artifact.strip_suffix("-jvm").filter(|_| build.tool == Tool::Gradle).unwrap_or(artifact);
        let version = version.ok()??;
        let is_managed = managed.as_deref().is_some_and(|pom| manages(pom, group, artifact));
        let library = Library { packages: &[], group, artifact, usage, version: (!is_managed).then_some(version.as_str()) };
        let artifact = build.artifact_to_add(&library)?;
        let mut fix = fix_adding(&build, &build_file, &library, artifact, &search.file, None)?;
        // Which of them it is, when several are called alike.
        for title in &mut fix.title {
            title.text = title.text.replacen(artifact, &format!("{group}:{artifact}"), 1);
        }
        Some(fix)
    });
    Ok(fixes.collect())
}

/// The class of `path`, without what is imported of it.
fn class_of(path: &str) -> Option<&str> {
    let is_type = |part: &str| part.starts_with(char::is_uppercase);
    let mut end = 0;
    for part in path.split('.') {
        end += part.len();
        if is_type(part) {
            return Some(&path[..end]);
        }
        end += 1;
    }
    None
}

/// Whether `path` is in the packages of whoever wrote the file.
fn is_of_the_project(path: &str, source: &str) -> bool {
    let package = source.lines().find_map(|line| line.trim().strip_prefix("package "));
    let Some(package) = package.map(|package| package.trim_end_matches(';').trim()) else { return false };
    let parts: Vec<&str> = package.split('.').collect();
    // `io.github.someone`: the account is the third part.
    let count = if parts.get(1).is_some_and(|part| ["github", "gitlab"].contains(part)) { 3 } else { 2 };
    is_in_package(path, &parts[..count.min(parts.len())].join("."))
}

fn widely_used(path: &str) -> Option<&'static str> {
    let of_it = WIDELY_USED.iter().filter(|(package, _)| is_in_package(path, package));
    of_it.max_by_key(|(package, _)| package.len()).map(|(_, module)| *module)
}

/// Ask for the artifacts that have `class` and whose group, or whose name, begins
/// like its package. Without that, the first hundreds are those with a copy of it.
fn search_urls(class: &str) -> Vec<String> {
    let package: Vec<&str> = class.split('.').collect();
    let package = &package[..package.len() - 1];
    let group = package[..package.len().min(2)].join(".");
    let own = package.iter().find(|part| !COMMON_PARTS.contains(part)).copied().unwrap_or_default();
    let own = own.trim_end_matches(|c: char| c.is_ascii_digit());
    let begins = [("g", group.as_str()), ("a", own)].into_iter().filter(|(_, word)| !word.is_empty());
    let url = |(field, word)| format!("https://search.maven.org/solrsearch/select?q=fc:{class}%20AND%20{field}:{word}*&rows=200&wt=json");
    begins.map(url).collect()
}

/// `group:artifact` of what the searches for `class` answer, once for each
/// version. The server often takes too long over one of them: the others' answers
/// count then.
fn documents(class: &str, fetch: &FetchText) -> Result<Vec<String>, String> {
    let ask = |url: String| {
        let reply: serde_json::Value = serde_json::from_str(&fetch(&url)?).map_err(|err| err.to_string())?;
        let documents = reply["response"]["docs"].as_array().ok_or("not an answer of the search")?;
        let module = |document: &serde_json::Value| Some(format!("{}:{}", document["g"].as_str()?, document["a"].as_str()?));
        Ok(documents.iter().filter_map(module).collect::<Vec<_>>())
    };
    let answers: Vec<Result<Vec<String>, String>> = std::thread::scope(|scope| {
        let asked: Vec<_> = search_urls(class).into_iter().map(|url| scope.spawn(move || ask(url))).collect();
        asked.into_iter().map(|asked| asked.join().unwrap_or_else(|_| Err(String::new()))).collect()
    });
    if let Some(Err(error)) = answers.first().filter(|_| answers.iter().all(Result::is_err)) {
        return Err(error.clone());
    }
    Ok(answers.into_iter().flatten().flatten().collect())
}

/// The artifacts among `found`, those that look most like the library `class` was
/// written in first.
fn ranked(found: &[String], class: &str) -> Vec<String> {
    let mut seen: Vec<(&str, usize)> = Vec::new();
    for module in found {
        match seen.iter_mut().find(|(own, _)| own == module) {
            Some((_, count)) => *count += 1,
            None => seen.push((module, 1)),
        }
    }
    let package: Vec<&str> = class.split('.').take_while(|part| !part.starts_with(char::is_uppercase)).collect();
    let words: Vec<&str> = package.iter().copied().filter(|part| !COMMON_PARTS.contains(part)).collect();
    seen.sort_by_key(|(module, versions)| {
        let (group, artifact) = module.split_once(':').unwrap_or_default();
        let named = words.iter().filter(|word| module.contains(**word)).count();
        let is_told = |part: &str| words.contains(&part) || group.split('.').any(|own| own == part);
        let beyond = artifact.split(['-', '_', '.']).filter(|part| !is_told(part)).count();
        let shared = group.split('.').zip(&package).take_while(|(own, part)| own == *part).count();
        (Reverse(named), beyond, Reverse(shared), Reverse(*versions), artifact.len())
    });
    seen.into_iter().map(|(module, _)| module.to_string()).take(MAX_OFFERED).collect()
}

/// The newest version in a `maven-metadata.xml`, a finished one if there is any.
fn newest_version(metadata: &str) -> Option<String> {
    let inside = |tag: &str| {
        let (open, close) = (format!("<{tag}>"), format!("</{tag}>"));
        let found: Vec<&str> = metadata.split(&open).skip(1).filter_map(|rest| rest.split_once(&close)).map(|(text, _)| text.trim()).collect();
        found
    };
    let is_finished = |version: &&str| {
        let version = version.to_ascii_lowercase();
        let mut parts = version.split(['-', '.', '+']);
        !parts.any(|part| {
            let is_milestone = part.strip_prefix('m').is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_digit()));
            is_milestone || ["alpha", "beta", "rc", "cr", "snapshot", "dev", "ea", "eap", "pre", "compat"].iter().any(|sign| {
                part.strip_prefix(sign).is_some_and(|rest| rest.chars().all(|c| c.is_ascii_digit()))
            })
        })
    };
    let release = inside("release").into_iter().next();
    let versions = inside("version");
    let newest = release.filter(is_finished).or_else(|| versions.iter().rev().copied().find(is_finished));
    newest.or(release).or(versions.last().copied()).map(str::to_string)
}

/// Whether `pom`, Spring Boot's list of versions, decides that of
/// `group:artifact`: by itself, or by a list of the library's own it takes in.
fn manages(pom: &str, group: &str, artifact: &str) -> bool {
    pom.split("<dependency>").skip(1).any(|dependency| {
        let inside = |tag: &str| dependency.split_once(&format!("<{tag}>"))?.1.split_once('<').map(|(text, _)| text.trim());
        let (Some(own_group), Some(own)) = (inside("groupId"), inside("artifactId")) else { return false };
        let is_list_of_it = own.ends_with("-bom") && (own_group == group || is_in_package(group, own_group));
        is_list_of_it || (own_group == group && own == artifact)
    })
}

#[cfg(test)]
#[path = "central_test.rs"]
mod central_test;
