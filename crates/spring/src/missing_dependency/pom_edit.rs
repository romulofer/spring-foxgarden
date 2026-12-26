//! Adds a dependency to a `pom.xml`, in its own style.

use std::ops::Range;

use quick_xml::Reader;
use quick_xml::events::Event;

use super::build::Build;
use super::libraries::{LOMBOK, Library, PROCESSING_OFF_BY_DEFAULT, Usage};
use super::line_ending;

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
    /// `<proc>`, or `<maven.compiler.proc>` where the compiler plugin reads it:
    /// the project already says whether to run annotation processors.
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
    let (mut property, mut plugin_name, mut compiler_version) = (None, "", None);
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
                    ["project", "build", .., "proc"] => layout.says_proc = true,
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
                    ["project", "properties", "maven.compiler.proc"] => property = Some(xml[content_start..start].trim()),
                    ["project", "build", .., "plugin", "artifactId"] => plugin_name = xml[content_start..start].trim(),
                    ["project", "build", .., "plugin", "version"] if plugin_name == COMPILER_PLUGIN => {
                        compiler_version = Some(xml[content_start..start].trim());
                    }
                    _ => {}
                }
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
    let is_unread = property == Some("full") && compiler_version.is_some_and(is_before_the_property);
    layout.says_proc |= property.is_some() && !is_unread;
    Some(layout)
}

/// Whether the compiler plugin's `version` does not read the property
/// `maven.compiler.proc` yet, which it does from 3.13 on.
fn is_before_the_property(version: &str) -> bool {
    let mut parts = version.split(['.', '-']).map(|part| part.parse::<u32>().ok());
    let (major, minor) = (parts.next().flatten(), parts.next().flatten());
    major.zip(minor).is_some_and(|version| version < (3, 13))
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

pub(super) fn add_to_pom(xml: &str, library: &Library, artifact: &str, build: &Build, compiler: Option<u32>) -> Option<String> {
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
