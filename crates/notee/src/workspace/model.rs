use std::collections::BTreeSet;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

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
    pub(super) config_path: PathBuf,
    pub(super) state_path: PathBuf,
    pub config: WorkspaceConfig,
    pub state: WorkspaceState,
    /// Workspaces this process added and must not lose when saving on top of
    /// an externally updated registry file.
    pub(super) local_added: BTreeSet<String>,
    /// Workspaces (and their state entries) this process removed; merged saves
    /// must not resurrect them from disk.
    pub(super) local_removed: BTreeSet<String>,
    /// State entries this process modified; merged saves use local values for
    /// these paths and disk values for everything else.
    pub(super) touched_state: BTreeSet<String>,
}
