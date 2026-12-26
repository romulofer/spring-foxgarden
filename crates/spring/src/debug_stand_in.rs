//! What java-debug needs to know to debug Kotlin. It sets a breakpoint by
//! parsing the file as Java, only to learn the class its line is in, and then
//! asks the JVM for the code of that line. So a Java file with the right class
//! on every line will do in place of a Kotlin one.

use std::path::Path;

use crate::declared_types::declared_types;
use crate::facade;
use crate::type_names::KOTLIN_TYPES;

/// Where java-debug looks for the file at `path` from a source folder: by its
/// name, or by that of a class of the file (`shop/Order`) for one with inlined
/// code, as the compiler writes that in place of the file's path.
pub fn source_names(language_id: &str, path: &Path, source: &str) -> Vec<String> {
    if language_id != crate::KOTLIN {
        return Vec::new();
    }
    let package = package_of(source);
    let folder = if package.is_empty() { String::new() } else { package.replace('.', "/") + "/" };
    let file = path.file_name().and_then(|name| name.to_str()).unwrap_or_default();
    let mut names = vec![format!("{folder}{file}")];
    for declared in declared_types(language_id, path, source) {
        let within = declared.qualified_name.strip_prefix(package).unwrap_or(&declared.qualified_name);
        names.push(format!("{folder}{}", within.trim_start_matches('.').replace('.', "$")));
    }
    if is_part_of_a_facade(source) {
        names.push(format!("{folder}{}", facade_of(path, source)));
    }
    names
}

/// The Java file to set the breakpoints of the Kotlin file at `path` in.
pub fn stand_in(language_id: &str, path: &Path, source: &str) -> Option<String> {
    if language_id != crate::KOTLIN {
        return None;
    }
    let mut parser = tree_sitter::Parser::new();
    parser.set_language(&crate::kotlin_grammar::LANGUAGE.into()).ok()?;
    let tree = parser.parse(source, None)?;
    let facade = facade_of(path, source);
    let mut classes: Vec<&str> = vec![&facade; source.lines().count().max(1)];
    let root = tree.root_node();
    for declared in root.children(&mut root.walk()).filter(|node| KOTLIN_TYPES.named.contains(&node.kind())) {
        let Some(name) = declared.child_by_field_name("name") else { continue };
        let last = declared.end_position().row.min(classes.len() - 1);
        classes[declared.start_position().row..=last].fill(source[name.byte_range()].trim_matches('`'));
    }
    let package = package_of(source);
    let mut text = if package.is_empty() { String::new() } else { format!("package {package}; ") };
    let mut open = "";
    for class in classes {
        if class != open {
            text += if open.is_empty() { "" } else { "}}" };
            text += &format!("class {class}{{void f(){{");
            open = class;
        }
        text += "f();\n";
    }
    Some(text + "}}\n")
}

/// The class with the code the file has outside of any type.
fn facade_of(path: &Path, source: &str) -> String {
    let name = facade::name_of(path, source);
    if is_part_of_a_facade(source) {
        // The named class only calls this one.
        return format!("{name}__{}", facade::name_of(path, ""));
    }
    name
}

/// Whether other files declare functions for the same class.
fn is_part_of_a_facade(source: &str) -> bool {
    let head = source.lines().take_while(|line| !line.starts_with("package ") && !line.starts_with("import "));
    head.filter(|line| line.starts_with("@file:")).any(|line| line.contains("JvmMultifileClass"))
}

fn package_of(source: &str) -> &str {
    let named = source.lines().find_map(|line| line.strip_prefix("package "));
    named.map_or("", |name| name.split([';', '/']).next().unwrap_or_default().trim())
}

/// What a variable of compiled Kotlin is shown as: those of an inlined function
/// (`element$iv$iv`) and the marks of one (`$i$f$map`) are the compiler's, and
/// `$this$toDto` is what `toDto` extends. `$limit` is what a lambda has of the
/// function around it. What `this` is in a lambda is `this@apply`, by the
/// function it is given to, where it was compiled into a function of its own
/// (`$this$apply`, in a lambda in that one `$this_apply`), else only
/// [`LAMBDAS_THIS`].
pub fn variable_name(language_id: &str, name: &str) -> Option<String> {
    if language_id != crate::KOTLIN {
        return None;
    }
    if name.starts_with("$i$") || name.ends_with("$iv") || matches!(name, "$completion" | "$continuation" | "$result") {
        return Some(String::new());
    }
    let made_from = name.strip_prefix('$')?;
    if made_from.starts_with("this$") && made_from.contains("_u24lambda_u24") {
        return Some(LAMBDAS_THIS.to_string());
    }
    match made_from.strip_prefix("this$").or_else(|| made_from.strip_prefix("this_")) {
        Some(function) => (!function.contains('$')).then(|| format!("this@{function}")),
        None => (!made_from.contains('$')).then(|| made_from.to_string()),
    }
}

/// What `this` is in a lambda compiled into the function around it.
pub(crate) const LAMBDAS_THIS: &str = "this@lambda";

#[cfg(test)]
#[path = "debug_stand_in_test.rs"]
mod debug_stand_in_test;
