//! The language servers and the debugger installed: which version, from where,
//! with what checksum.

/// The pinned downloads of the language servers and the debug plugin
/// (`TECHNICAL_DEBT.md` #21: they used to be embedded through Git LFS). Each
/// SHA-256 is of exactly what its URL serves, checked against the archive
/// previously vendored.
pub(super) const JDTLS_VERSION: &str = "1.60.0";

pub(super) const JDTLS_URL: &str =
    "https://download.eclipse.org/jdtls/milestones/1.60.0/jdt-language-server-1.60.0-202606262232.tar.gz";

pub(super) const JDTLS_SHA256: &str = "e94c303d8198f977930803582738771fd18c52c5492878410bf222b1aa81ef1d";

pub(super) const KOTLIN_LANGUAGE_SERVER_VERSION: &str = "1.3.13";

pub(super) const KOTLIN_LANGUAGE_SERVER_URL: &str =
    "https://github.com/fwcd/kotlin-language-server/releases/download/1.3.13/server.zip";

pub(super) const KOTLIN_LANGUAGE_SERVER_SHA256: &str = "4fe7d71d087b307c7869036171bd9d8c6a4284cd7c25b89098b0a24eb2d9b6d2";

/// `com.microsoft.java.debug.plugin` is not on Maven Central past 0.53.1;
/// 0.53.2 ships inside `vscjava/vscode-java-debug` 0.59.0's `.vsix` on Open
/// VSX, so the pin is the `.vsix` and the jar one entry of it.
const JAVA_DEBUG_PLUGIN_VERSION: &str = "0.53.2";

pub(super) const JAVA_DEBUG_VSIX_URL: &str =
    "https://open-vsx.org/api/vscjava/vscode-java-debug/0.59.0/file/vscjava.vscode-java-debug-0.59.0.vsix";

pub(super) const JAVA_DEBUG_VSIX_SHA256: &str = "87627e24dbb5b01137decc0265f043cb08adad22af3c195f1ba39898dafb1588";

pub(super) const JAVA_DEBUG_VSIX_ENTRY: &str = "extension/server/com.microsoft.java.debug.plugin-0.53.2.jar";

/// The debug plugin's file name, beside jdt.ls in its install directory
/// (and, from builds that embedded it, in `lsp_cache_dir()`).
pub(super) fn java_debug_plugin_file_name() -> String {
    format!("java-debug-plugin-{JAVA_DEBUG_PLUGIN_VERSION}.jar")
}
