//! The Spring/JVM extension for FoxGarden.
//!
//! FoxGarden's core is being made language-agnostic (`PLAN.md` Track 24 in
//! that repository); everything that knows what Java, Kotlin, Maven,
//! Gradle, a JDK or Spring *is* belongs here instead. This crate reaches
//! the editor through exactly one seam — `fg_extension::Extension` — and
//! depends on nothing else of FoxGarden's, so the boundary is enforced by
//! the compiler rather than by discipline.
//!
//! **What is here**: the two JVM languages with their grammars, highlight
//! queries, node-kind vocabularies, live templates and keywords; both
//! language servers and the JDK discovery they need; Maven and Gradle as
//! build tools (commands, classpaths, report parsing, scaffolding); run
//! markers and Java debug support; the type model behind dot-completion and
//! code generation; imports, annotation completion and doc-comment stubs;
//! the Spring HTTP route map and configuration keys; and Checkstyle, PMD and
//! SpotBugs as analyzers. Each arrives as a `Contributions` field or an
//! `Extension` method rather than as reach into the core.
//!
//! **Still compiled into the binary.** Phase A of the track keeps every
//! extension linked in — FoxGarden's own `fg-languages` names this crate as
//! a path dependency and registers it at startup. Phase B is what replaces
//! that edge with a manifest and a loader, and nothing in this crate's API
//! assumes which of the two it is being loaded by.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::SystemTime;

use fg_extension::{
    AnalyzerFinding, CallTarget, Capability, CommentTokens, AnalyzerRun, BuildProblem, BuildTask, BuildToolHandle, CodeGeneration, CommandSpec, ConfigProperty, Contributions, CoverageReport,
    ArchiveKind, CompanionFile, DebugVariablePath, ExceptionChoice, ServerCommand, Extension, ExtensionManifest, FileIcon, LatestVersionSource, ServerInstall, GrammarContribution, GrammarSource, DocStub, HttpRoute, ImportCandidate, ImportEdit, Snippet, InstalledRuntime, LanguageContribution,
    DebugAdapterContribution, DebugAdapterStart, DebugAttach, DebugTarget, HostRuntime, LanguageId, LanguageServerContribution, MemberStep, MemberView, NodeKinds, ProjectRelease, ReceiverType, ResolvedServerStart,
    RunSpec, RunTarget, ScaffoldSpec, ServerStartContext, TestCase, TestFailureLocation, TypeDeclaration, TypeFields, TypeLibrary,
    FreeMember, ProjectFix, TakenLambda, TypeMember, VirtualDocuments, CURRENT_SCHEMA_VERSION, ProfileRequest,
};

use crate::jvm_library::JvmLibrary;

mod across_languages;
mod analyzers;
mod annotations;
mod boilerplate;
mod branches;
pub mod build_tools;
mod call_targets;
mod call_types;
mod class_file;
mod code_model;
mod codegen;
mod constructors;
pub mod config_metadata;
pub mod coverage;
mod debug_exceptions;
mod debug_stand_in;
mod debug_variables;
mod debug_variables_kotlin;
mod extension_targets;
mod facade;
mod fields;
mod class_names;
mod declared_names;
mod declared_types;
pub mod free_members;
mod name_site;
mod gradle;
pub mod http_routes;
mod identifier_type;
mod implicit_receivers;
mod imported_functions;
mod function_types;
mod inferred_arguments;
mod imports;
mod doc_stub;
pub mod java_release;
mod jar_index;
mod java_settings;
mod java_sources;
mod jimage;
mod jvm_library;
mod kotlin_grammar;
mod kotlin_library;
mod kotlin_members;
mod kotlin_metadata;
mod kotlin_names;
mod kotlin_view;
mod lambda_names;
mod library_types;
mod lombok;
mod lombok_config;
mod lombok_members;
mod missing_dependency;
pub mod main_entry;
pub mod scaffold;
pub mod maven;
mod methods;
mod snippets;
mod static_members;
mod temp_path;
#[cfg(test)]
mod told_this_test;
#[cfg(test)]
mod test_classes;
mod type_names;
mod types_around;
mod types_in_use;
mod type_parameters;
mod type_signature;
mod unchecked;
mod unprocessed_lombok;
pub mod run;
mod profiler;
mod receiver_chain;
pub mod test_entry;
pub mod test_report;
mod xml;

pub use build_tools::{GRADLE, MAVEN};

/// The language ids this extension contributes. Public because a
/// contribution from elsewhere (a language server serving Java, say) has to
/// name them, and an id typed as a string literal in two places is an id
/// that will eventually be typed wrong in one of them.
pub const JAVA: &str = "java";
pub const KOTLIN: &str = "kotlin";

/// Server ids this extension registers. Public for the same reason as the
/// language ids — callers that need to look up a server by id should use
/// these rather than string literals.
pub const JDTLS: &str = "jdtls";
/// The runtime kind of the JDK inventory (`Contributions::runtimes`).
pub const JDK: &str = "jdk";
pub const KOTLIN_LANGUAGE_SERVER: &str = "kotlin-language-server";

/// The JVM jdt.ls itself requires to *run*.
const JDTLS_MINIMUM_JDK: u32 = 21;

/// The pinned downloads of the language servers and the debug plugin
/// (`TECHNICAL_DEBT.md` #21: they used to be embedded through Git LFS). Each
/// SHA-256 is of exactly what its URL serves, checked against the archive
/// previously vendored.
const JDTLS_VERSION: &str = "1.60.0";
const JDTLS_URL: &str =
    "https://download.eclipse.org/jdtls/milestones/1.60.0/jdt-language-server-1.60.0-202606262232.tar.gz";
const JDTLS_SHA256: &str = "e94c303d8198f977930803582738771fd18c52c5492878410bf222b1aa81ef1d";
const KOTLIN_LANGUAGE_SERVER_VERSION: &str = "1.3.13";
const KOTLIN_LANGUAGE_SERVER_URL: &str =
    "https://github.com/fwcd/kotlin-language-server/releases/download/1.3.13/server.zip";
const KOTLIN_LANGUAGE_SERVER_SHA256: &str = "4fe7d71d087b307c7869036171bd9d8c6a4284cd7c25b89098b0a24eb2d9b6d2";
/// `com.microsoft.java.debug.plugin` is not on Maven Central past 0.53.1;
/// 0.53.2 ships inside `vscjava/vscode-java-debug` 0.59.0's `.vsix` on Open
/// VSX, so the pin is the `.vsix` and the jar one entry of it.
const JAVA_DEBUG_PLUGIN_VERSION: &str = "0.53.2";
const JAVA_DEBUG_VSIX_URL: &str =
    "https://open-vsx.org/api/vscjava/vscode-java-debug/0.59.0/file/vscjava.vscode-java-debug-0.59.0.vsix";
const JAVA_DEBUG_VSIX_SHA256: &str = "87627e24dbb5b01137decc0265f043cb08adad22af3c195f1ba39898dafb1588";
const JAVA_DEBUG_VSIX_ENTRY: &str = "extension/server/com.microsoft.java.debug.plugin-0.53.2.jar";

/// The debug plugin's file name, beside jdt.ls in its install directory
/// (and, from builds that embedded it, in `lsp_cache_dir()`).
fn java_debug_plugin_file_name() -> String {
    format!("java-debug-plugin-{JAVA_DEBUG_PLUGIN_VERSION}.jar")
}

/// Java, Kotlin and (eventually) everything Spring.
pub struct SpringExtension;

impl Extension for SpringExtension {
    fn manifest(&self) -> ExtensionManifest {
        ExtensionManifest {
            id: "spring".to_string(),
            name: "Java, Kotlin and Spring".to_string(),
            version: env!("CARGO_PKG_VERSION").to_string(),
            schema_version: CURRENT_SCHEMA_VERSION,
        }
    }

    fn capabilities(&self) -> Vec<Capability> {
        // Language servers, Maven/Gradle, the analyzers and the debug adapter
        // are all external programs; the analyzers install by download.
        vec![Capability::ProcessExec, Capability::DownloadFile]
    }

    fn contributions(&self) -> Contributions {
        Contributions {
            languages: vec![language(JAVA, "Java", "java"), language(KOTLIN, "Kotlin", "kt")],
            grammars: vec![
                GrammarContribution {
                    language_id: JAVA.to_string(),
                    source: GrammarSource::Builtin(tree_sitter_java::LANGUAGE),
                    highlight_query: Some(include_str!("../queries/highlights_java.scm").to_string()),
                    node_kinds: java_node_kinds(),
                },
                GrammarContribution {
                    language_id: KOTLIN.to_string(),
                    source: GrammarSource::Builtin(kotlin_grammar::LANGUAGE),
                    // Both queries are forked from their grammar crate's own
                    // bundled `highlights.scm` and travel with this crate,
                    // not with the editor: a query is written against one
                    // grammar's node names, and the grammar is pinned right
                    // here in `Cargo.toml`. Their headers record what was
                    // changed and why.
                    highlight_query: Some(include_str!("../queries/highlights_kotlin.scm").to_string()),
                    node_kinds: kotlin_node_kinds(),
                },
            ],
            analyzers: analyzers::contributions(),
            profilers: profiler::contributions(),
            // java-debug reads Java alone, but pauses in any class: Kotlin's
            // files get a stand-in (`debug_stand_in.rs`).
            debug_adapters: vec![DebugAdapterContribution {
                language_id: JAVA.to_string(),
                adapter_id: "java".to_string(),
                start: DebugAdapterStart::LanguageServer { command: "vscode.java.startDebugSession".to_string() },
                also_debugs: vec![KOTLIN.to_string()],
                exception_filters: debug_exceptions::filters(),
                pauses_by_class: true,
                known_exceptions: Vec::new(),
            }],
            language_servers: vec![
                LanguageServerContribution {
                    id: JDTLS.to_string(),
                    display_name: "Eclipse JDT Language Server".to_string(),
                    language_ids: vec![JAVA.to_string()],
                    binary_name: String::new(),
                    args: Vec::new(),
                    initialization_options: None,
                    // `java/classFileContents` is the only way to read a JDK or
                    // library type's decompiled source: a `jdt://` location
                    // names no file on disk.
                    virtual_documents: Some(VirtualDocuments {
                        uri_scheme: "jdt".to_string(),
                        request_method: "java/classFileContents".to_string(),
                        file_extension: "java".to_string(),
                    }),
                    host_runtime: Some(HostRuntime {
                        runtime_id: JDK.to_string(),
                        minimum_major_version: JDTLS_MINIMUM_JDK,
                        home_label: "Java Home".to_string(),
                        note: "jdt.ls requires a JDK 21+ to run. Filled in automatically from the newest JDK 21+ \
                               found on this machine; empty falls back to JAVA_HOME and PATH."
                            .to_string(),
                        none_found: "No JDK 21 or newer found on this machine \u{2014} install one, or type its \
                                     path above. jdt.ls won't start without it."
                            .to_string(),
                    }),
                    // Eclipse publishes no GitHub release artifacts; the
                    // distribution is the milestone tarball (`bin/jdtls`, a
                    // Python launcher), so the newest version comes from tags.
                    install: Some(ServerInstall {
                        version: JDTLS_VERSION.to_string(),
                        download_url: JDTLS_URL.to_string(),
                        sha256: JDTLS_SHA256.to_string(),
                        archive: ArchiveKind::TarGz,
                        launcher: vec!["bin".to_string(), "jdtls".to_string()],
                        // The debugger runs inside jdt.ls as this bundle.
                        companions: vec![CompanionFile {
                            download_url: JAVA_DEBUG_VSIX_URL.to_string(),
                            sha256: JAVA_DEBUG_VSIX_SHA256.to_string(),
                            zip_entry: Some(JAVA_DEBUG_VSIX_ENTRY.to_string()),
                            file_name: java_debug_plugin_file_name(),
                        }],
                        github_repo: "eclipse-jdtls/eclipse.jdt.ls".to_string(),
                        latest_version_source: LatestVersionSource::Tags,
                        note: "Downloads Eclipse's own prebuilt distribution (about 51 MB) and the java-debug \
                               plugin (about 3 MB), each checked against a pinned checksum. Needs a JDK 21+ on PATH \
                               or JAVA_HOME to run (jdt.ls' own stated minimum)."
                            .to_string(),
                    }),
                },
                LanguageServerContribution {
                    id: KOTLIN_LANGUAGE_SERVER.to_string(),
                    display_name: "Kotlin Language Server".to_string(),
                    language_ids: vec![KOTLIN.to_string()],
                    binary_name: String::new(),
                    args: Vec::new(),
                    initialization_options: None,
                    host_runtime: None,
                    virtual_documents: None,
                    install: Some(ServerInstall {
                        version: KOTLIN_LANGUAGE_SERVER_VERSION.to_string(),
                        download_url: KOTLIN_LANGUAGE_SERVER_URL.to_string(),
                        sha256: KOTLIN_LANGUAGE_SERVER_SHA256.to_string(),
                        archive: ArchiveKind::Zip,
                        launcher: vec!["server".to_string(), "bin".to_string(), "kotlin-language-server".to_string()],
                        companions: Vec::new(),
                        github_repo: "fwcd/kotlin-language-server".to_string(),
                        latest_version_source: LatestVersionSource::Releases,
                        note: "Downloads the server's own release (about 87 MB), checked against a pinned \
                               checksum. Needs a JDK on PATH to run."
                            .to_string(),
                    }),
                },
            ],
            build_tools: build_tools::contributions(),
            runtimes: vec![fg_extension::RuntimeContribution {
                id: JDK.to_string(),
                display_name: "JDKs".to_string(),
                item_name: "JDK".to_string(),
                description: "JDKs registered here are available to target when analyzing or scaffolding a \
                              project at a specific Java version \u{2014} separate from the Java Home in \
                              Language Servers, which is only the JVM jdt.ls itself runs under."
                    .to_string(),
            }],
            scaffolds: scaffold::contributions(),
            http_route_languages: vec![JAVA.to_string(), KOTLIN.to_string()],
            type_library_languages: vec![JAVA.to_string(), KOTLIN.to_string()],
            type_library_files: vec![lombok_config::FILE_NAME.to_string()],
            free_member_languages: vec![KOTLIN.to_string()],
            declared_type_languages: vec![JAVA.to_string(), KOTLIN.to_string()],
            source_root_dir_names: vec!["java".to_string(), "kotlin".to_string()],
            workspace_edit_commands: vec!["java.apply.workspaceEdit".to_string()],
            save_actions: Vec::new(),
            project_settings: java_settings::contributions(),
            injections: Vec::new(),
            file_icons: vec![
                FileIcon {
                    language_id: JAVA.to_string(),
                    glyph: '\u{e738}',
                },
                FileIcon {
                    language_id: KOTLIN.to_string(),
                    glyph: '\u{e634}',
                },
            ],
        }
    }

    fn installed_runtimes(&self) -> Vec<InstalledRuntime> {
        installed_runtimes_snapshot()
    }

    fn detect_runtime(&self, runtime_id: &str, home: &Path) -> Result<fg_extension::RuntimeInstall, String> {
        if runtime_id != JDK {
            return Err(format!("unknown runtime {runtime_id}"));
        }
        let major = detect_major_version_at(&home.join("bin").join("java"))?;
        Ok(jdk_install(home.to_path_buf(), major))
    }

    fn discover_runtimes(&self, runtime_id: &str) -> Vec<fg_extension::RuntimeInstall> {
        if runtime_id != JDK {
            return Vec::new();
        }
        scan_installed_runtimes()
            .into_iter()
            .map(|runtime| jdk_install(runtime.path, runtime.major))
            .collect()
    }

    /// Ambient `JAVA_HOME`/`PATH` only — a soft pre-flight check, not the JVM
    /// a session later runs under (that honors the Java Home setting).
    /// Extraction needs no Java; this exists so a missing or too-old JDK
    /// surfaces at install time in one sentence.
    fn check_server_prerequisites(&self, server_id: &str) -> Result<(), String> {
        match server_id {
            JDTLS => resolve_jdtls_java("").map(|_| ()),
            _ => Ok(()),
        }
    }

    fn resolve_server_start(&self, server_id: &str, ctx: &ServerStartContext) -> Option<Result<ResolvedServerStart, String>> {
        match server_id {
            JDTLS => Some(resolve_jdtls(ctx)),
            KOTLIN_LANGUAGE_SERVER => Some(resolve_kotlin_ls(ctx)),
            _ => None,
        }
    }

    fn build_command(&self, tool_id: &str, project_root: &Path, task: BuildTask) -> Option<CommandSpec> {
        build_tools::command(tool_id, project_root, task)
    }

    fn test_command(&self, tool_id: &str, project_root: &Path, filter: &str) -> Option<CommandSpec> {
        build_tools::test_command(tool_id, project_root, filter)
    }

    fn task_command(&self, tool_id: &str, project_root: &Path, arguments: &[String]) -> Option<CommandSpec> {
        build_tools::task_command(tool_id, project_root, arguments)
    }

    fn run_command(&self, tool_id: &str, project_root: &Path, run: &RunSpec) -> Option<Result<CommandSpec, String>> {
        run::command(tool_id, project_root, run)
    }

    fn debug_command(
        &self,
        tool_id: &str,
        project_root: &Path,
        target: DebugTarget<'_>,
        port: u16,
    ) -> Option<Result<CommandSpec, String>> {
        match target {
            DebugTarget::Program(run) => run::debug_command(tool_id, project_root, run, port),
            DebugTarget::Tests(filter) => build_tools::debug_test_command(tool_id, project_root, Some(filter), port),
            DebugTarget::AllTests => build_tools::debug_test_command(tool_id, project_root, None, port),
        }
    }

    fn classes_dir(&self, tool_id: &str, project_root: &Path) -> Option<PathBuf> {
        build_tools::classes_dir(tool_id, project_root)
    }

    fn runtime_classpath(&self, tool_id: &str, project_root: &Path) -> Option<Result<Vec<PathBuf>, String>> {
        run::runtime_classpath(tool_id, project_root)
    }

    fn analysis_classpath(&self, tool_id: &str, project_root: &Path) -> Vec<PathBuf> {
        run::analysis_classpath(tool_id, project_root)
    }

    fn parse_build_output_line(&self, _tool_id: &str, line: &str) -> Option<BuildProblem> {
        build_tools::parse_output_line(line)
    }

    fn coverage_results(
        &self,
        tool_id: &str,
        project_root: &Path,
    ) -> Option<Result<CoverageReport, String>> {
        // Coverage exists for Maven only — JaCoCo invoked as a bare plugin
        // goal, which Gradle has no equivalent of without editing the
        // project's own build script.
        (tool_id == MAVEN).then(|| coverage::results(project_root))
    }

    fn test_results(&self, tool_id: &str, project_root: &Path) -> Vec<TestCase> {
        test_report::scan_test_reports(tool_id, project_root)
    }

    fn task_tests(&self, tool_id: &str, dir: &Path, since: SystemTime) -> Vec<TestCase> {
        test_report::scan_task_reports(tool_id, dir, since)
    }

    fn with_test_runtime_arguments(&self, tool_id: &str, command: CommandSpec, arguments: &[String]) -> Option<Result<CommandSpec, String>> {
        build_tools::with_test_jvm_options(tool_id, command, arguments)
    }

    fn test_case_matches(&self, _tool_id: &str, case: &TestCase, filter: &str) -> bool {
        test_report::matches_filter(case, filter)
    }

    fn failed_tests_filter(&self, _tool_id: &str, _project_root: &Path, failed: &[&TestCase], _ran: Option<&str>) -> Option<String> {
        test_report::failed_filter(failed)
    }

    fn test_failure_location(
        &self,
        _tool_id: &str,
        project_root: &Path,
        case: &TestCase,
    ) -> Option<TestFailureLocation> {
        test_report::failure_location(project_root, case)
    }

    fn scaffold_files(&self, spec: &ScaffoldSpec) -> Option<Vec<(PathBuf, String)>> {
        scaffold::scaffold_files(spec)
    }

    fn run_targets(
        &self,
        language_id: &str,
        tree: &tree_sitter::Tree,
        source: &str,
        file: &Path,
    ) -> Vec<RunTarget> {
        let file_stem = file.file_stem().map(|s| s.to_string_lossy()).unwrap_or_default();
        let mut targets = main_entry::main_entries(tree, source, language_id, &file_stem);
        targets.extend(test_entry::test_targets(tree, source, language_id));
        targets
    }

    fn file_test_filter(&self, _file: &Path, targets: &[RunTarget]) -> Option<String> {
        test_entry::file_filter(targets)
    }

    fn http_routes(&self, language_id: &str, tree: &tree_sitter::Tree, source: &str) -> Vec<HttpRoute> {
        http_routes::http_routes(tree, source, language_id)
    }

    fn enclosing_type(
        &self,
        language_id: &str,
        tree: &tree_sitter::Tree,
        source: &str,
        byte: usize,
    ) -> Option<TypeDeclaration> {
        code_model::enclosing_type(language_id, tree, source, byte)
    }

    fn supertype(&self, language_id: &str, tree: &tree_sitter::Tree, source: &str, type_name: &str) -> Option<String> {
        code_model::supertype(language_id, tree, source, type_name)
    }

    fn languages_read_by(&self, language_id: &str) -> Vec<LanguageId> {
        match language_id {
            JAVA => vec![KOTLIN.to_string()],
            KOTLIN => vec![JAVA.to_string()],
            _ => Vec::new(),
        }
    }

    fn type_members(
        &self,
        reader: &str,
        language_id: &str,
        tree: &tree_sitter::Tree,
        source: &str,
        type_name: &str,
        view: MemberView,
    ) -> Vec<TypeMember> {
        let mut members = across_languages::type_members(reader, language_id, tree, source, type_name, view);
        // An override is written out, so it keeps the packages; a list is read.
        if view != MemberView::Overridable {
            for member in &mut members {
                member.type_text = type_signature::without_packages(&member.type_text);
            }
        }
        members
    }

    fn receiver_type(
        &self,
        language_id: &str,
        tree: &tree_sitter::Tree,
        source: &str,
        byte: usize,
        receiver: &str,
    ) -> Option<ReceiverType> {
        code_model::receiver_type(language_id, tree, source, byte, receiver)
    }

    fn member_type(
        &self,
        reader: &str,
        language_id: &str,
        tree: &tree_sitter::Tree,
        source: &str,
        type_name: &str,
        step: &MemberStep,
    ) -> Option<ReceiverType> {
        across_languages::member_type(reader, language_id, tree, source, type_name, step)
    }

    fn member_depends_on_arguments(
        &self,
        language_id: &str,
        tree: &tree_sitter::Tree,
        source: &str,
        type_name: &str,
        step: &MemberStep,
    ) -> bool {
        across_languages::member_depends_on_arguments(language_id, tree, source, type_name, step)
    }

    fn supertypes(&self, language_id: &str, tree: &tree_sitter::Tree, source: &str, type_name: &str) -> Vec<ReceiverType> {
        code_model::supertypes(language_id, tree, source, type_name)
    }

    fn free_members(&self, language_id: &str, path: &Path, tree: &tree_sitter::Tree, source: &str) -> Vec<FreeMember> {
        free_members::free_members(language_id, path, tree, source)
    }

    fn may_have_free_members(&self, language_id: &str, source: &str) -> bool {
        language_id != KOTLIN || free_members::may_have_any(source)
    }

    fn declared_types(&self, language_id: &str, path: &Path, source: &str) -> Vec<FreeMember> {
        declared_types::declared_types(language_id, path, source)
    }

    fn name_site(&self, language_id: &str, tree: &tree_sitter::Tree, source: &str, byte: usize) -> Option<fg_extension::NameSite> {
        name_site::name_site(language_id, tree, source, byte)
    }

    fn types_in_use(&self, language_id: &str, tree: &tree_sitter::Tree, source: &str) -> Vec<fg_extension::TypeInUse> {
        types_in_use::types_in_use(language_id, tree, source)
    }

    fn described_function(&self, language_id: &str, described: &str) -> Option<TypeMember> {
        (language_id == KOTLIN).then(|| kotlin_members::described_function(described))?
    }

    fn hands_down_statics(&self, language_id: &str) -> bool {
        language_id == JAVA
    }

    fn import_aliases(&self, language_id: &str, tree: &tree_sitter::Tree, source: &str) -> Vec<(String, String)> {
        imports::import_aliases(tree.root_node(), source, language_id)
    }

    fn declared_lambda(&self, language_id: &str, tree: &tree_sitter::Tree, source: &str, member: &TypeMember) -> Option<TakenLambda> {
        code_model::declared_lambda(language_id, tree, source, member)
    }

    fn this_in_function(&self, language_id: &str, tree: &tree_sitter::Tree, source: &str, at: usize) -> Option<ReceiverType> {
        code_model::this_in_function(language_id, tree, source, at)
    }

    fn declared_names(&self, language_id: &str, tree: &tree_sitter::Tree, source: &str, byte: usize) -> Option<Vec<String>> {
        declared_names::declared_names(language_id, tree, source, byte)
    }

    fn parameter_of_type(&self, language_id: &str, type_name: &str) -> Vec<String> {
        if language_id == KOTLIN { declared_names::kotlin_parameters_of(type_name) } else { Vec::new() }
    }

    fn extended_type(
        &self,
        language_id: &str,
        member: &FreeMember,
        types: &[String],
        up_from: &dyn Fn(&str) -> Vec<String>,
    ) -> Option<usize> {
        (language_id == KOTLIN).then(|| free_members::extended_type(member, types, up_from))?
    }

    fn extending_member(&self, language_id: &str, member: &FreeMember, types: &[String]) -> Option<TypeMember> {
        (language_id == KOTLIN).then(|| free_members::extending_member(member, types))?
    }

    fn free_member_type(
        &self,
        language_id: &str,
        tree: &tree_sitter::Tree,
        source: &str,
        member: &FreeMember,
        step: &MemberStep,
        types: &[String],
    ) -> Option<ReceiverType> {
        free_members::free_member_type(language_id, tree, source, member, step, types)
    }

    fn free_member_depends_on_arguments(
        &self,
        language_id: &str,
        tree: &tree_sitter::Tree,
        source: &str,
        member: &FreeMember,
        step: &MemberStep,
    ) -> bool {
        free_members::free_member_depends_on_arguments(language_id, tree, source, member, step)
    }

    fn argument_type(
        &self,
        language_id: &str,
        tree: &tree_sitter::Tree,
        source: &str,
        range: std::ops::Range<usize>,
    ) -> Option<ReceiverType> {
        code_model::argument_type(language_id, tree, source, range)
    }

    fn implicit_receivers(&self, language_id: &str, tree: &tree_sitter::Tree, source: &str, byte: usize) -> Vec<ReceiverType> {
        implicit_receivers::implicit_receivers(language_id, tree, source, byte)
    }

    fn receivers_around(&self, language_id: &str, tree: &tree_sitter::Tree, source: &str, byte: usize) -> Vec<ReceiverType> {
        implicit_receivers::receivers_around(language_id, tree, source, byte)
    }

    fn member_extensions(&self, language_id: &str, tree: &tree_sitter::Tree, source: &str, type_name: &str) -> Vec<FreeMember> {
        free_members::member_extensions(language_id, tree, source, type_name)
    }

    fn call_targets(&self, language_id: &str, tree: &tree_sitter::Tree, source: &str, start: usize) -> Vec<CallTarget> {
        call_targets::call_targets(language_id, tree, source, start)
    }

    fn extension_targets(&self, language_id: &str, tree: &tree_sitter::Tree, source: &str, byte: usize) -> Vec<Vec<CallTarget>> {
        extension_targets::extension_targets(language_id, tree, source, byte)
    }

    fn parameter_text(&self, language_id: &str, type_text: &str, name: &str) -> Option<String> {
        call_targets::parameter_text(language_id, type_text, name)
    }

    fn written_type(
        &self,
        language_id: &str,
        tree: &tree_sitter::Tree,
        source: &str,
        written: &str,
        view: MemberView,
    ) -> Option<ReceiverType> {
        code_model::written_type(language_id, tree, source, written, view)
    }

    fn type_library(&self, project_root: &Path, classpath: &[PathBuf]) -> Option<std::sync::Arc<dyn TypeLibrary>> {
        // Lombok's members are told by what a library is, and by this.
        lombok_config::open(project_root);
        Some(std::sync::Arc::new(JvmLibrary::open(project_root, classpath, installed_jdk_homes)?))
    }

    fn debug_variable_path(
        &self,
        language_id: &str,
        tree: &tree_sitter::Tree,
        source: &str,
        byte: usize,
        paused_byte: usize,
    ) -> Option<DebugVariablePath> {
        debug_variables::debug_variable_path(language_id, tree, source, byte, paused_byte)
    }

    fn debug_element_count(&self, language_id: &str, kind: &str, elements: usize, name: &str) -> Option<String> {
        debug_variables::element_count(language_id, kind, elements, name)
    }

    fn debug_source_names(&self, language_id: &str, path: &Path, source: &str) -> Vec<String> {
        debug_stand_in::source_names(language_id, path, source)
    }

    fn debug_stand_in(&self, language_id: &str, path: &Path, source: &str) -> Option<String> {
        debug_stand_in::stand_in(language_id, path, source)
    }

    fn debug_variable_name(&self, language_id: &str, name: &str) -> Option<String> {
        debug_stand_in::variable_name(language_id, name)
    }

    fn generates_code(&self, language_id: &str) -> bool {
        language_id == JAVA
    }

    fn types_with_fields(&self, language_id: &str, tree: &tree_sitter::Tree, source: &str) -> Vec<TypeFields> {
        code_model::types_with_fields(language_id, tree, source)
    }

    fn generate_code(&self, language_id: &str, request: CodeGeneration<'_>, indent_unit: &str) -> Option<String> {
        self.generates_code(language_id).then(|| codegen::generate(request, indent_unit))
    }

    fn run_analyzer(&self, analyzer_id: &str, run: &AnalyzerRun) -> Result<Vec<AnalyzerFinding>, String> {
        analyzers::run(analyzer_id, run)
    }

    fn profiler_command(&self, profiler_id: &str, launcher: &Path, request: &ProfileRequest) -> Option<CommandSpec> {
        profiler::command(profiler_id, launcher, request)
    }

    fn doc_stub(&self, language_id: &str, tree: &tree_sitter::Tree, source: &str, byte: usize) -> Option<DocStub> {
        doc_stub::doc_stub(tree, source, language_id, byte)
    }

    fn snippets(&self, language_id: &str) -> Vec<Snippet> {
        snippets::snippets(language_id)
    }

    fn keywords(&self, language_id: &str) -> Vec<String> {
        snippets::keywords(language_id)
    }

    fn project_fixes(&self, language_id: &str, _project_root: &Path, file: &Path, source: &str, byte: usize) -> Vec<ProjectFix> {
        missing_dependency::fixes(language_id, file, source, byte)
    }

    fn failed_build_fixes(&self, _tool_id: &str, project_root: &Path, problems: &[BuildProblem]) -> Vec<ProjectFix> {
        unprocessed_lombok::fixes(project_root, problems)
    }

    fn apply_project_fix(&self, fix: &ProjectFix, text: &str) -> Option<String> {
        missing_dependency::apply(fix, text).or_else(|| unprocessed_lombok::apply(fix, text))
    }

    fn annotation_candidates(&self, language_id: &str) -> Vec<ImportCandidate> {
        annotations::candidates(language_id)
    }

    fn annotation_meant(&self, language_id: &str, source: &str, at: usize) -> Option<ImportCandidate> {
        annotations::meant(language_id, source, at)
    }

    fn import_edit(
        &self,
        language_id: &str,
        tree: &tree_sitter::Tree,
        source: &str,
        qualified_name: &str,
    ) -> Option<ImportEdit> {
        imports::import_edit(tree, source, language_id, qualified_name)
    }

    fn new_file_template(&self, language_id: &str, project_root: &Path, file_path: &Path) -> Option<String> {
        boilerplate::generate(language_id, project_root, file_path)
    }

    fn debug_attach_arguments(&self, adapter_id: &str, attach: &DebugAttach) -> Option<String> {
        (adapter_id == "java").then(|| java_debug_attach_arguments(attach))
    }

    fn debug_exception_settings(&self, adapter_id: &str, chosen: &ExceptionChoice) -> Option<ServerCommand> {
        (adapter_id == "java").then(|| debug_exceptions::settings(chosen))
    }

    fn debug_log_message(&self, adapter_id: &str, message: &str) -> Option<String> {
        (adapter_id == "java").then(|| java_debug_log_message(message))
    }

    fn project_release(&self, project_root: &Path) -> Option<ProjectRelease> {
        java_release::detect(project_root)
    }

    fn config_properties(&self, project_root: &Path, build_tool: &BuildToolHandle) -> Vec<ConfigProperty> {
        config_metadata::properties_for_project(project_root, build_tool)
    }
}

/// Java's node vocabulary. Declarations for sticky scroll, bodies and block
/// comments for folding, `import_declaration` for folding an import block as
/// a unit — every name taken from `tree-sitter-java`'s own parse output.
fn java_node_kinds() -> NodeKinds {
    NodeKinds {
        scopes: names(&[
            "class_declaration",
            "interface_declaration",
            "enum_declaration",
            "record_declaration",
            "annotation_type_declaration",
            "method_declaration",
            "constructor_declaration",
        ]),
        foldable: names(&[
            "class_body",
            "interface_body",
            "enum_body",
            "annotation_type_body",
            "constructor_body",
            "block", // method and control-flow bodies
            "block_comment",
        ]),
        import: Some("import_declaration".to_string()),
    }
}

/// Kotlin's, verified against `tree-sitter-kotlin-ng` 1.1.0's real parse
/// output rather than assumed from the Java grammar: `class_body` covers
/// class/interface/object bodies alike (interface and object declarations
/// reuse `class_declaration`/`class_body`, distinguished only by keyword),
/// `enum_class_body` is the one exception with its own kind, `block` is
/// method *and* control-flow bodies alike (a `function_body` node wraps a
/// `block` at the exact same span, so folding `block` covers both without a
/// second redundant entry), and `block_comment` covers regular comments and
/// KDoc alike.
///
/// No scopes yet: sticky scroll's Kotlin vocabulary still has to be derived
/// from the grammar's own `node-types.json` the same way these were, and a
/// guess copied from Java would pin the wrong lines.
fn kotlin_node_kinds() -> NodeKinds {
    NodeKinds {
        scopes: Vec::new(),
        foldable: names(&["class_body", "enum_class_body", "block", "block_comment"]),
        import: Some("import".to_string()),
    }
}

fn names(kinds: &[&str]) -> Vec<String> {
    kinds.iter().map(|k| (*k).to_string()).collect()
}

fn language(id: &str, display_name: &str, extension: &str) -> LanguageContribution {
    LanguageContribution {
        id: LanguageId::from(id),
        display_name: display_name.to_string(),
        file_extensions: vec![extension.to_string()],
        filename_patterns: Vec::new(),
        // Java and Kotlin alike.
        comments: CommentTokens::c_style(),
    }
}

// ──────────────────────────────────────────────────────────────────────────
// jdt.ls startup

/// How long a jdt.ls start that may still change on its own (no JDK found
/// yet, or Lombok declared but not downloaded yet) is reused before it is
/// worked out again.
const JDTLS_START_RECHECK: std::time::Duration = std::time::Duration::from_secs(10);

/// The last jdt.ls start worked out, and what it was worked out from.
struct CachedJdtlsStart {
    inputs: String,
    checked_at: std::time::Instant,
    /// Whether this start can change without `inputs` changing: an error
    /// (a JDK installed since), or a Lombok jar that was not cached yet.
    provisional: bool,
    start: Result<ResolvedServerStart, String>,
}

/// The core asks for a server's start every frame (`LspState::sync`), and
/// working out jdt.ls' runs `java -version` (about 25 ms) and reads build
/// files, so the answer is kept until what it depends on changes.
static JDTLS_START: std::sync::Mutex<Option<CachedJdtlsStart>> = std::sync::Mutex::new(None);

fn resolve_jdtls(ctx: &ServerStartContext) -> Result<ResolvedServerStart, String> {
    let inputs = jdtls_start_inputs(ctx);
    let mut cache = JDTLS_START.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let reusable = cache.as_ref().is_some_and(|cached| {
        cached.inputs == inputs && !(cached.provisional && cached.checked_at.elapsed() >= JDTLS_START_RECHECK)
    });
    if !reusable {
        let (start, provisional) = match resolve_jdtls_java(&ctx.runtime_home) {
            Ok(java) => {
                let lombok = ctx
                    .project_root
                    .as_deref()
                    .map_or(lombok::LombokAgent::NotUsed, lombok::lombok_agent);
                let provisional = lombok == lombok::LombokAgent::Missing;
                let lombok_jar = match &lombok {
                    lombok::LombokAgent::Found(jar) => Some(jar.as_path()),
                    _ => None,
                };
                let settings = ctx.project_root.as_deref().map(java_settings::JavaSettings::load).unwrap_or_default();
                (Ok(jdtls_start(ctx, &java, &debug_plugin_bundles(ctx), lombok_jar, &settings)), provisional)
            }
            Err(e) => (Err(e), true),
        };
        *cache = Some(CachedJdtlsStart {
            inputs,
            checked_at: std::time::Instant::now(),
            provisional,
            start,
        });
    }
    cache.as_ref().map_or_else(|| Err("jdt.ls start not resolved".to_string()), |cached| cached.start.clone())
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
fn jdtls_start(
    ctx: &ServerStartContext,
    java: &Path,
    debug_bundles: &[String],
    lombok_jar: Option<&Path>,
    settings: &java_settings::JavaSettings,
) -> ResolvedServerStart {
    let mut args = vec!["--java-executable".to_string(), java.display().to_string()];
    if let Some(jar) = lombok_jar {
        args.push(format!("--jvm-arg=-javaagent:{}", jar.display()));
    }
    if let Some(root) = &ctx.project_root {
        args.extend(settings.jdtls_workspace_args(root, lombok_jar.is_some()));
    }
    let lombok_key = lombok_jar.map(|jar| jar.display().to_string()).unwrap_or_default();
    ResolvedServerStart {
        binary: PathBuf::from(ctx.configured_binary.trim()),
        args,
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

fn jdtls_initialization_options(
    ctx: &ServerStartContext,
    debug_bundles: &[String],
    settings: &java_settings::JavaSettings,
) -> String {
    let mut java = serde_json::json!({
        "configuration": { "runtimes": jdtls_runtimes(ctx, settings) },
        "completion": { "favoriteStaticMembers": FAVORITE_STATIC_MEMBERS },
        // Off by default: it then offers `textDocument/signatureHelp` and
        // answers nothing.
        "signatureHelp": { "enabled": true },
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
fn jdtls_runtimes(ctx: &ServerStartContext, settings: &java_settings::JavaSettings) -> Vec<serde_json::Value> {
    let mut runtimes = ctx.installed_runtimes.clone();
    let chosen = settings
        .jdk
        .as_ref()
        .and_then(|home| Some((home.clone(), java_settings::jdk_major(home)?)));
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
fn merge_json(into: &mut serde_json::Value, extra: serde_json::Value) {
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

/// `message` with the text around its `{expression}`s escaped: java-debug
/// pastes it unescaped into a Java string literal, and into a format string
/// when it has any expression (`String.format("i is %s",(i))`).
fn java_debug_log_message(message: &str) -> String {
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

/// The `attach` arguments java-debug takes. No `projectName`: the name jdt.ls
/// gave a project is its artifact's or module's, which the editor does not
/// know, and without one java-debug looks sources up in every project.
fn java_debug_attach_arguments(attach: &DebugAttach) -> String {
    serde_json::json!({
        "type": "java",
        "request": "attach",
        "name": "FoxGarden",
        "hostName": attach.host,
        "port": attach.port,
        "sourcePaths": attach.source_roots,
        // What compiled Kotlin calls to check its parameters: a step into a
        // function would end in there.
        "stepFilters": { "skipClasses": ["kotlin.jvm.internal.*"] },
    })
    .to_string()
}

/// The JVM option that makes a program connect to a debugger on
/// `127.0.0.1:port` before its first line and wait there to be resumed.
/// `server=n` (the JVM dials out) because a listening JVM's port has to be
/// guessed beforehand and says it is ready only on its own output, which
/// Surefire holds back until the tests start.
pub(crate) fn jdwp_agent(port: u16) -> String {
    format!("-agentlib:jdwp=transport=dt_socket,server=n,suspend=y,address=127.0.0.1:{port}")
}

/// Checks that `java_home` (or auto-detected JVM) satisfies jdt.ls' Java 21
/// minimum and returns the `java` executable path to pass via
/// `--java-executable`.
fn resolve_jdtls_java(java_home: &str) -> Result<PathBuf, String> {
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

fn java_command(java_home: &str) -> PathBuf {
    let home = if java_home.trim().is_empty() {
        std::env::var_os("JAVA_HOME").map(PathBuf::from)
    } else {
        Some(PathBuf::from(java_home.trim()))
    };
    match home {
        Some(home) => home.join("bin").join("java"),
        None => PathBuf::from("java"),
    }
}

fn detect_major_version_at(java: &Path) -> Result<u32, String> {
    let output = Command::new(java)
        .arg("-version")
        .output()
        .map_err(|e| format!("couldn't run {}: {e}", java.display()))?;
    let banner = String::from_utf8_lossy(&output.stderr);
    java_major_version(&banner).ok_or_else(|| {
        format!("couldn't read a version out of `{} -version`", java.display())
    })
}

fn java_major_version(version_output: &str) -> Option<u32> {
    let quoted = version_output.split('"').nth(1)?;
    let mut parts = quoted.split(['.', '_', '-', '+']);
    let first = parts.next()?;
    if first == "1" {
        parts.next()?.parse().ok()
    } else {
        first.parse().ok()
    }
}

fn debug_plugin_bundles(ctx: &ServerStartContext) -> Vec<String> {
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
fn find_debug_plugin_jar(jdtls_launcher: &Path, legacy: Option<&Path>) -> Option<PathBuf> {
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

// ──────────────────────────────────────────────────────────────────────────
// Kotlin Language Server startup

fn resolve_kotlin_ls(ctx: &ServerStartContext) -> Result<ResolvedServerStart, String> {
    let binary = PathBuf::from(ctx.configured_binary.trim());
    ensure_kotlin_stdlib_override_for(&binary);
    Ok(ResolvedServerStart {
        binary,
        args: Vec::new(),
        initialization_options: Some("{}".to_string()),
        restart_key: String::new(),
    })
}

fn ensure_kotlin_stdlib_override_for(binary: &Path) {
    let root = match xdg_config_root() {
        Ok(root) => root,
        Err(e) => {
            eprintln!("kotlin-language-server stdlib override: {e}");
            return;
        }
    };
    if let Err(e) = ensure_kotlin_stdlib_override(binary, &root) {
        eprintln!("kotlin-language-server stdlib override: {e}");
    }
}

fn ensure_kotlin_stdlib_override(binary: &Path, config_root: &Path) -> Result<(), String> {
    let lib_dir = binary
        .parent()
        .and_then(Path::parent)
        .map(|server_dir| server_dir.join("lib"))
        .ok_or_else(|| format!("couldn't find a lib/ directory next to {}", binary.display()))?;

    let jars = kotlin_stdlib_jars(&lib_dir)?;
    if jars.is_empty() {
        return Err(format!("no kotlin-stdlib*.jar found in {}", lib_dir.display()));
    }

    let script_path = kotlin_classpath_override_path(config_root);
    let script = kotlin_classpath_override_script(&jars);
    if std::fs::read_to_string(&script_path).ok().as_deref() == Some(script.as_str()) {
        return Ok(());
    }

    if let Some(parent) = script_path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("couldn't create {}: {e}", parent.display()))?;
    }
    std::fs::write(&script_path, &script).map_err(|e| format!("couldn't write {}: {e}", script_path.display()))?;
    ensure_executable(&script_path)?;
    Ok(())
}

fn kotlin_stdlib_jars(lib_dir: &Path) -> Result<Vec<PathBuf>, String> {
    let entries = std::fs::read_dir(lib_dir).map_err(|e| format!("couldn't read {}: {e}", lib_dir.display()))?;
    let mut jars: Vec<PathBuf> = entries
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.path())
        .filter(|path| {
            let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
            name.starts_with("kotlin-stdlib")
                && name.ends_with(".jar")
                && !name.contains("-common")
                && !name.contains("-sources")
        })
        .collect();
    jars.sort();
    Ok(jars)
}

fn kotlin_classpath_override_path(config_root: &Path) -> PathBuf {
    let name = if cfg!(windows) { "classpath.bat" } else { "classpath" };
    config_root.join("kotlin-language-server").join(name)
}

fn kotlin_classpath_override_script(jars: &[PathBuf]) -> String {
    let separator = if cfg!(windows) { ';' } else { ':' };
    let joined = jars
        .iter()
        .map(|p| p.display().to_string())
        .collect::<Vec<_>>()
        .join(&separator.to_string());
    if cfg!(windows) {
        format!("@echo off\r\necho {joined}\r\n")
    } else {
        format!("#!/bin/sh\necho \"{joined}\"\n")
    }
}

fn xdg_config_root() -> Result<PathBuf, String> {
    if let Some(dir) = std::env::var_os("XDG_CONFIG_HOME") {
        return Ok(PathBuf::from(dir));
    }
    directories::UserDirs::new()
        .map(|dirs| dirs.home_dir().join(".config"))
        .ok_or_else(|| "couldn't determine a home directory".to_string())
}

// ──────────────────────────────────────────────────────────────────────────
// JDK discovery — background scan for the language server's runtime list

static INSTALLED_RUNTIMES: std::sync::OnceLock<std::sync::Mutex<Option<Vec<InstalledRuntime>>>> =
    std::sync::OnceLock::new();
static RUNTIME_SCAN_STARTED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

fn runtimes_cache() -> &'static std::sync::Mutex<Option<Vec<InstalledRuntime>>> {
    INSTALLED_RUNTIMES.get_or_init(|| std::sync::Mutex::new(None))
}

/// Non-blocking snapshot of the JDK scan result. Empty until the background
/// scan (started here on first call) completes.
fn installed_runtimes_snapshot() -> Vec<InstalledRuntime> {
    if let Some(found) = runtimes_cache().lock().ok().and_then(|c| c.clone()) {
        return found;
    }
    if !RUNTIME_SCAN_STARTED.swap(true, std::sync::atomic::Ordering::SeqCst) {
        std::thread::spawn(|| {
            let found = scan_installed_runtimes();
            if let Ok(mut cached) = runtimes_cache().lock() {
                *cached = Some(found);
            }
        });
    }
    Vec::new()
}

/// The home of every JDK found on this machine, `JAVA_HOME`'s and the one on
/// the `PATH` before the others, and those without a compiler last.
fn installed_jdk_homes() -> Vec<PathBuf> {
    let mut candidates = jdk_home_candidates(
        std::env::var_os("JAVA_HOME").map(PathBuf::from),
        java_on_path(),
        &jdk_search_roots(),
    );
    compilers_first(&mut candidates);
    candidates
}

fn scan_installed_runtimes() -> Vec<InstalledRuntime> {
    let candidates = installed_jdk_homes();
    let mut runtimes: Vec<InstalledRuntime> = Vec::new();
    for home in candidates {
        let Some(major) = java_major_at(&home) else {
            continue;
        };
        if runtimes.iter().any(|r| r.major == major) {
            continue;
        }
        runtimes.push(InstalledRuntime {
            major,
            name: execution_environment_name(major),
            path: home,
        });
    }
    runtimes
}

/// Moves the homes without a compiler (a JRE, as Linux distributions package
/// separately) behind the others, which keep their order: only one install per
/// release is kept, and a project cannot be built with a JRE.
fn compilers_first(homes: &mut [PathBuf]) {
    homes.sort_by_key(|home| !has_compiler(home));
}

fn has_compiler(home: &Path) -> bool {
    let bin = home.join("bin");
    bin.join("javac").is_file() || bin.join("javac.exe").is_file()
}

fn jdk_install(home: PathBuf, major: u32) -> fg_extension::RuntimeInstall {
    let label = if has_compiler(&home) { format!("Java {major}") } else { format!("Java {major} (JRE)") };
    fg_extension::RuntimeInstall {
        home,
        label,
        major_version: major,
    }
}

fn execution_environment_name(major: u32) -> String {
    match major {
        0..=5 => "J2SE-1.5".to_string(),
        6..=8 => format!("JavaSE-1.{major}"),
        _ => format!("JavaSE-{major}"),
    }
}

fn java_on_path() -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|dir| dir.join("java"))
        .find(|candidate| candidate.is_file())
        .and_then(|candidate| std::fs::canonicalize(candidate).ok())
}

fn jdk_search_roots() -> Vec<PathBuf> {
    let mut roots = vec![
        PathBuf::from("/usr/lib/jvm"),
        PathBuf::from("/usr/lib64/jvm"),
        PathBuf::from("/opt/java"),
        PathBuf::from("/Library/Java/JavaVirtualMachines"),
    ];
    if let Some(home) = directories::BaseDirs::new().map(|dirs| dirs.home_dir().to_path_buf()) {
        roots.push(home.join(".sdkman/candidates/java"));
        roots.push(home.join(".asdf/installs/java"));
        roots.push(home.join(".jdks"));
        roots.push(home.join("Library/Java/JavaVirtualMachines"));
    }
    #[cfg(windows)]
    {
        for program_files in [std::env::var_os("ProgramFiles"), std::env::var_os("ProgramFiles(x86)")]
            .into_iter()
            .flatten()
        {
            let base = PathBuf::from(program_files);
            roots.push(base.join("Java"));
            roots.push(base.join("Eclipse Adoptium"));
            roots.push(base.join("Amazon Corretto"));
            roots.push(base.join("Microsoft"));
            roots.push(base.join("Zulu"));
        }
    }
    roots
}

fn java_home_at(dir: &Path) -> Option<PathBuf> {
    [dir.to_path_buf(), dir.join("Contents").join("Home")]
        .into_iter()
        .find(|home| home.join("bin").join("java").is_file())
}

fn version_hint(name: &str) -> u32 {
    name.split(|c: char| !c.is_ascii_digit())
        .find(|part| !part.is_empty())
        .and_then(|part| part.parse().ok())
        .unwrap_or(0)
}

fn jdk_home_candidates(
    env_home: Option<PathBuf>,
    path_java: Option<PathBuf>,
    roots: &[PathBuf],
) -> Vec<PathBuf> {
    let mut candidates = Vec::new();
    candidates.extend(env_home);
    candidates.extend(path_java.and_then(|java| java.parent()?.parent().map(Path::to_path_buf)));

    for root in roots {
        let Ok(entries) = std::fs::read_dir(root) else {
            continue;
        };
        let mut installs: Vec<_> = entries
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| path.is_dir())
            .collect();
        installs.sort_by(|a, b| {
            let hint =
                |path: &Path| version_hint(&path.file_name().unwrap_or_default().to_string_lossy());
            hint(b).cmp(&hint(a)).then_with(|| b.file_name().cmp(&a.file_name()))
        });
        candidates.extend(installs);
    }

    let mut seen = std::collections::HashSet::new();
    candidates
        .iter()
        .filter_map(|candidate| java_home_at(candidate))
        .filter(|home| seen.insert(std::fs::canonicalize(home).unwrap_or_else(|_| home.clone())))
        .collect()
}

fn java_major_at(home: &Path) -> Option<u32> {
    detect_major_version_at(&home.join("bin").join("java")).ok()
}

// ──────────────────────────────────────────────────────────────────────────
// Shared utilities

fn lsp_cache_dir() -> Result<PathBuf, String> {
    let base = directories::ProjectDirs::from("", "", "foxgarden")
        .map(|dirs| dirs.data_local_dir().to_path_buf())
        .or_else(|| directories::BaseDirs::new().map(|dirs| dirs.data_local_dir().join("foxgarden")))
        .ok_or("could not resolve data dir")?;
    Ok(base.join("lsp"))
}

fn ensure_executable(path: &Path) -> Result<(), String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut perms = std::fs::metadata(path)
            .map_err(|e| format!("couldn't read {}: {e}", path.display()))?
            .permissions();
        perms.set_mode(perms.mode() | 0o111);
        std::fs::set_permissions(path, perms)
            .map_err(|e| format!("couldn't make {} executable: {e}", path.display()))?;
    }
    Ok(())
}

#[cfg(test)]
#[path = "lib_test.rs"]
mod lib_test;
