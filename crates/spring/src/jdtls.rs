//! How jdt.ls is started: its Java, its settings, its workspace.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use fg_extension::{InstalledRuntime, ResolvedServerStart, ServerStartContext};

use super::JDTLS_MINIMUM_JDK;
use super::installed_jdks::{detect_major_version_at, execution_environment_name, java_command};
use super::java_debugger::debug_plugin_bundles;

// ──────────────────────────────────────────────────────────────────────────
// jdt.ls startup

/// How long a jdt.ls start that may still change on its own (no JDK found
/// yet, or Lombok declared but not downloaded yet) is reused before it is
/// worked out again.
const JDTLS_START_RECHECK: std::time::Duration = std::time::Duration::from_secs(10);

/// The last jdt.ls start worked out, and what it was worked out from.
struct CachedJdtlsStart {
    project_root: Option<PathBuf>,
    inputs: String,
    checked_at: std::time::Instant,
    /// Whether this start can change without `inputs` changing: an error
    /// (a JDK installed since), or a Lombok jar that was not cached yet.
    provisional: bool,
    start: Result<ResolvedServerStart, String>,
}

/// The core asks for a server's start every frame (`LspState::sync`), and
/// working out jdt.ls' runs `java -version` (about 25 ms) and reads build
/// files, so the answer is kept until what it depends on changes, one for each
/// folder of the project it is started on.
static JDTLS_START: std::sync::Mutex<BTreeMap<Option<PathBuf>, CachedJdtlsStart>> = std::sync::Mutex::new(BTreeMap::new());

pub(super) fn resolve_jdtls(ctx: &ServerStartContext) -> Result<ResolvedServerStart, String> {
    let inputs = jdtls_start_inputs(ctx);
    let mut cache = JDTLS_START.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let reusable = cache.get(&ctx.server_root).is_some_and(|cached| {
        cached.inputs == inputs && !(cached.provisional && cached.checked_at.elapsed() >= JDTLS_START_RECHECK)
    });
    if !reusable {
        let (start, provisional) = match resolve_jdtls_java(&ctx.runtime_home) {
            Ok(java) => {
                let lombok = ctx
                    .project_root
                    .as_deref()
                    .map_or(crate::lombok::LombokAgent::NotUsed, crate::lombok::lombok_agent);
                let provisional = lombok == crate::lombok::LombokAgent::Missing;
                let lombok_jar = match &lombok {
                    crate::lombok::LombokAgent::Found(jar) => Some(jar.as_path()),
                    _ => None,
                };
                let settings = ctx.project_root.as_deref().map(crate::java_settings::JavaSettings::load).unwrap_or_default();
                (Ok(jdtls_start(ctx, &java, &debug_plugin_bundles(ctx), lombok_jar, &settings)), provisional)
            }
            Err(e) => (Err(e), true),
        };
        // Those of another project are of no more use.
        cache.retain(|_, cached| cached.project_root == ctx.project_root);
        let project_root = ctx.project_root.clone();
        let checked_at = std::time::Instant::now();
        cache.insert(ctx.server_root.clone(), CachedJdtlsStart { project_root, inputs, checked_at, provisional, start });
    }
    cache.get(&ctx.server_root).map_or_else(|| Err("jdt.ls start not resolved".to_string()), |cached| cached.start.clone())
}

/// Everything `resolve_jdtls`' answer is derived from that can be read
/// cheaply: the context, plus when the project's root build file (a Lombok
/// dependency added or removed) and its settings last changed.
fn jdtls_start_inputs(ctx: &ServerStartContext) -> String {
    let build_files_changed: Vec<Option<std::time::SystemTime>> = ctx
        .project_root
        .as_deref()
        .map(|root| {
            ["pom.xml", "build.gradle", "build.gradle.kts", fg_extension::PROJECT_CONFIG_FILE]
                .iter()
                .map(|name| std::fs::metadata(root.join(name)).and_then(|m| m.modified()).ok())
                .collect()
        })
        .unwrap_or_default();
    format!(
        "{}|{:?}|{build_files_changed:?}",
        jdtls_restart_key(ctx, &[]),
        ctx.project_root
    )
}

/// The jdt.ls start for `java`, with Lombok loaded as an agent when the
/// project has a `lombok_jar`: without it, jdt.ls reports every constructor
/// or accessor Lombok generates as undefined.
pub(super) fn jdtls_start(
    ctx: &ServerStartContext,
    java: &Path,
    debug_bundles: &[String],
    lombok_jar: Option<&Path>,
    settings: &crate::java_settings::JavaSettings,
) -> ResolvedServerStart {
    let mut args = vec!["--java-executable".to_string(), java.display().to_string()];
    if let Some(jar) = lombok_jar {
        args.push(format!("--jvm-arg=-javaagent:{}", jar.display()));
    }
    if let Some(root) = ctx.root() {
        args.extend(settings.jdtls_workspace_args(root, lombok_jar.is_some()));
    }
    let lombok_key = lombok_jar.map(|jar| jar.display().to_string()).unwrap_or_default();
    ResolvedServerStart {
        binary: PathBuf::from(ctx.configured_binary.trim()),
        args,
        env: Vec::new(),
        initialization_options: Some(jdtls_initialization_options(ctx, debug_bundles, settings)),
        restart_key: format!("{}|lombok={lombok_key}|{settings:?}", jdtls_restart_key(ctx, debug_bundles)),
    }
}

/// The classes whose static methods jdt.ls completes by their bare name, with
/// the `import static` they need: it never looks for them anywhere else.
/// Setting this replaces jdt.ls's own list, so its JUnit classes are repeated
/// here. One that is not on the project's classpath offers nothing.
pub(crate) const FAVORITE_STATIC_MEMBERS: &[&str] = &[
    "org.junit.Assert.*",
    "org.junit.Assume.*",
    "org.junit.jupiter.api.Assertions.*",
    "org.junit.jupiter.api.Assumptions.*",
    "org.junit.jupiter.api.DynamicContainer.*",
    "org.junit.jupiter.api.DynamicTest.*",
    "org.assertj.core.api.Assertions.*",
    "org.hamcrest.MatcherAssert.*",
    "org.hamcrest.Matchers.*",
    "org.mockito.ArgumentMatchers.*",
    "org.mockito.BDDMockito.*",
    "org.mockito.Mockito.*",
    "org.springframework.test.web.servlet.request.MockMvcRequestBuilders.*",
    "org.springframework.test.web.servlet.result.MockMvcResultHandlers.*",
    "org.springframework.test.web.servlet.result.MockMvcResultMatchers.*",
    "org.springframework.security.test.web.servlet.request.SecurityMockMvcRequestPostProcessors.*",
];

/// What JDT is told beyond the server's own settings. By default it empties the
/// output folder, which it shares with Maven, each time it builds all of a
/// project: also of the classes that Kotlin's compiler wrote there, even while the
/// program that needs them starts.
const JDT_OPTIONS: &str = "org.eclipse.jdt.core.builder.cleanOutputFolder=ignore\n";

fn jdtls_initialization_options(
    ctx: &ServerStartContext,
    debug_bundles: &[String],
    settings: &crate::java_settings::JavaSettings,
) -> String {
    let mut java = serde_json::json!({
        "configuration": { "runtimes": jdtls_runtimes(ctx, settings) },
        "completion": { "favoriteStaticMembers": FAVORITE_STATIC_MEMBERS },
        // Off by default: it then offers `textDocument/signatureHelp` and
        // answers nothing.
        "signatureHelp": { "enabled": true },
        "settings": { "url": crate::java_settings::file_of_ours("prefs", JDT_OPTIONS).display().to_string() },
    });
    if let Some(chosen) = settings.jdtls_settings() {
        merge_json(&mut java, chosen);
    }
    serde_json::json!({
        // `resolveAdditionalTextEditsSupport` off: jdt.ls then puts a
        // completion's `import` in the completion reply itself
        // (`additionalTextEdits`), which the popup applies on accept. On,
        // it would only come from a `completionItem/resolve`, a round trip
        // after the accept.
        "extendedClientCapabilities": {
            "classFileContentsSupport": true,
            "resolveAdditionalTextEditsSupport": false,
        },
        "settings": { "java": java },
        "bundles": debug_bundles,
    })
    .to_string()
}

/// The JDKs jdt.ls may compile against. The one the project chose stands in
/// for any other of its release and is the default; without a choice, the
/// default is the one of the project's release.
pub(super) fn jdtls_runtimes(ctx: &ServerStartContext, settings: &crate::java_settings::JavaSettings) -> Vec<serde_json::Value> {
    let mut runtimes = ctx.installed_runtimes.clone();
    let chosen = settings
        .jdk
        .as_ref()
        .and_then(|home| Some((home.clone(), crate::java_settings::jdk_major(home)?)));
    let default = match chosen {
        Some((path, major)) => {
            runtimes.retain(|runtime| runtime.major != major);
            runtimes.push(InstalledRuntime { major, name: execution_environment_name(major), path });
            Some(major)
        }
        None => settings.level.or(ctx.runtime_release),
    };
    runtimes
        .iter()
        .map(|r| {
            serde_json::json!({
                "name": r.name,
                "path": r.path.display().to_string(),
                "default": Some(r.major) == default,
            })
        })
        .collect()
}

/// Adds `extra`'s keys to `into`, object by object.
pub(super) fn merge_json(into: &mut serde_json::Value, extra: serde_json::Value) {
    match (into, extra) {
        (serde_json::Value::Object(into), serde_json::Value::Object(extra)) => {
            for (key, value) in extra {
                merge_json(into.entry(key).or_insert(serde_json::Value::Null), value);
            }
        }
        (into, extra) => *into = extra,
    }
}

fn jdtls_restart_key(ctx: &ServerStartContext, debug_bundles: &[String]) -> String {
    let runtimes_key: String = ctx
        .installed_runtimes
        .iter()
        .map(|r| format!("{}:{}", r.major, r.path.display()))
        .collect::<Vec<_>>()
        .join(";");
    format!(
        "{binary}|{java_home}|{java_release:?}|{runtimes_key}|{debug_bundles:?}",
        binary = ctx.configured_binary.trim(),
        java_home = ctx.runtime_home,
        java_release = ctx.runtime_release,
    )
}

/// Checks that `java_home` (or auto-detected JVM) satisfies jdt.ls' Java 21
/// minimum and returns the `java` executable path to pass via
/// `--java-executable`.
pub(super) fn resolve_jdtls_java(java_home: &str) -> Result<PathBuf, String> {
    let java = java_command(java_home);
    let major = detect_major_version_at(&java).map_err(|e| {
        format!("{e} — install a JDK {JDTLS_MINIMUM_JDK}+, or set it in Settings > Language Servers…")
    })?;
    if major < JDTLS_MINIMUM_JDK {
        return Err(format!(
            "jdt.ls needs a JDK {JDTLS_MINIMUM_JDK} or newer to run, but {} is Java {major} — \
             install a newer JDK, or point Settings > Language Servers… at one",
            java.display()
        ));
    }
    Ok(java)
}
