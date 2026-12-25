use std::collections::BTreeSet;
use std::env;
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use notee_core::{NoteeError, Vault};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

const SCAN_MAX_DEPTH: usize = 4;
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
    pub workspaces: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct WorkspaceState {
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
    pub found: usize,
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
        Self::load_at(default_config_path()?, default_state_path()?)
    }

    pub fn load_at(config_path: PathBuf, state_path: PathBuf) -> Result<Self, NoteeError> {
        let config_existed = config_path.exists();
        let mut config: WorkspaceConfig = read_json(&config_path)?;
        let mut seen = BTreeSet::new();
        config
            .workspaces
            .retain(|path| !path.is_empty() && seen.insert(path.clone()));
        let mut state: WorkspaceState = read_json(&state_path)?;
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
        if self.config.workspaces.contains(&key) {
            return false;
        }
        self.config.workspaces.push(key);
        true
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

    pub fn scan_home(&mut self) -> Result<ScanReport, NoteeError> {
        Ok(self.scan_at(&home_dir()?))
    }

    pub fn scan_at(&mut self, home: &Path) -> ScanReport {
        let found = scan_vaults(home, SCAN_MAX_DEPTH);
        let mut added = 0;
        for path in &found {
            added += usize::from(self.add_workspace(path));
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

fn read_json<T: DeserializeOwned + Default>(path: &Path) -> Result<T, NoteeError> {
    match fs::read_to_string(path) {
        Ok(text) => serde_json::from_str(&text)
            .map_err(|e| NoteeError::Invalid(format!("invalid {}: {e}", path.display()))),
        Err(source) if source.kind() == std::io::ErrorKind::NotFound => Ok(T::default()),
        Err(source) => Err(NoteeError::io(path.display().to_string(), source)),
    }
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
    let home = home_dir()?;
    Ok(xdg_path(
        env::var_os("XDG_STATE_HOME").as_deref(),
        &home,
        ".local/state",
        "state.json",
    ))
}

/// Note count and distinct collection count for an existing vault.
pub fn vault_meta(root: &Path) -> Option<(usize, usize)> {
    let vault = Vault::load(root).ok()?;
    let collections: BTreeSet<&str> = vault
        .notes()
        .iter()
        .filter_map(|n| n.collection.as_deref())
        .map(str::trim)
        .filter(|c| !c.is_empty())
        .collect();
    Some((vault.notes().len(), collections.len()))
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
    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if entry.file_type().is_ok_and(|t| t.is_dir())
            && !name.starts_with('.')
            && !SKIP_DIRS.contains(&name.as_ref())
        {
            walk_vaults(&entry.path(), depth + 1, max_depth, found);
        }
    }
}

fn atomic_write_json<T: Serialize>(path: &Path, value: &T) -> Result<(), NoteeError> {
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
        assert!(!registry.config_existed);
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
    fn sort_remove_and_scan() {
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

        let scan_dir = tempdir().unwrap();
        let home = scan_dir.path();
        make_vault(&home.join("notes"));
        make_vault(&home.join("Projects/app/playground"));
        make_vault(&home.join("Projects/app/target/hidden"));
        make_vault(&home.join(".hidden/vault"));
        make_vault(&home.join("deep/a/b/c/too-deep"));
        let found = scan_vaults(home, 4);
        assert_eq!(found.len(), 2);
        let mut fresh = Registry::load_at(home.join("c.json"), home.join("s.json")).unwrap();
        let report = fresh.scan_at(home);
        assert_eq!((report.found, report.added), (2, 2));
        assert_eq!(fresh.scan_at(home).added, 0);
        assert_eq!(vault_meta(&a), Some((1, 1)));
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
}
