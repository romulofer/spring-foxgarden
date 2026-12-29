//! Renaming a class, an interface or any other type declared outside of others,
//! in all Java and Kotlin files of a project: what refers to it, its file, the
//! configuration that names it in full, and the variables named after it.
//!
//! What a name means is told by the file's package and imports. One declared in
//! another type is left to the language server.

mod names;
mod references;
mod scopes;
mod source;
mod texts;
mod variables;

use std::path::{Path, PathBuf};

use fg_extension::{FileEdits, ProjectSource, SaveEdit, TypeRename, TypeRenameError, TypeRenameRequest};

use references::Target;
use source::Source;

use crate::snippets::keywords;
use crate::{JAVA, KOTLIN};

/// `None` where no type of the project is named there.
pub fn rename_type(request: TypeRenameRequest) -> Option<Result<TypeRename, TypeRenameError>> {
    let sources = source::parsed(request.files);
    let at = sources.iter().find(|source| source.index == request.file)?;
    let (package, old) = named_type(at, request.byte, &sources)?;
    let declaring: Vec<&Source> = sources.iter().filter(|source| source.declares(&package, &old)).collect();
    if declaring.is_empty() {
        return None;
    }
    let new = request.new_name;
    if !is_name(new) || new == old {
        return Some(Err(TypeRenameError::NotAName));
    }
    if sources.iter().any(|source| source.declares(&package, new)) {
        return Some(Err(TypeRenameError::Exists));
    }
    Some(planned(request.files, &sources, &declaring, &package, &old, new))
}

fn planned(
    files: &[ProjectSource],
    sources: &[Source],
    declaring: &[&Source],
    package: &str,
    old: &str,
    new: &str,
) -> Result<TypeRename, TypeRenameError> {
    let mut targets = vec![Target::new(package, old, new, sources)];
    // What the build makes of the type, and the class of a Kotlin file's functions.
    let made = [(format!("{old}_"), format!("{new}_")), (format!("Q{old}"), format!("Q{new}"))];
    let facade = declaring.iter().any(|source| is_named(&files[source.index].path, old) && source.has_functions()).then(|| (format!("{old}Kt"), format!("{new}Kt")));
    for (old, new) in made.into_iter().chain(facade) {
        if !sources.iter().any(|source| source.declares(package, &old)) {
            targets.push(Target::new(package, &old, &new, sources));
        }
    }

    let mut edits: Vec<(usize, Vec<SaveEdit>)> = Vec::new();
    let mut referring: Vec<variables::Referring> = Vec::new();
    for source in sources {
        let found = references::of(source, &targets[0]);
        // In the type's package the new name would mean it, too.
        let is_taken = !found.is_empty() || (source.package == package && source.import_of(new).is_none());
        if is_taken && source.uses_type_named(new) {
            return Err(TypeRenameError::TakenIn(files[source.index].path.clone()));
        }
        let mut own: Vec<SaveEdit> = found.iter().map(|range| replaced(range.clone(), new)).collect();
        for target in &targets[1..] {
            let ranges = references::of(source, target);
            if target.old.starts_with('Q') {
                own.extend(references::metamodel_fields(source, &ranges, old, new));
            }
            own.extend(ranges.into_iter().map(|range| replaced(range, &target.new)));
        }
        own.extend(texts::in_source(source, &targets, declaring));
        edits.push((source.index, own));
        referring.push(variables::Referring { source, types: found });
    }
    for (index, file) in files.iter().enumerate().filter(|(_, file)| !is_parsed(file)) {
        edits.push((index, texts::qualified_names(&file.text, &targets)));
    }
    let (variables, kept) = variables::named_after(files, &referring, old, new);
    Ok(TypeRename { old_name: old.to_string(), edits: with_paths(files, edits), variables, kept, moved: moved(files, declaring, &targets[0]) })
}

fn is_parsed(file: &ProjectSource) -> bool {
    matches!(file.language_id, Some(JAVA | KOTLIN))
}

fn replaced(range: std::ops::Range<usize>, text: &str) -> SaveEdit {
    SaveEdit { start: range.start, end: range.end, text: text.to_string() }
}

/// `edits` by the files' paths, in order and each once: a string with code in it
/// is looked through twice.
fn with_paths(files: &[ProjectSource], edits: impl IntoIterator<Item = (usize, Vec<SaveEdit>)>) -> FileEdits {
    let in_order = |(index, mut edits): (usize, Vec<SaveEdit>)| {
        edits.sort_by_key(|edit| (edit.start, edit.end));
        edits.dedup();
        (files[index].path.clone(), edits)
    };
    edits.into_iter().filter(|(_, edits)| !edits.is_empty()).map(in_order).collect()
}

/// Whether the file at `path` is called `name`, without its extension.
fn is_named(path: &Path, name: &str) -> bool {
    path.file_stem().is_some_and(|stem| stem == name)
}

/// The files called as the type is, and the ones that name who provides it.
fn moved(files: &[ProjectSource], declaring: &[&Source], target: &Target) -> Vec<(PathBuf, PathBuf)> {
    let own = declaring.iter().map(|source| &files[source.index].path).filter(|path| is_named(path, &target.old)).map(|path| {
        let extension = path.extension().unwrap_or_default().to_string_lossy();
        (path.clone(), path.with_file_name(format!("{}.{extension}", target.new)))
    });
    let service = target.qualified(&target.old);
    let is_service = |path: &PathBuf| {
        path.file_name().is_some_and(|name| name == service.as_str()) && path.parent().is_some_and(|folder| folder.ends_with("META-INF/services"))
    };
    let services = files.iter().map(|file| &file.path).filter(|path| is_service(path));
    own.chain(services.map(|path| (path.clone(), path.with_file_name(target.qualified(&target.new))))).collect()
}

/// The package and the name of the type that the name at `byte` stands for.
fn named_type(at: &Source, byte: usize, sources: &[Source]) -> Option<(String, String)> {
    let node = at.name_at(byte)?;
    let name = at.text_of(node);
    if !references::may_be_a_type(at, node) {
        return None;
    }
    if let Some(package) = at.qualifier(node) {
        return Some((package, name.to_string()));
    }
    if at.is_alias(name) || at.declares_inside(name) {
        return None;
    }
    if let Some(path) = at.import_of(name) {
        return path.rsplit_once('.').map(|(package, name)| (package.to_string(), name.to_string()));
    }
    let packages = std::iter::once(at.package.as_str()).chain(at.whole_imports());
    let is_declared_in = |package: &&str| sources.iter().any(|source| source.declares(package, name));
    packages.into_iter().find(is_declared_in).map(|package| (package.to_string(), name.to_string()))
}

fn is_name(name: &str) -> bool {
    let is_plain = name.starts_with(|c: char| c.is_alphabetic() || c == '_') && name.chars().all(|c| c.is_alphanumeric() || c == '_');
    is_plain && ![JAVA, KOTLIN].into_iter().any(|language| keywords(language).iter().any(|word| word == name))
}

#[cfg(test)]
#[path = "type_rename_test.rs"]
mod type_rename_test;
