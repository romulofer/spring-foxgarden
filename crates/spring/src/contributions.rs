//! What the extension declares.

use fg_extension::{
    ArchiveKind, CompanionFile, ComponentMapContribution, Contributions, DebugAdapterContribution, DebugAdapterStart, FileIcon,
    GrammarContribution, GrammarSource, HostRuntime, InstallMethod, LanguageServerContribution, LatestVersionSource, LocalizedText, ServerInstall,
    VirtualDocuments,
};

use super::{JAVA, JDK, JDTLS, KOTLIN, KOTLIN_LANGUAGE_SERVER};
use crate::grammars::{java_node_kinds, kotlin_node_kinds, language};
use crate::server_pins::{
    JAVA_DEBUG_VSIX_ENTRY, JAVA_DEBUG_VSIX_SHA256, JAVA_DEBUG_VSIX_URL, JDTLS_SHA256, JDTLS_URL, JDTLS_VERSION,
    KOTLIN_LANGUAGE_SERVER_SHA256, KOTLIN_LANGUAGE_SERVER_URL, KOTLIN_LANGUAGE_SERVER_VERSION,
    java_debug_plugin_file_name,
};

/// The JVM jdt.ls itself requires to *run*.
pub(super) const JDTLS_MINIMUM_JDK: u32 = 21;

pub(super) fn everything_declared() -> Contributions {
    Contributions {
        script_interpreters: Vec::new(),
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
                source: GrammarSource::Builtin(crate::kotlin_grammar::LANGUAGE),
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
        analyzers: crate::analyzers::contributions(),
        profilers: crate::profiler::contributions(),
        // java-debug reads Java alone, but pauses in any class: Kotlin's
        // files get a stand-in (`debug_stand_in.rs`).
        debug_adapters: vec![DebugAdapterContribution {
            language_id: JAVA.to_string(),
            adapter_id: "java".to_string(),
            start: DebugAdapterStart::LanguageServer {
                command: "vscode.java.startDebugSession".to_string(),
                arguments: vec![crate::java_debugger::start_options()],
                projects: Some(fg_extension::ServerCommand { command: "java.project.listSourcePaths".to_string(), arguments: Vec::new() }),
            },
            also_debugs: vec![KOTLIN.to_string()],
            also_reads: Vec::new(),
            exception_filters: crate::debug_exceptions::filters(),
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
                    decompiled_mark: "// Source code is decompiled".to_string(),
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
                    method: InstallMethod::Archive {
                        download_url: JDTLS_URL.to_string(),
                        sha256: JDTLS_SHA256.to_string(),
                        kind: ArchiveKind::TarGz,
                        // The debugger runs inside jdt.ls as this bundle.
                        companions: vec![CompanionFile {
                            download_url: JAVA_DEBUG_VSIX_URL.to_string(),
                            sha256: JAVA_DEBUG_VSIX_SHA256.to_string(),
                            zip_entry: Some(JAVA_DEBUG_VSIX_ENTRY.to_string()),
                            file_name: java_debug_plugin_file_name(),
                        }],
                    },
                    launcher: vec!["bin".to_string(), "jdtls".to_string()],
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
                    method: InstallMethod::Archive {
                        download_url: KOTLIN_LANGUAGE_SERVER_URL.to_string(),
                        sha256: KOTLIN_LANGUAGE_SERVER_SHA256.to_string(),
                        kind: ArchiveKind::Zip,
                        companions: Vec::new(),
                    },
                    launcher: vec!["server".to_string(), "bin".to_string(), "kotlin-language-server".to_string()],
                    github_repo: "fwcd/kotlin-language-server".to_string(),
                    latest_version_source: LatestVersionSource::Releases,
                    note: "Downloads the server's own release (about 87 MB), checked against a pinned \
                           checksum. Needs a JDK 11 to 24 to run."
                        .to_string(),
                }),
            },
        ],
        build_tools: crate::build_tools::contributions(),
        runtimes: vec![fg_extension::RuntimeContribution {
            id: JDK.to_string(),
            display_name: "JDKs".to_string(),
            item_name: "JDK".to_string(),
            description: "JDKs registered here are available to target when analyzing or scaffolding a \
                          project at a specific Java version \u{2014} separate from the Java Home in \
                          Language Servers, which is only the JVM jdt.ls itself runs under."
                .to_string(),
        }],
        scaffolds: crate::scaffold::contributions(),
        http_route_languages: vec![JAVA.to_string(), KOTLIN.to_string()],
        component_maps: vec![ComponentMapContribution {
            language_ids: vec![JAVA.to_string(), KOTLIN.to_string()],
            name: vec![LocalizedText::new("en-US", "Spring Beans"), LocalizedText::new("pt-BR", "Beans do Spring")],
        }],
        type_library_languages: vec![JAVA.to_string(), KOTLIN.to_string()],
        type_library_files: vec![crate::lombok_config::FILE_NAME.to_string()],
        free_member_languages: vec![KOTLIN.to_string()],
        declared_type_languages: vec![JAVA.to_string(), KOTLIN.to_string()],
        completion_languages: Vec::new(),
        source_root_dir_names: vec!["java".to_string(), "kotlin".to_string()],
        workspace_edit_commands: vec!["java.apply.workspaceEdit".to_string()],
        save_actions: Vec::new(),
        project_settings: crate::java_settings::contributions(),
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
