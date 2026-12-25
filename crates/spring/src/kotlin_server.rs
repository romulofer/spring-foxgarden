//! How the Kotlin language server is started.

use std::path::{Path, PathBuf};

use fg_extension::{ResolvedServerStart, ServerStartContext};

// ──────────────────────────────────────────────────────────────────────────
// Kotlin Language Server startup

pub(super) fn resolve_kotlin_ls(ctx: &ServerStartContext) -> Result<ResolvedServerStart, String> {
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
// Shared utilities

pub(super) fn lsp_cache_dir() -> Result<PathBuf, String> {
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
