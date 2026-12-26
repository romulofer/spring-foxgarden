//! The targets a multiplatform module is built for, and the tasks Gradle makes
//! of each. Checked against Kotlin 2.4.0 with the Android plugins 8.13.2 and
//! 9.1.1.

use crate::script::{Call, calls};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Jvm,
    Android,
    Js,
    Native,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    pub name: String,
    pub kind: Kind,
    /// 0-based, in the code it was read from.
    line: usize,
    /// Whether it is in the module's own `kotlin { }`.
    is_in_kotlin_block: bool,
    /// What a JavaScript target runs in, as its tasks are called: `Node`.
    environments: Vec<&'static str>,
    /// What each task that runs its tests is called, if any does.
    test_task: Option<String>,
    /// The task that compiles its main code.
    pub compile_task: String,
}

/// The names of the native targets, up to the architecture.
pub const NATIVE_PREFIXES: [&str; 7] = ["ios", "macos", "tvos", "watchos", "linux", "mingw", "androidNative"];

/// What follows one of `NATIVE_PREFIXES` in a target's name. Build logic has
/// functions of its own that begin like one (`iosTargets()`).
const NATIVE_ARCHITECTURES: [&str; 8] = ["X64", "X86", "Arm64", "SimulatorArm64", "DeviceArm64", "Arm32", "Arm32Hfp", "ArmV7k"];

/// What a JavaScript target runs in: the function that says so, and the part of
/// the task's name. The order is that in which one is chosen to run some tests in:
/// a browser has to be installed.
const ENVIRONMENTS: [(&str, &str); 3] = [("nodejs", "Node"), ("d8", "D8"), ("browser", "Browser")];

impl Target {
    /// The task that runs all its tests. `None` where nothing can: a device's
    /// target has no such task, nor has an Android one with flavors a single one.
    pub fn test_task(&self) -> Option<&str> {
        self.test_task.as_deref()
    }

    /// The tasks its tests run in, each of which reports into a directory of its
    /// name. That of a JavaScript target only gathers those of its environments.
    pub fn reporting_tasks(&self) -> Vec<String> {
        if self.kind != Kind::Js {
            return self.test_task.iter().cloned().collect();
        }
        let all = ENVIRONMENTS.iter().map(|(_, task)| *task);
        all.filter(|task| self.environments.is_empty() || self.environments.contains(task))
            .map(|task| format!("{}{task}Test", self.name))
            .collect()
    }

    /// The task that runs some of its tests: one that takes `--tests`.
    pub fn filtered_test_task(&self) -> Option<String> {
        self.reporting_tasks().into_iter().next()
    }

    /// Whether it is a JavaScript one with a development server to run.
    pub fn has_browser(&self) -> bool {
        self.environments.contains(&"Browser")
    }
}

/// The targets `code` declares, in the order of their declarations: a build
/// file, or one with the build logic it uses.
pub fn targets(code: &str) -> Vec<Target> {
    let calls = calls(code);
    let is_called = |names: &[&str]| calls.iter().any(|call| names.contains(&call.function()));
    let has_flavors = is_called(&["productFlavors"]);
    let has_host_tests = is_called(&["withHostTest", "withHostTestBuilder"]);
    let mut found: Vec<Target> = Vec::new();
    // The target whose block a following `browser()` belongs to.
    let mut current: Option<usize> = None;
    for call in &calls {
        let word = call.function();
        if let Some((_, environment)) = ENVIRONMENTS.iter().find(|(function, _)| *function == word) {
            if let Some(target) = current.and_then(|index| found.get_mut(index)).filter(|target| target.kind == Kind::Js)
                && !target.environments.contains(environment)
            {
                target.environments.push(environment);
            }
            continue;
        }
        let Some(kind) = kind_of(call) else { continue };
        let default_name = if kind == Kind::Android { "android" } else { word };
        // `jvm("desktop")` renames the target, and with it its tasks.
        let is_name = |name: &&str| !name.is_empty() && name.chars().all(|c| c.is_alphanumeric() || c == '_');
        let name = call.argument.filter(is_name).unwrap_or(default_name);
        current = found.iter().position(|target| target.name == name);
        if current.is_some() {
            continue;
        }
        let test_task = match kind {
            Kind::Android if word == "androidTarget" => (!has_flavors).then(|| "testDebugUnitTest".to_string()),
            Kind::Android => has_host_tests.then(|| "testAndroidHostTest".to_string()),
            Kind::Native => runs_on_a_computer(word).then(|| format!("{name}Test")),
            Kind::Jvm | Kind::Js => Some(format!("{name}Test")),
        };
        let compile_task = match kind {
            Kind::Jvm => format!("{name}MainClasses"),
            Kind::Android if word == "androidTarget" => format!("compileDebugKotlin{}", capitalized(name)),
            Kind::Android => "compileAndroidMain".to_string(),
            Kind::Js | Kind::Native => format!("compileKotlin{}", capitalized(name)),
        };
        current = Some(found.len());
        found.push(Target {
            name: name.to_string(),
            kind,
            line: call.line,
            is_in_kotlin_block: is_in_kotlin_block(call),
            environments: Vec::new(),
            test_task,
            compile_task,
        });
    }
    found
}

/// The lines of `script`, a module's own build file, that stand for tests, each
/// with the task that runs them: a target's, and `kotlin { }` for all of them.
/// At most one for a line.
pub fn test_task_lines(script: &str) -> Vec<(usize, String)> {
    let targets: Vec<Target> = targets(script).into_iter().filter(|target| target.is_in_kotlin_block).collect();
    let block = calls(script).into_iter().find(|call| call.name == "kotlin" && call.within.is_empty() && call.argument.is_none());
    let all = block.filter(|_| !targets.is_empty()).map(|block| (block.line, "allTests".to_string()));
    let mut found: Vec<(usize, String)> = all.into_iter().collect();
    for target in targets {
        if let Some(task) = target.test_task
            && !found.iter().any(|(line, _)| *line == target.line)
        {
            found.push((target.line, task));
        }
    }
    found
}

/// `name` as it goes on in the name of a task: `IosArm64`.
pub fn capitalized(name: &str) -> String {
    let mut chars = name.chars();
    chars.next().map(|c| c.to_ascii_uppercase().to_string() + chars.as_str()).unwrap_or_default()
}

fn is_in_kotlin_block(call: &Call) -> bool {
    call.within == ["kotlin"] || call.within == ["kotlin", "targets"]
}

fn kind_of(call: &Call) -> Option<Kind> {
    match call.function() {
        "jvm" => Some(Kind::Jvm),
        "js" | "wasmJs" => Some(Kind::Js),
        "androidTarget" | "androidLibrary" => Some(Kind::Android),
        // Elsewhere it is the Android plugin's own block.
        "android" if is_in_kotlin_block(call) => Some(Kind::Android),
        word => native_architecture(word).map(|_| Kind::Native),
    }
}

/// The part of a native target's name after its system.
fn native_architecture(word: &str) -> Option<&str> {
    let architectures = NATIVE_PREFIXES.iter().filter_map(|prefix| word.strip_prefix(prefix));
    architectures.into_iter().find(|rest| NATIVE_ARCHITECTURES.contains(rest))
}

/// Whether the tests of the native target called `word` run on a computer, itself
/// or in a simulator. The others have no task for them.
fn runs_on_a_computer(word: &str) -> bool {
    let is_run = ["X64", "SimulatorArm64"].contains(&native_architecture(word).unwrap_or_default());
    word == "macosArm64" || (is_run && !word.starts_with("androidNative"))
}

#[cfg(test)]
#[path = "targets_test.rs"]
mod targets_test;
