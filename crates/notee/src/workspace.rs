use std::collections::BTreeSet;
use std::env;
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use notee_core::{NoteeError, Vault};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::json;

pub const WORKSPACE_FORMAT_VERSION: u32 = 1;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkspaceConfig {
    #[serde(default)]
    pub version: u32,
    #[serde(default)]
    pub workspaces: Vec<String>,
}

impl Default for WorkspaceConfig {
    fn default() -> Self {
        Self {
            version: WORKSPACE_FORMAT_VERSION,
            workspaces: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkspaceState {
    #[serde(default)]
    pub version: u32,
    #[serde(default)]
    pub vaults: Vec<VaultState>,
}

impl Default for WorkspaceState {
    fn default() -> Self {
        Self {
            version: WORKSPACE_FORMAT_VERSION,
            vaults: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct VaultState {
    pub path: String,
    #[serde(default)]
    pub last_opened_ms: u64,
    #[serde(default)]
    pub notes: Option<usize>,
    #[serde(default)]
    pub collections: Option<usize>,
    /// `Some("")` records the 未收纳 tab; `None` means no preference yet.
    #[serde(default)]
    pub last_collection: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct WorkspaceEntry {
    pub path: PathBuf,
    pub last_opened_ms: u64,
    pub notes: Option<usize>,
    pub collections: Option<usize>,
    pub last_collection: Option<String>,
    pub valid: bool,
}

#[derive(Debug)]
pub struct Registry {
    config_path: PathBuf,
    state_path: PathBuf,
    pub config: WorkspaceConfig,
    pub state: WorkspaceState,
    /// Workspaces this process added and must not lose when saving on top of
    /// an externally updated registry file.
    local_added: BTreeSet<String>,
    /// Workspaces (and their state entries) this process removed; merged saves
    /// must not resurrect them from disk.
    local_removed: BTreeSet<String>,
    /// State entries this process modified; merged saves use local values for
    /// these paths and disk values for everything else.
    touched_state: BTreeSet<String>,
}

impl Registry {
    pub fn load_default() -> Result<Self, NoteeError> {
        Self::load_at(default_config_path()?, default_state_path()?)
    }

    pub fn load_at(config_path: PathBuf, state_path: PathBuf) -> Result<Self, NoteeError> {
        let config = read_config(&config_path)?;
        let state = read_state(&state_path)?;
        Ok(Self {
            config_path,
            state_path,
            config,
            state,
            local_added: BTreeSet::new(),
            local_removed: BTreeSet::new(),
            touched_state: BTreeSet::new(),
        })
    }

    /// Persist the registry by taking a lock, re-reading both files, and
    /// merging this process's local changes with any external edits made while
    /// it was running (for example `notee workspace add` while the TUI is
    /// open). Writes remain atomic (same-directory temp file + rename).
    /// Local change markers (`local_added`/`local_removed`/`touched_state`)
    /// are consumed only after both files are written successfully, so a
    /// later save (for example on TUI exit) cannot undo external removals.
    pub fn save(&mut self) -> Result<(), NoteeError> {
        let _config_lock = acquire_file_lock(&lock_path_for(&self.config_path))?;
        let _state_lock = acquire_file_lock(&lock_path_for(&self.state_path))?;

        let mut config = read_config(&self.config_path)?;
        for entry in &self.config.workspaces {
            if self.local_added.contains(entry) && !config.workspaces.contains(entry) {
                config.workspaces.push(entry.clone());
            }
        }
        config
            .workspaces
            .retain(|entry| !self.local_removed.contains(entry));
        config.version = WORKSPACE_FORMAT_VERSION;

        let mut state = read_state(&self.state_path)?;
        for entry in &self.state.vaults {
            if !self.touched_state.contains(&entry.path) {
                continue;
            }
            match state
                .vaults
                .iter_mut()
                .find(|existing| existing.path == entry.path)
            {
                Some(existing) => *existing = entry.clone(),
                None => state.vaults.push(entry.clone()),
            }
        }
        state
            .vaults
            .retain(|entry| !self.local_removed.contains(&entry.path));
        state.version = WORKSPACE_FORMAT_VERSION;
        let registered: BTreeSet<&str> = config.workspaces.iter().map(String::as_str).collect();
        state
            .vaults
            .retain(|entry| registered.contains(entry.path.as_str()));

        atomic_write_json(&self.config_path, &config)?;
        atomic_write_json(&self.state_path, &state)?;
        self.local_added.clear();
        self.local_removed.clear();
        self.touched_state.clear();
        Ok(())
    }

    pub fn add_workspace(&mut self, path: &Path) -> bool {
        let key = path.to_string_lossy().into_owned();
        if self.config.workspaces.contains(&key) {
            return false;
        }
        self.local_removed.remove(&key);
        self.local_added.insert(key.clone());
        self.config.workspaces.push(key);
        true
    }

    pub fn remove_workspace(&mut self, path: &Path) -> bool {
        let canonical = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        let targets: BTreeSet<PathBuf> = [path.to_path_buf(), canonical].into_iter().collect();
        let matches = |stored: &str| {
            let stored_path = PathBuf::from(stored);
            targets.contains(&stored_path)
                || fs::canonicalize(&stored_path).is_ok_and(|c| targets.contains(&c))
        };
        let removed_config: Vec<String> = self
            .config
            .workspaces
            .iter()
            .filter(|entry| matches(entry))
            .cloned()
            .collect();
        let removed_state: Vec<String> = self
            .state
            .vaults
            .iter()
            .filter(|entry| matches(&entry.path))
            .map(|entry| entry.path.clone())
            .collect();
        for entry in removed_config.iter().chain(removed_state.iter()) {
            self.local_added.remove(entry);
            self.local_removed.insert(entry.clone());
        }
        let before = self.config.workspaces.len();
        self.config.workspaces.retain(|entry| !matches(entry));
        self.state.vaults.retain(|entry| !matches(&entry.path));
        self.config.workspaces.len() != before
    }

    /// Register (if needed) and mark a workspace as most recently used.
    pub fn mark_used(&mut self, root: &Path) -> bool {
        let added = self.add_workspace(root);
        let metadata = vault_meta(root);
        let entry = self.state_mut(root);
        entry.last_opened_ms = now_ms();
        if let Some((notes, collections)) = metadata {
            entry.notes = Some(notes);
            entry.collections = Some(collections);
        }
        added
    }

    pub fn last_collection(&self, path: &Path) -> Option<String> {
        let key = path.to_string_lossy();
        self.state
            .vaults
            .iter()
            .find(|vault| vault.path == key)
            .and_then(|vault| vault.last_collection.clone())
    }

    fn state_mut(&mut self, path: &Path) -> &mut VaultState {
        let key = path.to_string_lossy().into_owned();
        self.touched_state.insert(key.clone());
        let index = match self.state.vaults.iter().position(|v| v.path == key) {
            Some(index) => index,
            None => {
                self.state.vaults.push(VaultState {
                    path: key,
                    ..VaultState::default()
                });
                self.state.vaults.len() - 1
            }
        };
        &mut self.state.vaults[index]
    }

    pub fn touch_open(&mut self, root: &Path, notes: usize, collections: usize, tab: &str) {
        let entry = self.state_mut(root);
        entry.last_opened_ms = now_ms();
        entry.notes = Some(notes);
        entry.collections = Some(collections);
        entry.last_collection = Some(tab.to_string());
    }

    pub fn record_progress(&mut self, root: &Path, notes: usize, collections: usize, tab: &str) {
        let entry = self.state_mut(root);
        entry.notes = Some(notes);
        entry.collections = Some(collections);
        entry.last_collection = Some(tab.to_string());
    }

    pub fn update_meta(&mut self, root: &Path, notes: usize, collections: usize) {
        let entry = self.state_mut(root);
        entry.notes = Some(notes);
        entry.collections = Some(collections);
    }

    pub fn fill_missing_metadata(&mut self) -> bool {
        let paths: Vec<PathBuf> = self.config.workspaces.iter().map(PathBuf::from).collect();
        let mut changed = false;
        for path in paths {
            let key = path.to_string_lossy();
            let needs = self
                .state
                .vaults
                .iter()
                .find(|v| v.path == key)
                .is_none_or(|v| v.notes.is_none() || v.collections.is_none());
            if needs {
                if let Some((notes, collections)) = vault_meta(&path) {
                    self.update_meta(&path, notes, collections);
                    changed = true;
                }
            }
        }
        changed
    }

    pub fn entries(&self) -> Vec<WorkspaceEntry> {
        let mut entries: Vec<WorkspaceEntry> = self
            .config
            .workspaces
            .iter()
            .map(|raw| {
                let v = self.state.vaults.iter().find(|v| v.path == *raw);
                WorkspaceEntry {
                    path: PathBuf::from(raw),
                    valid: Path::new(raw).is_dir(),
                    last_opened_ms: v.map_or(0, |v| v.last_opened_ms),
                    notes: v.and_then(|v| v.notes),
                    collections: v.and_then(|v| v.collections),
                    last_collection: v.and_then(|v| v.last_collection.clone()),
                }
            })
            .collect();
        entries.sort_by(|a, b| {
            b.last_opened_ms
                .cmp(&a.last_opened_ms)
                .then_with(|| a.path.cmp(&b.path))
        });
        entries
    }
}

fn read_json<T: DeserializeOwned + Default>(path: &Path) -> Result<T, NoteeError> {
    match fs::read_to_string(path) {
        Ok(text) => serde_json::from_str(&text)
            .map_err(|e| NoteeError::Invalid(format!("invalid {}: {e}", path.display()))),
        Err(source) if source.kind() == std::io::ErrorKind::NotFound => Ok(T::default()),
        Err(source) => Err(NoteeError::io(path.display().to_string(), source)),
    }
}

fn validate_version(path: &Path, version: u32) -> Result<(), NoteeError> {
    if version > WORKSPACE_FORMAT_VERSION {
        return Err(NoteeError::Invalid(format!(
            "unsupported version {version} in {} (only version {WORKSPACE_FORMAT_VERSION} is supported)",
            path.display()
        )));
    }
    Ok(())
}

fn read_config(path: &Path) -> Result<WorkspaceConfig, NoteeError> {
    let mut config: WorkspaceConfig = read_json(path)?;
    validate_version(path, config.version)?;
    config.version = WORKSPACE_FORMAT_VERSION;
    let mut seen = BTreeSet::new();
    config
        .workspaces
        .retain(|entry| !entry.is_empty() && seen.insert(entry.clone()));
    Ok(config)
}

fn read_state(path: &Path) -> Result<WorkspaceState, NoteeError> {
    let mut state: WorkspaceState = read_json(path)?;
    validate_version(path, state.version)?;
    state.version = WORKSPACE_FORMAT_VERSION;
    let mut seen = BTreeSet::new();
    state
        .vaults
        .retain(|vault| !vault.path.is_empty() && seen.insert(vault.path.clone()));
    Ok(state)
}

pub(crate) struct FileLock {
    _file: fs::File,
}

pub(crate) fn lock_path_for(path: &Path) -> PathBuf {
    let mut name = path
        .file_name()
        .map(|name| name.to_os_string())
        .unwrap_or_default();
    name.push(".lock");
    path.with_file_name(name)
}

pub(crate) fn acquire_file_lock(path: &Path) -> Result<FileLock, NoteeError> {
    let parent = path.parent().ok_or_else(|| {
        NoteeError::Invalid(format!("invalid workspace path: {}", path.display()))
    })?;
    fs::create_dir_all(parent)
        .map_err(|source| NoteeError::io(parent.display().to_string(), source))?;
    let file = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(path)
        .map_err(|source| NoteeError::io(path.display().to_string(), source))?;
    #[cfg(unix)]
    {
        use std::os::unix::io::AsRawFd;
        let rc = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX) };
        if rc != 0 {
            return Err(NoteeError::io(
                path.display().to_string(),
                std::io::Error::last_os_error(),
            ));
        }
    }
    Ok(FileLock { _file: file })
}

/// Try to take the same exclusive lock without blocking. Returns `Ok(None)`
/// when another process already holds it.
pub(crate) fn try_acquire_file_lock(path: &Path) -> Result<Option<FileLock>, NoteeError> {
    let parent = path.parent().ok_or_else(|| {
        NoteeError::Invalid(format!("invalid workspace path: {}", path.display()))
    })?;
    fs::create_dir_all(parent)
        .map_err(|source| NoteeError::io(parent.display().to_string(), source))?;
    let file = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(path)
        .map_err(|source| NoteeError::io(path.display().to_string(), source))?;
    #[cfg(unix)]
    {
        use std::os::unix::io::AsRawFd;
        let rc = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
        if rc != 0 {
            let error = std::io::Error::last_os_error();
            if error.kind() == std::io::ErrorKind::WouldBlock
                || error.raw_os_error() == Some(libc::EWOULDBLOCK)
            {
                return Ok(None);
            }
            return Err(NoteeError::io(path.display().to_string(), error));
        }
    }
    Ok(Some(FileLock { _file: file }))
}

pub fn home_dir() -> Result<PathBuf, NoteeError> {
    env::var_os("HOME")
        .filter(|home| !home.is_empty())
        .map(PathBuf::from)
        .ok_or_else(|| {
            NoteeError::Invalid(
                "HOME is not set; cannot locate the NoteE workspace registry".to_string(),
            )
        })
}

fn xdg_path(value: Option<&OsStr>, home: &Path, fallback: &str, name: &str) -> PathBuf {
    let base = value
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .unwrap_or_else(|| home.join(fallback));
    base.join("notee").join(name)
}

pub fn default_config_path() -> Result<PathBuf, NoteeError> {
    let home = home_dir()?;
    Ok(xdg_path(
        env::var_os("XDG_CONFIG_HOME").as_deref(),
        &home,
        ".config",
        "config.json",
    ))
}

pub fn default_state_path() -> Result<PathBuf, NoteeError> {
    Ok(default_state_dir()?.join("state.json"))
}

pub fn default_state_dir() -> Result<PathBuf, NoteeError> {
    let home = home_dir()?;
    let base = env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .unwrap_or_else(|| home.join(".local/state"));
    Ok(base.join("notee"))
}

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
            return Err(NoteeError::Invalid(format!(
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
        NoteeError::Invalid(format!(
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
            warnings.push(format!("跳过不存在的工作区：{}", entry.path.display()));
        }
    }
    if entries.is_empty() {
        warnings.push("还没有登记任何工作区；用 `notee workspace add <路径>` 添加".to_string());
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

fn expand_tilde(path: &Path) -> PathBuf {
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
        return Err(NoteeError::Invalid(format!("不是目录：{}", path.display())));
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
        return Err(NoteeError::Invalid(format!(
            "不是目录：{}",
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

fn print_json(payload: &serde_json::Value) -> Result<(), NoteeError> {
    let line = serde_json::to_string(payload)
        .map_err(|error| NoteeError::Invalid(format!("failed to serialize output: {error}")))?;
    println!("{line}");
    Ok(())
}

pub fn print_workspace_list(json_mode: bool) -> Result<(), NoteeError> {
    let registry = Registry::load_default()?;
    let entries = registry.entries();
    if json_mode {
        return print_json(&json!({
            "ok": true,
            "command": "workspace",
            "workspaces": entries,
        }));
    }
    if entries.is_empty() {
        eprintln!("notee: 还没有登记任何工作区；用 `notee workspace add <路径>` 添加");
        return Ok(());
    }
    for entry in &entries {
        println!("{}", entry.path.display());
    }
    for entry in entries.iter().filter(|entry| !entry.valid) {
        eprintln!("notee: 警告: 工作区目录不存在：{}", entry.path.display());
    }
    Ok(())
}

pub fn add_workspace_cli(path: &Path, json_mode: bool) -> Result<(), NoteeError> {
    let mut registry = Registry::load_default()?;
    let (canonical, _created_dir, created_marker) = prepare_workspace(path, false)?;
    let added = registry.add_workspace(&canonical);
    if let Some((notes, collections)) = vault_meta(&canonical) {
        registry.update_meta(&canonical, notes, collections);
    }
    registry.save()?;
    if json_mode {
        return print_json(&json!({
            "ok": true,
            "command": "workspace",
            "action": "add",
            "path": canonical.display().to_string(),
            "added": added,
            "created_marker": created_marker,
        }));
    }
    if added {
        if created_marker {
            println!(
                "已添加工作区（并创建 .notee 标记）：{}",
                canonical.display()
            );
        } else {
            println!("已添加工作区：{}", canonical.display());
        }
    } else {
        println!("工作区已在登记表中：{}", canonical.display());
    }
    Ok(())
}

pub fn remove_workspace_cli(path: &Path, json_mode: bool) -> Result<(), NoteeError> {
    let path = expand_tilde(path);
    let mut registry = Registry::load_default()?;
    if !registry.remove_workspace(&path) {
        return Err(NoteeError::Invalid(format!(
            "工作区不在登记表中：{}",
            path.display()
        )));
    }
    registry.save()?;
    if json_mode {
        return print_json(&json!({
            "ok": true,
            "command": "workspace",
            "action": "remove",
            "path": path.display().to_string(),
        }));
    }
    println!("已移出工作区：{}", path.display());
    Ok(())
}

pub(crate) fn atomic_write_json<T: Serialize>(path: &Path, value: &T) -> Result<(), NoteeError> {
    let parent = path.parent().ok_or_else(|| {
        NoteeError::Invalid(format!("invalid workspace path: {}", path.display()))
    })?;
    fs::create_dir_all(parent)
        .map_err(|source| NoteeError::io(parent.display().to_string(), source))?;
    let text = serde_json::to_string_pretty(value).map_err(|e| {
        NoteeError::Invalid(format!(
            "failed to serialize workspace file {}: {e}",
            path.display()
        ))
    })?;
    let tmp = parent.join(format!(".notee.tmp-{}", std::process::id()));
    fs::write(&tmp, format!("{text}\n"))
        .map_err(|source| NoteeError::io(tmp.display().to_string(), source))?;
    if let Err(source) = fs::rename(&tmp, path) {
        let _ = fs::remove_file(&tmp);
        return Err(NoteeError::io(path.display().to_string(), source));
    }
    Ok(())
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as u64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    fn make_vault(root: &Path) {
        fs::create_dir_all(root).unwrap();
        fs::write(root.join(".notee"), "").unwrap();
        fs::write(
            root.join("a.md"),
            "@property collection=\"学习\"\n\n# A\n\n正文\n",
        )
        .unwrap();
    }

    #[test]
    fn vault_meta_counts_declared_empty_collections() {
        let dir = tempdir().unwrap();
        let root = dir.path().join("vault");
        make_vault(&root);
        assert_eq!(vault_meta(&root), Some((1, 1)));
        notee_core::add_declared_collection(&root, "空合集").unwrap();
        assert_eq!(vault_meta(&root), Some((1, 2)));
        // Declaring a collection that notes already provide does not double count.
        notee_core::add_declared_collection(&root, "学习").unwrap();
        assert_eq!(vault_meta(&root), Some((1, 2)));
        fs::write(root.join(".notee-collections.json"), "{broken").unwrap();
        assert_eq!(vault_meta(&root), Some((1, 1)));
    }

    fn paths(dir: &Path) -> (PathBuf, PathBuf) {
        (
            dir.join("config/notee/config.json"),
            dir.join("state/notee/state.json"),
        )
    }

    #[test]
    fn loads_missing_files_as_empty_and_round_trips() {
        let dir = tempdir().unwrap();
        let (config, state) = paths(dir.path());
        let mut registry = Registry::load_at(config.clone(), state.clone()).unwrap();
        let vault = dir.path().join("vault");
        make_vault(&vault);
        assert!(registry.add_workspace(&vault));
        assert!(!registry.add_workspace(&vault));
        registry.touch_open(&vault, 1, 1, "学习");
        registry.save().unwrap();
        let entries = Registry::load_at(config, state).unwrap().entries();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].path, vault);
        assert_eq!(entries[0].last_collection.as_deref(), Some("学习"));
        assert!(entries[0].last_opened_ms > 0 && entries[0].valid);
    }

    #[test]
    fn opens_sort_mark_used_and_remove() {
        let dir = tempdir().unwrap();
        let (config, state) = paths(dir.path());
        let mut registry = Registry::load_at(config.clone(), state.clone()).unwrap();
        let a = dir.path().join("a");
        let b = dir.path().join("b");
        make_vault(&a);
        make_vault(&b);
        registry.add_workspace(&a);
        registry.add_workspace(&b);
        registry.touch_open(&a, 1, 1, "学习");
        std::thread::sleep(std::time::Duration::from_millis(5));
        registry.touch_open(&b, 1, 1, "");
        assert_eq!(registry.entries()[0].path, b);
        assert_eq!(vault_meta(&a), Some((1, 1)));

        let c = dir.path().join("c");
        make_vault(&c);
        std::thread::sleep(std::time::Duration::from_millis(5));
        assert!(registry.mark_used(&c));
        assert_eq!(registry.entries()[0].path, c);
        assert!(!registry.mark_used(&c));
        let entry = &registry.entries()[0];
        assert_eq!(entry.notes, Some(1));
        assert_eq!(entry.collections, Some(1));
        assert!(entry.last_opened_ms > 0);

        assert!(registry.remove_workspace(&c));
        assert!(!registry.remove_workspace(&c));
        assert!(registry.entries().iter().all(|entry| entry.path != c));
        assert!(registry
            .state
            .vaults
            .iter()
            .all(|entry| entry.path != c.to_string_lossy()));
    }

    #[test]
    fn xdg_path_ignores_relative_and_uses_fallback() {
        let h = Path::new("/home/tester");
        assert_eq!(
            xdg_path(Some(OsStr::new("/tmp/xdg")), h, ".config", "config.json"),
            PathBuf::from("/tmp/xdg/notee/config.json")
        );
        assert_eq!(
            xdg_path(Some(OsStr::new("rel")), h, ".config", "config.json"),
            PathBuf::from("/home/tester/.config/notee/config.json")
        );
        assert_eq!(
            xdg_path(None, h, ".config", "config.json"),
            PathBuf::from("/home/tester/.config/notee/config.json")
        );
    }

    #[test]
    fn prepare_workspace_creates_missing_dir_and_marker() {
        let dir = tempdir().unwrap();
        let missing = dir.path().join("fresh/nested");
        let (root, created_dir, created_marker) = prepare_workspace(&missing, true).unwrap();
        assert_eq!(
            root,
            fs::canonicalize(dir.path()).unwrap().join("fresh/nested")
        );
        assert!(created_dir);
        assert!(created_marker);
        assert!(root.join(".notee").exists());

        let existing = dir.path().join("existing");
        fs::create_dir_all(&existing).unwrap();
        let (root, created_dir, created_marker) = prepare_workspace(&existing, true).unwrap();
        assert_eq!(root, fs::canonicalize(dir.path()).unwrap().join("existing"));
        assert!(!created_dir);
        assert!(created_marker);

        let (_, created_dir, created_marker) = prepare_workspace(&existing, false).unwrap();
        assert!(!created_dir);
        assert!(!created_marker);

        let missing_cli = dir.path().join("does-not-exist");
        assert!(prepare_workspace(&missing_cli, false).is_err());
        let file = dir.path().join("file");
        fs::write(&file, "").unwrap();
        assert!(prepare_workspace(&file, true).is_err());
    }

    #[test]
    fn workspace_files_require_supported_version_and_write_one() {
        let dir = tempdir().unwrap();
        let (config, state) = paths(dir.path());
        fs::create_dir_all(config.parent().unwrap()).unwrap();
        fs::create_dir_all(state.parent().unwrap()).unwrap();
        fs::write(&config, "{\"workspaces\":[]}\n").unwrap();
        fs::write(&state, "{\"vaults\":[]}\n").unwrap();
        let mut registry = Registry::load_at(config.clone(), state.clone()).unwrap();
        assert_eq!(registry.config.version, 1);
        assert_eq!(registry.state.version, 1);
        registry.save().unwrap();
        let saved_config: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&config).unwrap()).unwrap();
        let saved_state: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&state).unwrap()).unwrap();
        assert_eq!(saved_config["version"], 1);
        assert_eq!(saved_state["version"], 1);

        fs::write(&config, "{\"version\":0,\"workspaces\":[]}\n").unwrap();
        fs::write(&state, "{\"version\":0,\"vaults\":[]}\n").unwrap();
        let mut registry = Registry::load_at(config.clone(), state.clone()).unwrap();
        registry.save().unwrap();
        let saved_config: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&config).unwrap()).unwrap();
        assert_eq!(saved_config["version"], 1);

        fs::write(&config, "{\"version\":99,\"workspaces\":[]}\n").unwrap();
        let err = Registry::load_at(config.clone(), state.clone()).unwrap_err();
        match err {
            NoteeError::Invalid(message) => {
                assert!(message.contains("version 99"), "message: {message}");
            }
            other => panic!("unexpected error: {other:#?}"),
        }

        fs::write(&config, "{\"version\":1,\"workspaces\":[]}\n").unwrap();
        fs::write(&state, "{\"version\":2,\"vaults\":[]}\n").unwrap();
        let err = Registry::load_at(config.clone(), state.clone()).unwrap_err();
        match err {
            NoteeError::Invalid(message) => {
                assert!(message.contains("version 2"), "message: {message}");
            }
            other => panic!("unexpected error: {other:#?}"),
        }
    }

    #[test]
    fn save_merges_external_workspace_and_state_changes() {
        let dir = tempdir().unwrap();
        let (config, state) = paths(dir.path());
        let a = dir.path().join("a");
        let c = dir.path().join("c");
        make_vault(&a);
        make_vault(&c);

        let mut long_running = Registry::load_at(config.clone(), state.clone()).unwrap();
        long_running.add_workspace(&a);
        long_running.touch_open(&a, 1, 1, "学习");
        long_running.save().unwrap();

        // Another process registers C and updates its state while we run.
        let mut external = Registry::load_at(config.clone(), state.clone()).unwrap();
        external.add_workspace(&c);
        external.touch_open(&c, 1, 1, "外部");
        external.save().unwrap();

        // Our save must keep C and its state while merging our own progress.
        long_running.record_progress(&a, 1, 1, "题型");
        long_running.save().unwrap();

        let saved = Registry::load_at(config.clone(), state.clone()).unwrap();
        let entries = saved.entries();
        assert_eq!(entries.len(), 2, "entries: {entries:?}");
        assert!(entries.iter().any(|entry| entry.path == a));
        assert!(entries.iter().any(|entry| entry.path == c));
        assert_eq!(saved.last_collection(&a).as_deref(), Some("题型"));
        assert_eq!(saved.last_collection(&c).as_deref(), Some("外部"));
        let raw: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&config).unwrap()).unwrap();
        assert_eq!(raw["version"], 1);
        let raw_state: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&state).unwrap()).unwrap();
        assert_eq!(raw_state["version"], 1);
    }

    #[test]
    fn save_preserves_external_removals_and_applies_local_removals() {
        let dir = tempdir().unwrap();
        let (config, state) = paths(dir.path());
        let a = dir.path().join("a");
        let b = dir.path().join("b");
        let c = dir.path().join("c");
        make_vault(&a);
        make_vault(&b);
        make_vault(&c);

        let mut seed = Registry::load_at(config.clone(), state.clone()).unwrap();
        seed.add_workspace(&a);
        seed.add_workspace(&b);
        seed.touch_open(&a, 1, 1, "A");
        seed.touch_open(&b, 1, 1, "B");
        seed.save().unwrap();

        let mut long_running = Registry::load_at(config.clone(), state.clone()).unwrap();
        let mut remover = Registry::load_at(config.clone(), state.clone()).unwrap();
        remover.remove_workspace(&b);
        remover.save().unwrap();

        // External removal of B must not be undone by our merged save.
        long_running.touch_open(&a, 1, 1, "A2");

        // Local removal of A plus external addition of C are both applied.
        long_running.remove_workspace(&a);
        let mut adder = Registry::load_at(config.clone(), state.clone()).unwrap();
        adder.add_workspace(&c);
        adder.touch_open(&c, 1, 1, "C");
        adder.save().unwrap();
        long_running.save().unwrap();

        let saved = Registry::load_at(config, state).unwrap();
        let entries = saved.entries();
        assert_eq!(entries.len(), 1, "entries: {entries:?}");
        assert_eq!(entries[0].path, c);
        assert_eq!(saved.last_collection(&c).as_deref(), Some("C"));
        assert!(saved.state.vaults.iter().all(|v| !v.path.ends_with("/a")));
        assert!(saved.state.vaults.iter().all(|v| !v.path.ends_with("/b")));
    }

    #[test]
    fn save_consumes_local_changes_so_later_saves_do_not_resurrect_removed_workspaces() {
        let dir = tempdir().unwrap();
        let (config, state) = paths(dir.path());
        let a = dir.path().join("a");
        make_vault(&a);

        let mut long_running = Registry::load_at(config.clone(), state.clone()).unwrap();
        long_running.add_workspace(&a);
        long_running.touch_open(&a, 1, 1, "学习");
        long_running.save().unwrap();

        // External removal while the process keeps running.
        let mut external = Registry::load_at(config.clone(), state.clone()).unwrap();
        assert!(external.remove_workspace(&a));
        external.save().unwrap();

        // A later save with no new local changes must not re-add A.
        long_running.save().unwrap();
        let saved = Registry::load_at(config.clone(), state.clone()).unwrap();
        assert!(saved.entries().is_empty(), "entries: {:?}", saved.entries());
        assert!(saved.state.vaults.is_empty());

        // Even if the long-running process touches A again after the external
        // removal, the final state is filtered to the final config.
        long_running.touch_open(&a, 1, 1, "复活?");
        long_running.save().unwrap();
        let saved = Registry::load_at(config, state).unwrap();
        assert!(saved.entries().is_empty(), "entries: {:?}", saved.entries());
        assert!(
            saved.state.vaults.is_empty(),
            "state: {:?}",
            saved.state.vaults
        );
    }

    #[test]
    fn save_prunes_touched_state_when_external_remove_wins() {
        let dir = tempdir().unwrap();
        let (config, state) = paths(dir.path());
        let a = dir.path().join("a");
        let b = dir.path().join("b");
        make_vault(&a);
        make_vault(&b);

        let mut seed = Registry::load_at(config.clone(), state.clone()).unwrap();
        seed.add_workspace(&a);
        seed.add_workspace(&b);
        seed.save().unwrap();

        let mut long_running = Registry::load_at(config.clone(), state.clone()).unwrap();
        let mut remover = Registry::load_at(config.clone(), state.clone()).unwrap();
        assert!(remover.remove_workspace(&a));
        remover.save().unwrap();

        // Touch A locally after the external remove; only touched state for A
        // would reappear without filtering against the final config.
        long_running.touch_open(&a, 2, 1, "A");
        long_running.save().unwrap();

        let saved = Registry::load_at(config, state).unwrap();
        let entries = saved.entries();
        assert_eq!(entries.len(), 1, "entries: {entries:?}");
        assert_eq!(entries[0].path, b);
        assert!(saved
            .state
            .vaults
            .iter()
            .all(|v| v.path != a.to_string_lossy()));
    }
}
