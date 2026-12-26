//! What makes Lombok run in a build it did not run in. The compiler then finds
//! none of the members Lombok adds and says so of each, naming neither Lombok
//! nor the cause:
//!
//! - From JDK 23 on, `javac` runs a processor it finds on the classpath only
//!   when told to, whatever release it compiles for.
//! - With an `annotationProcessorPaths` list in the POM, only what it lists runs.
//! - Gradle runs only what `annotationProcessor` declares.

use std::path::Path;

use fg_extension::{BuildProblem, LocalizedText, ProblemSeverity, ProjectFix};

use crate::java_settings::JavaSettings;
use crate::maven::parse_pom;
use crate::missing_dependency::{
    Build, LOMBOK, PROCESSING_OFF_BY_DEFAULT, PomLayout, Tool, insert_before_end_tag, module_build_file, pom_indent,
    pom_layout, processing_turned_on, processor_path, splice_all, without_comments,
};

const FIX_ID: &str = "run-lombok";

/// Classes compiled before without it stay as they are until the project is built
/// anew.
///
/// Offered after a build of the project at `project_root` that failed with
/// `problems`. Empty when Lombok did run, or the user turned annotation
/// processing off in the project's settings.
pub fn fixes(project_root: &Path, problems: &[BuildProblem]) -> Vec<ProjectFix> {
    let settings = JavaSettings::load(project_root);
    fixes_for(problems, settings.annotation_processing, settings.compiler_major())
}

fn fixes_for(problems: &[BuildProblem], is_processing: Option<bool>, compiler: Option<u32>) -> Vec<ProjectFix> {
    if is_processing == Some(false) {
        return Vec::new();
    }
    let is_java = |problem: &&BuildProblem| {
        problem.severity == ProblemSeverity::Error && problem.path.extension().is_some_and(|extension| extension == "java")
    };
    // One module fails at a time.
    let fix = problems.iter().find(is_java).and_then(|problem| {
        let build_file = module_build_file(problem.path.parent()?)?;
        let build = Build::around(&build_file, &std::fs::read_to_string(&build_file).ok()?)?;
        if build.is_multiplatform() {
            return None;
        }
        let is_off = is_processing.is_none() && compiler.is_some_and(|major| major >= PROCESSING_OFF_BY_DEFAULT);
        let (at, cause) = cause(&build, is_off)?;
        let file = build.dirs[at].join(build_file.file_name()?);
        let name = file.file_name()?.to_string_lossy().into_owned();
        let (english, portuguese) = match cause {
            Cause::Off => (
                format!("Turn on annotation processing for Lombok in {name}"),
                format!("Ativar o processamento de anotações para o Lombok no {name}"),
            ),
            Cause::NotListed => (
                format!("Add lombok to the annotation processors in {name}"),
                format!("Adicionar lombok aos processadores de anotações do {name}"),
            ),
        };
        Some(ProjectFix {
            id: FIX_ID.to_string(),
            title: vec![LocalizedText::new("en-US", &english), LocalizedText::new("pt-BR", &portuguese)],
            file: Some(file),
            also: Vec::new(),
            import: None,
        })
    });
    fix.into_iter().collect()
}

/// `text`, the current text of `fix.file`, with Lombok made to run. `None` when
/// it already does, and for another fix.
pub fn apply(fix: &ProjectFix, text: &str) -> Option<String> {
    if fix.id != FIX_ID {
        return None;
    }
    let build = Build::around(fix.file.as_deref()?, text)?;
    if build.tool == Tool::Gradle {
        return with_processor_declared(text);
    }
    let layout = pom_layout(text)?;
    let unlisted = unlisted_lombok(text, &layout);
    if !unlisted.is_empty() {
        let path = processor_path(declared_version(&build).as_deref());
        let unit = pom_indent(text);
        let listed = unlisted.into_iter().map(|end| insert_before_end_tag(text, end, &unit, &path));
        return Some(splice_all(text, listed.collect()));
    }
    if layout.says_proc || !layout.processor_paths_ends.is_empty() {
        return None;
    }
    Some(splice_all(text, vec![processing_turned_on(text, &layout)?]))
}

#[derive(Debug, PartialEq, Eq)]
enum Cause {
    /// `javac` looks for no processor.
    Off,
    /// It looks for others.
    NotListed,
}

/// Why Lombok, which the module or one above it declares, does not run, and
/// which of the build files has to change. `None` when it runs.
fn cause(build: &Build, is_off: bool) -> Option<(usize, Cause)> {
    if build.tool == Tool::Gradle {
        // Its own Gradle plugin declares it.
        if build.texts.iter().any(|text| without_comments(text).contains("io.freefair.lombok")) {
            return None;
        }
        let at = build.texts.iter().position(|text| with_processor_declared(text).is_some())?;
        return Some((at, Cause::NotListed));
    }
    let declaring = (0..build.texts.len()).find(|at| build.declares_in(*at, LOMBOK.artifact) == Some(true))?;
    let layouts: Vec<_> = build.texts.iter().map(|text| pom_layout(text)).collect::<Option<_>>()?;
    if let Some(at) = layouts.iter().position(|layout| !layout.processor_paths_ends.is_empty()) {
        return (!unlisted_lombok(&build.texts[at], &layouts[at]).is_empty()).then_some((at, Cause::NotListed));
    }
    let is_told = |text: &String| text.contains("-proc:") || text.contains("<annotationProcessors>");
    let is_off = is_off && !layouts.iter().any(|layout| layout.says_proc) && !build.texts.iter().any(is_told);
    is_off.then_some((declaring, Cause::Off))
}

/// The ends of the lists of processors in the POM `xml` that leave Lombok out.
fn unlisted_lombok(xml: &str, layout: &PomLayout) -> Vec<usize> {
    let is_listed = |end: usize| {
        let start = xml[..end].rfind("<annotationProcessorPaths").unwrap_or(end);
        xml[start..end].contains(&format!("<artifactId>{}</artifactId>", LOMBOK.artifact))
    };
    layout.processor_paths_ends.iter().copied().filter(|end| !is_listed(*end)).collect()
}

/// The version Lombok is declared with, or the property Spring Boot's parent
/// has it in. The compiler plugin takes a managed one for a processor only from
/// 3.12 on.
fn declared_version(build: &Build) -> Option<String> {
    let declared = build.texts.iter().find_map(|text| {
        let dependencies = parse_pom(text).ok()?.dependencies;
        dependencies.into_iter().find(|dependency| dependency.artifact_id == LOMBOK.artifact)?.version
    });
    let from_boot_parent = || build.texts.iter().any(|text| text.contains("spring-boot-starter-parent"));
    declared.or_else(|| from_boot_parent().then(|| "${lombok.version}".to_string()))
}

/// The Gradle script `text` with each line that declares Lombok for the
/// compiler written once more as a processor. `None` when there is none, or
/// Lombok is one already.
fn with_processor_declared(text: &str) -> Option<String> {
    const FOR_THE_COMPILER: [(&str, &str); 4] = [
        ("compileOnly", "annotationProcessor"),
        ("implementation", "annotationProcessor"),
        ("testCompileOnly", "testAnnotationProcessor"),
        ("testImplementation", "testAnnotationProcessor"),
    ];
    // Same length as `text`, so its lines are `text`'s too.
    let code = without_comments(text);
    let declares = |line: &str, configuration: &str| {
        let rest = line.trim_start().strip_prefix(configuration);
        rest.is_some_and(|rest| rest.starts_with([' ', '(']) && line.contains("lombok"))
    };
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    for line in code.split_inclusive('\n') {
        let written = &text[at..at + line.len()];
        at += line.len();
        out.push_str(written);
        let Some((configuration, processor)) = FOR_THE_COMPILER.into_iter().find(|(name, _)| declares(line, name)) else {
            continue;
        };
        let is_whole = line.matches('(').count() == line.matches(')').count() && !line.contains('{');
        if is_whole && line.ends_with('\n') && !code.lines().any(|line| declares(line, processor)) {
            out.push_str(&written.replacen(configuration, processor, 1));
        }
    }
    (out != text).then_some(out)
}

#[cfg(test)]
#[path = "unprocessed_lombok_test.rs"]
mod unprocessed_lombok_test;
