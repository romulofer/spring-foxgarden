//! java-debug: its plugin for jdt.ls, and what it is attached with.

use std::path::{Path, PathBuf};

use fg_extension::{DebugAdapterAddress, DebugAttach, ServerStartContext};

use super::kotlin_server::lsp_cache_dir;
use super::server_pins::java_debug_plugin_file_name;

/// `message` with the text around its `{expression}`s escaped: java-debug
/// pastes it unescaped into a Java string literal, and into a format string
/// when it has any expression (`String.format("i is %s",(i))`).
pub(super) fn java_debug_log_message(message: &str) -> String {
    let text = |text: &str, formatted: bool| {
        let text = text.replace('\\', "\\\\").replace('"', "\\\"");
        if formatted { text.replace('%', "%%") } else { text }
    };
    let mut sent = String::new();
    let mut rest = message;
    // An expression ends at the first `}`, as in java-debug's own pattern.
    while let Some((before, expression, after)) = rest.split_once('{').and_then(|(before, inside)| {
        let (expression, after) = inside.split_once('}')?;
        Some((before, expression, after))
    }) {
        sent += &format!("{}{{{expression}}}", text(before, true));
        rest = after;
    }
    let has_expression = !sent.is_empty();
    sent + &text(rest, has_expression)
}

/// The argument of `vscode.java.startDebugSession`: JSON within a JSON string.
/// java-debug refuses a client of the protocol before 2, whose port anyone on
/// this machine could connect to, since `vscode-java-debug` 0.60; older ones
/// take no argument and pass over it.
pub(super) fn start_options() -> String {
    serde_json::json!(serde_json::json!({ "protocolVersion": 2 }).to_string()).to_string()
}

/// Where java-debug listens, by its `answer`: `{"host", "port", "authToken"}`,
/// the token to be sent first on each connection. `None` for the bare port an
/// older one answers with.
pub(super) fn java_debug_address(answer: &str) -> Option<DebugAdapterAddress> {
    let answer: serde_json::Value = serde_json::from_str(answer).ok()?;
    let port = answer.get("port")?.as_u64().and_then(|port| u16::try_from(port).ok()).filter(|port| *port != 0)?;
    let token = answer.get("authToken")?.as_str().filter(|token| !token.is_empty() && !token.contains(['\r', '\n']))?;
    Some(DebugAdapterAddress { port, greeting: format!("JavaDebug-Auth: {token}\r\n\r\n") })
}

/// The name jdt.ls gave the project that `file` is a source of, by its `answer`:
/// `{"data": [{"path", "projectName"}]}`, one for each source folder. `None`
/// where all are of one project: java-debug needs no name then.
pub(super) fn java_debug_project(answer: &str, file: &Path) -> Option<String> {
    let answer: serde_json::Value = serde_json::from_str(answer).ok()?;
    let folders: Vec<(&Path, &str)> = answer.get("data")?.as_array()?.iter()
        .filter_map(|folder| Some((Path::new(folder.get("path")?.as_str()?), folder.get("projectName")?.as_str()?)))
        .collect();
    let (_, name) = folders.iter().filter(|(path, _)| file.starts_with(path)).max_by_key(|(path, _)| path.components().count())?;
    folders.iter().any(|(_, other)| other != name).then(|| name.to_string())
}

/// The `attach` arguments java-debug takes. It asks for the `projectName` only
/// to evaluate something in a class that several projects have; without one it
/// looks sources up in every project.
pub(super) fn java_debug_attach_arguments(attach: &DebugAttach) -> String {
    let mut arguments = serde_json::json!({
        "type": "java",
        "request": "attach",
        "name": "FoxGarden",
        "hostName": attach.host,
        "port": attach.port,
        "sourcePaths": attach.source_roots,
        // What compiled Kotlin calls to check its parameters: a step into a
        // function would end in there.
        "stepFilters": { "skipClasses": ["kotlin.jvm.internal.*"] },
    });
    if let Some(project) = &attach.project {
        arguments["projectName"] = project.as_str().into();
    }
    arguments.to_string()
}

/// The JVM option that makes a program connect to a debugger on
/// `127.0.0.1:port` before its first line and wait there to be resumed.
/// `server=n` (the JVM dials out) because a listening JVM's port has to be
/// guessed beforehand and says it is ready only on its own output, which
/// Surefire holds back until the tests start.
pub(crate) fn jdwp_agent(port: u16) -> String {
    format!("-agentlib:jdwp=transport=dt_socket,server=n,suspend=y,address=127.0.0.1:{port}")
}

pub(super) fn debug_plugin_bundles(ctx: &ServerStartContext) -> Vec<String> {
    let legacy = lsp_cache_dir().ok().map(|dir| dir.join(java_debug_plugin_file_name()));
    match find_debug_plugin_jar(Path::new(ctx.configured_binary.trim()), legacy.as_deref()) {
        Some(path) => vec![path.display().to_string()],
        None => {
            eprintln!(
                "java-debug plugin not found beside jdt.ls; Debug will not work this session. Reinstall jdt.ls from \
                 Settings > Language Servers… to fetch it"
            );
            Vec::new()
        }
    }
}

/// The java-debug jar jdt.ls should load: the one its install fetched into
/// the install directory (`<dir>/bin/jdtls` is the launcher, the jar is
/// `<dir>/java-debug-plugin-*.jar`), else `legacy`, where builds that
/// embedded the jar wrote it, so an install made by one keeps debugging.
pub(super) fn find_debug_plugin_jar(jdtls_launcher: &Path, legacy: Option<&Path>) -> Option<PathBuf> {
    let beside_install = jdtls_launcher
        .parent()
        .and_then(Path::parent)
        .map(|dir| dir.join(java_debug_plugin_file_name()));
    beside_install
        .into_iter()
        .chain(legacy.map(Path::to_path_buf))
        .find(|path| is_archive(path))
}

/// Whether the file at `path` is one: builds from a checkout without Git LFS
/// wrote its pointer there instead, which jdt.ls ignores without a word.
fn is_archive(path: &Path) -> bool {
    let mut start = [0; 2];
    std::fs::File::open(path).and_then(|mut file| std::io::Read::read_exact(&mut file, &mut start)).is_ok() && start == *b"PK"
}
