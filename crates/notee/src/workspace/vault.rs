use std::collections::BTreeSet;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use notee_core::{NoteeError, Vault};

use super::model::Registry;
use super::paths::home_dir;

/// Note count and distinct collection count for an existing vault.
pub fn vault_meta(root: &Path) -> Option<(usize, usize)> {
    let vault = Vault::load(root).ok()?;
    let mut collections: BTreeSet<String> = vault
        .notes()
        .iter()
        .filter_map(|n| n.collection.as_deref())
        .map(str::trim)
        .filter(|c| !c.is_empty())
        .map(str::to_string)
        .collect();
    if let Ok(declared) = notee_core::load_declared_collections(root) {
        collections.extend(declared);
    }
    Some((vault.notes().len(), collections.len()))
}

/// Canonical directory path, rejecting missing paths and files.
pub fn resolve_vault_root(explicit: Option<&Path>) -> Result<PathBuf, NoteeError> {
    if let Some(root) = explicit {
        let canonical = fs::canonicalize(root)
            .map_err(|source| NoteeError::io(root.display().to_string(), source))?;
        if !canonical.is_dir() {
            return Err(NoteeError::Invalid(message!(
                "笔记库根路径不是目录：{}",
                "vault root is not a directory: {}",
                canonical.display()
            )));
        }
        return Ok(canonical);
    }
    if let Some(env_root) = env::var_os("NOTEE_ROOT") {
        return resolve_vault_root(Some(Path::new(&env_root)));
    }
    let cwd = env::current_dir().map_err(|source| NoteeError::io(".".to_string(), source))?;
    vault_ancestor(&cwd).ok_or_else(|| {
        NoteeError::Invalid(message!(
            "当前不在 NoteE 笔记库中（从 {} 向上未找到 .notee 标记），请使用 --root DIR 或设置 NOTEE_ROOT",
            "not inside a NoteE vault (no .notee marker found from {}); pass --root DIR or set NOTEE_ROOT",
            cwd.display()
        ))
    })
}

/// Nearest ancestor containing a `.notee` marker, canonicalized when possible.
pub fn vault_ancestor(start: &Path) -> Option<PathBuf> {
    start
        .ancestors()
        .find(|ancestor| ancestor.join(".notee").exists())
        .map(|ancestor| fs::canonicalize(ancestor).unwrap_or_else(|_| ancestor.to_path_buf()))
}

/// Workspaces a single CLI invocation applies to.
#[derive(Debug, Clone, Default)]
pub struct Scope {
    pub roots: Vec<PathBuf>,
    pub warnings: Vec<String>,
}

/// Every registered workspace that still exists on disk.
pub fn registered_scope() -> Result<Scope, NoteeError> {
    let registry = Registry::load_default()?;
    let entries = registry.entries();
    let mut roots = Vec::new();
    let mut warnings = Vec::new();
    for entry in &entries {
        if entry.valid {
            roots.push(fs::canonicalize(&entry.path).unwrap_or_else(|_| entry.path.clone()));
        } else {
            warnings.push(message!(
                "跳过不存在的工作区：{}",
                "Skipping missing workspace: {}",
                entry.path.display()
            ));
        }
    }
    if entries.is_empty() {
        warnings.push(
            tr!(
                "还没有登记任何工作区；用 `notee workspace add <路径>` 添加",
                "No workspaces registered. Use `notee workspace add <path>` to add one."
            )
            .to_string(),
        );
    }
    Ok(Scope { roots, warnings })
}

/// Resolve `--root` / `NOTEE_ROOT` / all registered workspaces.
///
/// Explicit `--root` always scopes to one vault. `NOTEE_ROOT` behaves like
/// `--root`. Otherwise every registered workspace is included; cwd inside a
/// vault does not narrow it.
pub fn resolve_scope(explicit_root: Option<&Path>) -> Result<Scope, NoteeError> {
    if explicit_root.is_some() || env::var_os("NOTEE_ROOT").is_some() {
        let root = resolve_vault_root(explicit_root)?;
        return Ok(Scope {
            roots: vec![root],
            warnings: Vec::new(),
        });
    }
    registered_scope()
}

pub(super) fn expand_tilde(path: &Path) -> PathBuf {
    if let Ok(rest) = path.strip_prefix("~") {
        if let Ok(home) = home_dir() {
            return if rest.as_os_str().is_empty() {
                home
            } else {
                home.join(rest)
            };
        }
    }
    path.to_path_buf()
}

/// Resolve a user-supplied workspace path (expanding `~` and relative paths),
/// optionally creating missing directories, and ensure a `.notee` marker exists.
/// Returns the canonical root plus whether a directory and/or marker was created.
pub fn prepare_workspace(
    path: &Path,
    create_missing: bool,
) -> Result<(PathBuf, bool, bool), NoteeError> {
    let path = expand_tilde(path);
    let path = if path.is_absolute() {
        path
    } else {
        env::current_dir()
            .map_err(|source| NoteeError::io(".".to_string(), source))?
            .join(path)
    };
    let created_dir = if path.is_dir() {
        false
    } else if path.exists() {
        return Err(NoteeError::Invalid(message!(
            "不是目录：{}",
            "Not a directory: {}",
            path.display()
        )));
    } else if create_missing {
        fs::create_dir_all(&path)
            .map_err(|source| NoteeError::io(path.display().to_string(), source))?;
        true
    } else {
        fs::canonicalize(&path)
            .map_err(|source| NoteeError::io(path.display().to_string(), source))?;
        false
    };
    let canonical = fs::canonicalize(&path)
        .map_err(|source| NoteeError::io(path.display().to_string(), source))?;
    if !canonical.is_dir() {
        return Err(NoteeError::Invalid(message!(
            "不是目录：{}",
            "Not a directory: {}",
            canonical.display()
        )));
    }
    let marker = canonical.join(".notee");
    let created_marker = if marker.exists() {
        false
    } else {
        fs::write(&marker, "")
            .map_err(|source| NoteeError::io(marker.display().to_string(), source))?;
        true
    };
    Ok((canonical, created_dir, created_marker))
}
