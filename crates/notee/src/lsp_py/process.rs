use std::fs;
use std::path::{Path, PathBuf};

pub const PY_LSP_ENV: &str = "NOTEE_PY_LSP";

pub fn find_in_path(name: &str) -> Option<PathBuf> {
    if name.contains('/') {
        let path = PathBuf::from(name);
        return is_executable(&path).then_some(path);
    }
    let mut dirs: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|paths| std::env::split_paths(&paths).collect())
        .unwrap_or_default();
    if let Some(home) = std::env::var_os("HOME") {
        let local = PathBuf::from(home).join(".local/bin");
        if !dirs.contains(&local) {
            dirs.push(local);
        }
    }
    for dir in dirs {
        let candidate = dir.join(name);
        if is_executable(&candidate) {
            return Some(candidate);
        }
    }
    None
}

pub(crate) fn is_executable(path: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::metadata(path)
            .map(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
            .unwrap_or(false)
    }
    #[cfg(not(unix))]
    {
        path.is_file()
    }
}

/// Resolve the Python language server command. `NOTEE_PY_LSP` overrides
/// auto-detection (whitespace-separated command + args; empty disables it);
/// `--stdio` is appended when missing.
pub fn python_lsp_command() -> Option<Vec<String>> {
    if let Some(raw) = std::env::var_os(PY_LSP_ENV) {
        let mut parts: Vec<String> = raw
            .to_string_lossy()
            .split_whitespace()
            .map(str::to_string)
            .collect();
        if parts.is_empty() {
            return None;
        }
        if !parts.iter().any(|arg| arg == "--stdio") {
            parts.push("--stdio".to_string());
        }
        if let Some(path) = find_in_path(&parts[0]) {
            parts[0] = path.to_string_lossy().into_owned();
        }
        return Some(parts);
    }
    for name in ["basedpyright-langserver", "pyright-langserver"] {
        if let Some(path) = find_in_path(name) {
            return Some(vec![
                path.to_string_lossy().into_owned(),
                "--stdio".to_string(),
            ]);
        }
    }
    None
}
