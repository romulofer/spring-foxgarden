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

mod across_languages;
mod analyzers;
mod annotations;
mod boilerplate;
mod beans;
mod branches;
pub mod build_tools;
mod call_targets;
mod call_types;
mod class_file;
mod class_names;
mod code_model;
mod codegen;
pub mod config_metadata;
mod constructors;
mod contributions;
pub mod coverage;
mod debug_exceptions;
mod debug_stand_in;
mod debug_variables;
mod debug_variables_kotlin;
mod declared_names;
mod declared_types;
mod doc_stub;
mod extension_targets;
mod facade;
mod fields;
pub mod free_members;
mod formatters;
mod function_types;
mod generated_types;
mod gradle;
mod grammars;
pub mod http_routes;
mod identifier_type;
mod implicit_receivers;
mod imported_functions;
mod import_site;
mod imports;
mod inferred_arguments;
mod installed_jdks;
mod jar_index;
mod java_debugger;
pub mod java_release;
mod java_settings;
mod java_sources;
mod jdtls;
mod jimage;
mod jvm_library;
mod kotlin_grammar;
mod kotlin_library;
mod kotlin_members;
mod kotlin_metadata;
mod kotlin_names;
mod kotlin_server;
mod kotlin_view;
mod lambda_names;
mod library_types;
mod local_jars;
mod lombok;
mod lombok_config;
mod lombok_members;
pub mod main_entry;
pub mod maven;
mod methods;
mod missing_dependency;
mod name_site;
mod profiler;
mod receiver_chain;
pub mod run;
pub mod scaffold;
mod server_pins;
mod snippets;
mod standalone;
mod static_members;
mod static_uses;
mod temp_path;
pub mod test_entry;
pub mod test_report;
mod type_names;
mod type_parameters;
mod type_rename;
mod type_signature;
mod types_around;
mod types_in_use;
mod unchecked;
mod unprocessed_lombok;
mod written_imports;
mod xml;

use std::path::{Path, PathBuf};
use std::time::SystemTime;

use fg_extension::{FoundClasspath, 
    AnalyzerFinding, AnalyzerRun, BuildProblem, BuildTask, BuildToolHandle, CURRENT_SCHEMA_VERSION, CallTarget,
    Capability, CodeGeneration, CommandSpec, ConfigProperty, Contributions, CoverageReport, DebugAttach, DebugTarget,
    DebugHeldField, DebugVariablePath, DocStub, ExceptionChoice, Extension, ExtensionManifest, FileComponents, FreeMember, HttpRoute, ImportCandidate,
    ImportEdit, InstalledRuntime, LanguageId, MemberStep, MemberView, ProfileRequest, FetchText, LibrarySearch, ProjectFix, ProjectRelease,
    ReceiverType, ResolvedServerStart, RunSpec, RunTarget, ScaffoldSpec, ServerCommand, ServerStartContext, Snippet,
    TakenLambda, TestCase, TestFailureLocation, TypeDeclaration, TypeFields, TypeLibrary, TypeMember,
};

use crate::jvm_library::JvmLibrary;

pub use build_tools::{GRADLE, MAVEN, STANDALONE};
use installed_jdks::{
    detect_major_version_at, installed_jdk_homes, installed_runtimes_snapshot, java_on_path, jdk_install,
    scan_installed_runtimes,
};
pub(crate) use java_debugger::jdwp_agent;
use java_debugger::{java_debug_address, java_debug_project, java_debug_attach_arguments, java_debug_log_message};
pub(crate) use jdtls::FAVORITE_STATIC_MEMBERS;
use jdtls::{resolve_jdtls, resolve_jdtls_java};
use kotlin_server::resolve_kotlin_ls;

use contributions::{JDTLS_MINIMUM_JDK, everything_declared};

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
        everything_declared()
    }

    fn installed_runtimes(&self) -> Vec<InstalledRuntime> {
        installed_runtimes_snapshot()
    }

    fn detect_runtime(&self, runtime_id: &str, home: &Path) -> Result<fg_extension::RuntimeInstall, String> {
        if runtime_id != JDK {
            return Err(format!("unknown runtime {runtime_id}"));
        }
        let major = detect_major_version_at(&home.join("bin").join(installed_jdks::JAVA))?;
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
            KOTLIN_LANGUAGE_SERVER => kotlin_server::jdk_for_the_server().map(|_| ()),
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

    fn run_tool(&self, project_root: &Path, entry_point: &str) -> Option<String> {
        standalone::runs(project_root, entry_point).then(|| STANDALONE.to_string())
    }

    fn compile_program(&self, tool_id: &str, project_root: &Path, run: &RunSpec) -> Option<Result<CommandSpec, String>> {
        (tool_id == STANDALONE).then(|| standalone::compile_command(project_root, run))
    }

    fn run_command(&self, tool_id: &str, project_root: &Path, run: &RunSpec) -> Option<Result<CommandSpec, String>> {
        if tool_id == STANDALONE {
            return Some(standalone::run_command(project_root, run, None));
        }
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
            DebugTarget::Program(run) if tool_id == STANDALONE => Some(standalone::run_command(project_root, run, Some(port))),
            DebugTarget::Program(run) => run::debug_command(tool_id, project_root, run, port),
            DebugTarget::Tests(filter) => build_tools::debug_test_command(tool_id, project_root, Some(filter), port),
            DebugTarget::AllTests => build_tools::debug_test_command(tool_id, project_root, None, port),
            DebugTarget::Task(_) => None,
        }
    }

    fn classes_dir(&self, tool_id: &str, project_root: &Path) -> Option<PathBuf> {
        build_tools::classes_dir(tool_id, project_root)
    }

    fn runtime_classpath(&self, tool_id: &str, project_root: &Path) -> Option<Result<Vec<PathBuf>, String>> {
        run::runtime_classpath(tool_id, project_root)
    }

    fn analysis_classpath(&self, tool_id: &str, project_root: &Path) -> FoundClasspath {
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
        coverage::results(tool_id, project_root)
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

    fn task_targets(&self, file: &Path, source: &str) -> Vec<RunTarget> {
        build_tools::task_targets(file, source)
    }

    fn with_project_settings(&self, project_root: &Path, command: CommandSpec) -> CommandSpec {
        build_tools::with_project_settings(project_root, command)
    }

    fn file_test_filter(&self, _file: &Path, targets: &[RunTarget]) -> Option<String> {
        test_entry::file_filter(targets)
    }

    fn http_routes(&self, language_id: &str, tree: &tree_sitter::Tree, source: &str) -> Vec<HttpRoute> {
        http_routes::http_routes(tree, source, language_id)
    }

    fn components(&self, language_id: &str, path: &Path, tree: &tree_sitter::Tree, source: &str) -> FileComponents {
        beans::components(language_id, path, tree, source)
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

    fn import_site(&self, language_id: &str, tree: &tree_sitter::Tree, source: &str, byte: usize) -> Option<fg_extension::ImportSite> {
        import_site::import_site(language_id, tree, source, byte)
    }

    fn types_in_use(&self, language_id: &str, tree: &tree_sitter::Tree, source: &str) -> Vec<fg_extension::TypeInUse> {
        types_in_use::types_in_use(language_id, tree, source)
    }

    fn written_imports(&self, language_id: &str, tree: &tree_sitter::Tree, source: &str) -> Vec<fg_extension::WrittenImport> {
        written_imports::written_imports(language_id, tree, source)
    }

    fn rename_type(&self, request: fg_extension::TypeRenameRequest) -> Option<Result<fg_extension::TypeRename, fg_extension::TypeRenameError>> {
        type_rename::rename_type(request)
    }

    fn uses_in_static_code(&self, language_id: &str, tree: &tree_sitter::Tree, source: &str) -> Vec<fg_extension::StaticUse> {
        static_uses::uses_in_static_code(language_id, tree, source)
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

    fn argument_name<'a>(&self, language_id: &str, argument: &'a str) -> Option<&'a str> {
        call_targets::argument_name(language_id, argument)
    }

    fn is_misread(&self, language_id: &str, source: &str, error: std::ops::Range<usize>) -> bool {
        language_id == KOTLIN && kotlin_grammar::is_misread(source, error)
    }

    fn is_made_by_the_build(&self, _language_id: &str, path: &Path, qualified_name: &str) -> bool {
        generated_types::is_made_by_the_build(path, qualified_name)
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

    fn library_search(&self, language_id: &str, _project_root: &Path, file: &Path, source: &str, byte: usize) -> Option<LibrarySearch> {
        missing_dependency::search(language_id, file, source, byte)
    }

    fn found_libraries(&self, search: &LibrarySearch, fetch: &FetchText) -> Result<Vec<ProjectFix>, String> {
        missing_dependency::found(search, fetch)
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

    fn formatter(&self, language_id: &str, project_root: &Path, file: &Path) -> Option<Result<CommandSpec, String>> {
        formatters::formatter(language_id, project_root, file)
    }

    fn new_file_template(&self, language_id: &str, project_root: &Path, file_path: &Path) -> Option<String> {
        boilerplate::generate(language_id, project_root, file_path)
    }

    fn debug_adapter_address(&self, adapter_id: &str, answer: &str) -> Option<fg_extension::DebugAdapterAddress> {
        (adapter_id == "java").then(|| java_debug_address(answer)).flatten()
    }

    fn debug_project_of(&self, adapter_id: &str, answer: &str, file: &Path) -> Option<String> {
        (adapter_id == "java").then(|| java_debug_project(answer, file)).flatten()
    }

    fn debug_attach_arguments(&self, adapter_id: &str, attach: &DebugAttach) -> Option<String> {
        (adapter_id == "java").then(|| java_debug_attach_arguments(attach))
    }

    fn debug_exception_settings(&self, adapter_id: &str, chosen: &ExceptionChoice) -> Option<ServerCommand> {
        (adapter_id == "java").then(|| debug_exceptions::settings(chosen))
    }

    fn debug_static_settings(&self, adapter_id: &str, chosen: &ExceptionChoice, shown: bool) -> Option<ServerCommand> {
        (adapter_id == "java").then(|| debug_exceptions::static_settings(chosen, shown))
    }

    fn debug_held_field(&self, language_id: &str, kind: &str) -> Option<DebugHeldField> {
        debug_variables::held_field(language_id, kind)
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

#[cfg(test)]
mod told_this_test;

#[cfg(test)]
mod test_classes;

#[cfg(test)]
#[path = "lib_test.rs"]
mod lib_test;
