use std::collections::BTreeSet;
use std::env;
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use notee_core::{NoteeError, Vault};
use serde::{Deserialize, Serialize};

const CONFIG_VERSION: u32 = 1;
const STATE_VERSION: u32 = 1;
/// How many directory levels below `$HOME` the first-run scan descends.
const SCAN_MAX_DEPTH: usize = 4;
/// Directories that are never useful for finding NoteE vaults and can be huge.
const SKIP_DIRS: &[&str] = &[
    "node_modules",
    "target",
    "vendor",
    "dist",
    "build",
    "out",
    "__pycache__",
    "venv",
    "env",
    "site-packages",
];

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct WorkspaceConfig {
    #[serde(default)]
    pub version: u32,
    /// Absolute vault root paths, in registration order.
    #[serde(default)]
    pub workspaces: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct WorkspaceState {
    #[serde(default)]
    pub version: u32,
    #[serde(default)]
    pub vaults: Vec<VaultState>,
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

/// A registered workspace merged with its cached state, ready for display.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceEntry {
    pub path: PathBuf,
    pub last_opened_ms: u64,
    pub notes: Option<usize>,
    pub collections: Option<usize>,
    pub last_collection: Option<String>,
    pub valid: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScanReport {
    /// Vaults found under `$HOME` (including already registered ones).
    pub found: usize,
    /// Vaults newly added to the registry.
    pub added: usize,
}

pub struct Registry {
    config_path: PathBuf,
    state_path: PathBuf,
    pub config: WorkspaceConfig,
    pub state: WorkspaceState,
    pub config_existed: bool,
}

impl Registry {
    pub fn load_default() -> Result<Self, NoteeError> {
        let config_path = default_config_path()?;
        let state_path = default_state_path()?;
        Self::load_at(config_path, state_path)
    }

    pub fn load_at(config_path: PathBuf, state_path: PathBuf) -> Result<Self, NoteeError> {
        let (mut config, config_existed) = if config_path.exists() {
            let text = fs::read_to_string(&config_path).map_err(|source| NoteeError::Io {
                path: config_path.display().to_string(),
                source,
            })?;
            let config: WorkspaceConfig = serde_json::from_str(&text).map_err(|error| {
                NoteeError::Invalid(format!(
                    "invalid workspace config {}: {error}",
                    config_path.display()
                ))
            })?;
            (config, true)
        } else {
            (
                WorkspaceConfig {
                    version: CONFIG_VERSION,
                    workspaces: Vec::new(),
                },
                false,
            )
        };
        if config.version > CONFIG_VERSION {
            return Err(NoteeError::Invalid(format!(
                "workspace config {} has unsupported version {} (this notee understands up to {})",
                config_path.display(),
                config.version,
                CONFIG_VERSION
            )));
        }
        config.version = CONFIG_VERSION;
        let mut seen = BTreeSet::new();
        config
            .workspaces
            .retain(|path| !path.is_empty() && seen.insert(path.clone()));

        let mut state = if state_path.exists() {
            let text = fs::read_to_string(&state_path).map_err(|source| NoteeError::Io {
                path: state_path.display().to_string(),
                source,
            })?;
            let state: WorkspaceState = serde_json::from_str(&text).map_err(|error| {
                NoteeError::Invalid(format!(
                    "invalid workspace state {}: {error}",
                    state_path.display()
                ))
            })?;
            state
        } else {
            WorkspaceState {
                version: STATE_VERSION,
                vaults: Vec::new(),
            }
        };
        if state.version > STATE_VERSION {
            return Err(NoteeError::Invalid(format!(
                "workspace state {} has unsupported version {}",
                state_path.display(),
                state.version
            )));
        }
        state.version = STATE_VERSION;
        let mut seen_state = BTreeSet::new();
        state
            .vaults
            .retain(|vault| !vault.path.is_empty() && seen_state.insert(vault.path.clone()));

        Ok(Self {
            config_path,
            state_path,
            config,
            state,
            config_existed,
        })
    }

    pub fn save(&self) -> Result<(), NoteeError> {
        atomic_write_json(&self.config_path, &self.config)?;
        atomic_write_json(&self.state_path, &self.state)
    }

    pub fn add_workspace(&mut self, path: &Path) -> bool {
        let key = path.to_string_lossy().into_owned();
        if self.config.workspaces.iter().any(|entry| entry == &key) {
            return false;
        }
        self.config.workspaces.push(key);
        true
    }

    pub fn remove_workspace(&mut self, path: &Path) -> bool {
        let key = path.to_string_lossy();
        let before = self.config.workspaces.len();
        self.config.workspaces.retain(|entry| entry != &key);
        self.state.vaults.retain(|vault| vault.path != key);
        self.config.workspaces.len() != before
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
        if let Some(index) = self.state.vaults.iter().position(|vault| vault.path == key) {
            return &mut self.state.vaults[index];
        }
        self.state.vaults.push(VaultState {
            path: key,
            ..VaultState::default()
        });
        self.state
            .vaults
            .last_mut()
            .expect("just pushed a vault state")
    }

    /// Record that a vault was opened: bump recency, store counts and tab.
    pub fn touch_open(
        &mut self,
        root: &Path,
        notes: usize,
        collections: usize,
        last_collection: &str,
    ) {
        let entry = self.state_mut(root);
        entry.last_opened_ms = now_ms();
        entry.notes = Some(notes);
        entry.collections = Some(collections);
        entry.last_collection = Some(last_collection.to_string());
    }

    /// Store counts/tab without changing recency (used when leaving a vault).
    pub fn record_progress(
        &mut self,
        root: &Path,
        notes: usize,
        collections: usize,
        last_collection: &str,
    ) {
        let entry = self.state_mut(root);
        entry.notes = Some(notes);
        entry.collections = Some(collections);
        entry.last_collection = Some(last_collection.to_string());
    }

    pub fn update_meta(&mut self, root: &Path, notes: usize, collections: usize) {
        let entry = self.state_mut(root);
        entry.notes = Some(notes);
        entry.collections = Some(collections);
    }

    /// Fill in cached note/collection counts for registered vaults that lack them.
    pub fn fill_missing_metadata(&mut self) -> bool {
        let paths: Vec<PathBuf> = self.config.workspaces.iter().map(PathBuf::from).collect();
        let mut changed = false;
        for path in paths {
            let key = path.to_string_lossy();
            let needs = match self.state.vaults.iter().find(|vault| vault.path == key) {
                Some(vault) => vault.notes.is_none() || vault.collections.is_none(),
                None => true,
            };
            if !needs {
                continue;
            }
            if let Some((notes, collections)) = vault_meta(&path) {
                self.update_meta(&path, notes, collections);
                changed = true;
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
                let path = PathBuf::from(raw);
                let state = self.state.vaults.iter().find(|vault| vault.path == *raw);
                WorkspaceEntry {
                    valid: path.is_dir(),
                    last_opened_ms: state.map(|vault| vault.last_opened_ms).unwrap_or(0),
                    notes: state.and_then(|vault| vault.notes),
                    collections: state.and_then(|vault| vault.collections),
                    last_collection: state.and_then(|vault| vault.last_collection.clone()),
                    path,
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

    /// Shallow-scan `$HOME` for vaults (`.notee` marker) and register new ones.
    pub fn scan_home(&mut self) -> Result<ScanReport, NoteeError> {
        let home = home_dir()?;
        Ok(self.scan_at(&home))
    }

    /// Same as [`Registry::scan_home`] but for an explicit directory (tests/tools).
    pub fn scan_at(&mut self, home: &Path) -> ScanReport {
        let found = scan_vaults(home, SCAN_MAX_DEPTH);
        let mut added = 0;
        for path in &found {
            if self.add_workspace(path) {
                added += 1;
            }
            if let Some((notes, collections)) = vault_meta(path) {
                self.update_meta(path, notes, collections);
            }
        }
        ScanReport {
            found: found.len(),
            added,
        }
    }
}

pub fn home_dir() -> Result<PathBuf, NoteeError> {
    match env::var_os("HOME") {
        Some(home) if !home.is_empty() => Ok(PathBuf::from(home)),
        _ => Err(NoteeError::Invalid(
            "HOME is not set; cannot locate the NoteE workspace registry".to_string(),
        )),
    }
}

fn xdg_dir_value(value: Option<&OsStr>, home: &Path, fallback: &str) -> PathBuf {
    if let Some(value) = value {
        let path = PathBuf::from(value);
        if path.is_absolute() {
            return path;
        }
    }
    home.join(fallback)
}

pub fn default_config_path() -> Result<PathBuf, NoteeError> {
    let home = home_dir()?;
    let base = xdg_dir_value(env::var_os("XDG_CONFIG_HOME").as_deref(), &home, ".config");
    Ok(base.join("notee").join("config.json"))
}

pub fn default_state_path() -> Result<PathBuf, NoteeError> {
    let home = home_dir()?;
    let base = xdg_dir_value(
        env::var_os("XDG_STATE_HOME").as_deref(),
        &home,
        ".local/state",
    );
    Ok(base.join("notee").join("state.json"))
}

/// Resolve a user-entered workspace path (`~`/relative allowed) to a vault root.
pub fn resolve_add_path(input: &str, home: &Path, cwd: &Path) -> Result<PathBuf, NoteeError> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err(NoteeError::Invalid("路径不能为空".to_string()));
    }
    let expanded = if trimmed == "~" {
        home.to_path_buf()
    } else if let Some(rest) = trimmed.strip_prefix("~/") {
        home.join(rest)
    } else {
        PathBuf::from(trimmed)
    };
    let joined = if expanded.is_absolute() {
        expanded
    } else {
        cwd.join(expanded)
    };
    let canonical = fs::canonicalize(&joined).map_err(|source| NoteeError::Io {
        path: joined.display().to_string(),
        source,
    })?;
    if !canonical.is_dir() {
        return Err(NoteeError::Invalid(format!(
            "不是目录：{}",
            canonical.display()
        )));
    }
    if !canonical.join(".notee").exists() {
        return Err(NoteeError::Invalid(format!(
            "不是 NoteE 库（缺少 .notee 标记）：{}",
            canonical.display()
        )));
    }
    Ok(canonical)
}

/// Note count and distinct collection count for an existing vault.
pub fn vault_meta(root: &Path) -> Option<(usize, usize)> {
    let vault = Vault::load(root).ok()?;
    let notes = vault.notes();
    let collections: BTreeSet<&str> = notes
        .iter()
        .filter_map(|note| note.collection.as_deref())
        .map(str::trim)
        .filter(|collection| !collection.is_empty())
        .collect();
    Some((notes.len(), collections.len()))
}

/// Depth-limited, symlink-free scan under `home` for directories with `.notee`.
pub fn scan_vaults(home: &Path, max_depth: usize) -> Vec<PathBuf> {
    let mut found = Vec::new();
    walk_vaults(home, 0, max_depth, &mut found);
    found.sort();
    found
}

fn walk_vaults(dir: &Path, depth: usize, max_depth: usize, found: &mut Vec<PathBuf>) {
    if dir.join(".notee").exists() {
        found.push(fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf()));
        return;
    }
    if depth >= max_depth {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if !file_type.is_dir() {
            continue;
        }
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.starts_with('.') || SKIP_DIRS.contains(&name.as_ref()) {
            continue;
        }
        walk_vaults(&entry.path(), depth + 1, max_depth, found);
    }
}

fn atomic_write_json<T: Serialize>(path: &Path, value: &T) -> Result<(), NoteeError> {
    let parent = path.parent().ok_or_else(|| {
        NoteeError::Invalid(format!("invalid workspace path: {}", path.display()))
    })?;
    fs::create_dir_all(parent).map_err(|source| NoteeError::Io {
        path: parent.display().to_string(),
        source,
    })?;
    let text = serde_json::to_string_pretty(value).map_err(|error| {
        NoteeError::Invalid(format!(
            "failed to serialize workspace file {}: {error}",
            path.display()
        ))
    })?;
    let file_name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "notee.json".to_string());
    let tmp = parent.join(format!(".{file_name}.tmp-{}", std::process::id()));
    fs::write(&tmp, format!("{text}\n")).map_err(|source| NoteeError::Io {
        path: tmp.display().to_string(),
        source,
    })?;
    if let Err(source) = fs::rename(&tmp, path) {
        let _ = fs::remove_file(&tmp);
        return Err(NoteeError::Io {
            path: path.display().to_string(),
            source,
        });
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
    use std::fs::File;
    use std::io::Write;
    use tempfile::tempdir;

    fn write_file(path: &Path, content: &str) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        let mut file = File::create(path).unwrap();
        file.write_all(content.as_bytes()).unwrap();
    }

    fn make_vault(root: &Path) {
        fs::create_dir_all(root).unwrap();
        write_file(&root.join(".notee"), "");
        write_file(
            &root.join("a.md"),
            "@property collection=\"学习\"\n\n# A\n\n正文\n",
        );
    }

    #[test]
    fn loads_missing_files_as_empty_and_round_trips() {
        let dir = tempdir().unwrap();
        let config = dir.path().join("config/notee/config.json");
        let state = dir.path().join("state/notee/state.json");
        let mut registry = Registry::load_at(config.clone(), state.clone()).unwrap();
        assert!(!registry.config_existed);
        assert!(registry.entries().is_empty());

        let vault = dir.path().join("vault");
        make_vault(&vault);
        assert!(registry.add_workspace(&vault));
        assert!(!registry.add_workspace(&vault));
        registry.update_meta(&vault, 1, 1);
        registry.touch_open(&vault, 1, 1, "学习");
        registry.save().unwrap();

        let reloaded = Registry::load_at(config, state).unwrap();
        assert!(reloaded.config_existed);
        let entries = reloaded.entries();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].path, vault);
        assert_eq!(entries[0].notes, Some(1));
        assert_eq!(entries[0].collections, Some(1));
        assert_eq!(entries[0].last_collection.as_deref(), Some("学习"));
        assert!(entries[0].last_opened_ms > 0);
        assert!(entries[0].valid);
    }

    #[test]
    fn entries_sort_recent_first_and_remove_cleans_state() {
        let dir = tempdir().unwrap();
        let registry_paths = (
            dir.path().join("config.json"),
            dir.path().join("state.json"),
        );
        let mut registry = Registry::load_at(registry_paths.0, registry_paths.1).unwrap();
        let a = dir.path().join("a");
        let b = dir.path().join("b");
        make_vault(&a);
        make_vault(&b);
        registry.add_workspace(&a);
        registry.add_workspace(&b);
        registry.touch_open(&a, 1, 1, "学习");
        std::thread::sleep(std::time::Duration::from_millis(5));
        registry.touch_open(&b, 1, 1, "");
        let entries = registry.entries();
        assert_eq!(entries[0].path, b);
        assert_eq!(entries[0].last_collection.as_deref(), Some(""));
        assert_eq!(entries[1].path, a);

        assert!(registry.remove_workspace(&b));
        assert!(!registry.remove_workspace(&b));
        assert_eq!(registry.entries().len(), 1);
        assert!(registry.last_collection(&b).is_none());
    }

    #[test]
    fn scan_finds_nested_vaults_and_skips_hidden_and_build_dirs() {
        let dir = tempdir().unwrap();
        let home = dir.path();
        make_vault(&home.join("notes"));
        make_vault(&home.join("Projects/app/playground"));
        make_vault(&home.join("Projects/app/target/hidden-vault"));
        make_vault(&home.join(".hidden/vault"));
        make_vault(&home.join("Projects/app/node_modules/dep"));
        make_vault(&home.join("deep/a/b/c/too-deep"));
        write_file(&home.join("plain/readme.md"), "# no marker\n");

        let found = scan_vaults(home, 4);
        let expected = vec![
            fs::canonicalize(home.join("Projects/app/playground")).unwrap(),
            fs::canonicalize(home.join("notes")).unwrap(),
        ];
        assert_eq!(found, expected);

        let mut registry = Registry::load_at(
            home.join("config/notee/config.json"),
            home.join("state/notee/state.json"),
        )
        .unwrap();
        let report = registry.scan_at(home);
        assert_eq!(report.found, 2);
        assert_eq!(report.added, 2);
        assert_eq!(registry.entries().len(), 2);
        let report = registry.scan_at(home);
        assert_eq!(report.found, 2);
        assert_eq!(report.added, 0);
    }

    #[test]
    fn metadata_counts_notes_and_distinct_collections() {
        let dir = tempdir().unwrap();
        let root = dir.path().join("vault");
        make_vault(&root);
        write_file(&root.join("b.md"), "@property collection=\"学习\"\n\n# B\n");
        write_file(&root.join("c.md"), "@property collection=\"工作\"\n\n# C\n");
        write_file(&root.join("d.md"), "# D\n");
        assert_eq!(vault_meta(&root), Some((4, 2)));
    }

    #[test]
    fn resolve_add_path_expands_tilde_and_requires_marker() {
        let dir = tempdir().unwrap();
        let home = dir.path().join("home");
        let vault = home.join("vaults/demo");
        make_vault(&vault);
        let plain = home.join("plain");
        fs::create_dir_all(&plain).unwrap();

        let resolved = resolve_add_path("~/vaults/demo", &home, &home).unwrap();
        assert_eq!(resolved, fs::canonicalize(&vault).unwrap());
        let relative = resolve_add_path("vaults/demo", &home, &home).unwrap();
        assert_eq!(relative, fs::canonicalize(&vault).unwrap());
        let error = resolve_add_path("~/plain", &home, &home).unwrap_err();
        assert!(error.to_string().contains(".notee"), "{error}");
        assert!(resolve_add_path("", &home, &home).is_err());
    }

    #[test]
    fn xdg_dir_ignores_relative_and_uses_fallback() {
        let home = Path::new("/home/tester");
        assert_eq!(
            xdg_dir_value(Some(OsStr::new("/tmp/xdg")), home, ".config"),
            PathBuf::from("/tmp/xdg")
        );
        assert_eq!(
            xdg_dir_value(Some(OsStr::new("relative/path")), home, ".config"),
            PathBuf::from("/home/tester/.config")
        );
        assert_eq!(
            xdg_dir_value(None, home, ".config"),
            PathBuf::from("/home/tester/.config")
        );
    }
}
