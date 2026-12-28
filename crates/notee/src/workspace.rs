//! Workspace registry, path resolution and workspace CLI helpers.

mod cli;
mod files;
mod model;
mod paths;
mod registry;
mod vault;

#[allow(unused_imports)]
pub use cli::{add_workspace_cli, print_workspace_list, remove_workspace_cli};
#[allow(unused_imports)]
pub(crate) use files::{
    acquire_file_lock, atomic_write_json, lock_path_for, try_acquire_file_lock, FileLock,
};
#[allow(unused_imports)]
pub use model::{
    Registry, VaultState, WorkspaceConfig, WorkspaceEntry, WorkspaceState, WORKSPACE_FORMAT_VERSION,
};
#[allow(unused_imports)]
pub use paths::{default_config_path, default_state_dir, default_state_path, home_dir};
#[allow(unused_imports)]
pub use vault::{
    prepare_workspace, registered_scope, resolve_scope, resolve_vault_root, vault_ancestor,
    vault_meta, Scope,
};

#[cfg(test)]
mod tests;
