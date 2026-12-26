//! The types that a build makes, annotation processors' above all: found by what
//! the last one left, as sources or compiled.

use std::path::Path;

/// Where Maven and Gradle put what they make, in a module's folder. `*` stands
/// for each folder there is.
const COMPILED: &[&str] = &["target/classes", "target/test-classes", "build/classes/*/*", "build/tmp/kapt3/classes/*"];
const SOURCES: &[&str] = &[
    "target/generated-sources/*",
    "target/generated-test-sources/*",
    "build/generated/sources/*/*/*",
    "build/generated/ksp/*/*",
    "build/generated/ksp/*/*/*",
    "build/generated/source/*/*",
];

/// `Extension::is_made_by_the_build`: the module is the folder that has the
/// `src` the file is in.
pub fn is_made_by_the_build(file: &Path, qualified_name: &str) -> bool {
    let Some(module) = file.ancestors().filter(|folder| folder.ends_with("src")).filter_map(Path::parent).last() else { return false };
    let path = qualified_name.replace('.', "/");
    let has = |places: &[&str], extensions: &[&str]| {
        places.iter().any(|place| any_folder(module, place, &|folder| extensions.iter().any(|extension| folder.join(format!("{path}.{extension}")).is_file())))
    };
    has(COMPILED, &["class"]) || has(SOURCES, &["java", "kt"])
}

/// Whether `is_it` holds for one of the folders in `folder` that `place` stands
/// for.
fn any_folder(folder: &Path, place: &str, is_it: &dyn Fn(&Path) -> bool) -> bool {
    let Some((before, after)) = place.split_once('*') else { return is_it(&folder.join(place)) };
    let Ok(entries) = std::fs::read_dir(folder.join(before)) else { return false };
    let after = after.trim_start_matches('/');
    entries.flatten().any(|entry| if after.is_empty() { is_it(&entry.path()) } else { any_folder(&entry.path(), after, is_it) })
}

#[cfg(test)]
#[path = "generated_types_test.rs"]
mod generated_types_test;
