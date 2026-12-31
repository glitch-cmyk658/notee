use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use notee_core::NoteeError;
use serde::de::DeserializeOwned;

use super::files::{acquire_file_lock, atomic_write_json, lock_path_for, now_ms};
use super::model::{
    Registry, VaultState, WorkspaceConfig, WorkspaceEntry, WorkspaceState, WORKSPACE_FORMAT_VERSION,
};
use super::paths::{default_config_path, default_state_path};
use super::vault::vault_meta;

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
        Ok(text) => serde_json::from_str(&text).map_err(|e| {
            NoteeError::Invalid(message!(
                "文件 {} 无效：{e}",
                "invalid {}: {e}",
                path.display()
            ))
        }),
        Err(source) if source.kind() == std::io::ErrorKind::NotFound => Ok(T::default()),
        Err(source) => Err(NoteeError::io(path.display().to_string(), source)),
    }
}

fn validate_version(path: &Path, version: u32) -> Result<(), NoteeError> {
    if version > WORKSPACE_FORMAT_VERSION {
        return Err(NoteeError::Invalid(message!(
            "不支持版本 {version}（文件 {}，仅支持版本 {WORKSPACE_FORMAT_VERSION}）",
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
