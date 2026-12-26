//! The tasks a build file declares.

use crate::script::calls;

/// The lines of `script`, a module's own build file, that declare a task of that
/// module, each with the task's name. Not those declared for other modules
/// (`subprojects { }`) or only when something else is configured.
pub fn declared_tasks(script: &str) -> Vec<(usize, String)> {
    let mut found: Vec<(usize, String)> = Vec::new();
    for call in calls(script) {
        let function = match call.within.as_slice() {
            [] => call.name.strip_prefix("tasks.").or(Some(call.name).filter(|name| *name == "task")),
            ["tasks"] => Some(call.name),
            _ => None,
        };
        let name = match function {
            Some("register" | "create" | "task") => call.argument,
            Some("registering" | "creating") => call.property,
            _ => None,
        };
        if let Some(name) = name.filter(|name| !name.contains(['$', ' ']))
            && !found.iter().any(|(line, _)| *line == call.line)
        {
            found.push((call.line, name.to_string()));
        }
    }
    found
}

#[cfg(test)]
#[path = "tasks_test.rs"]
mod tasks_test;
