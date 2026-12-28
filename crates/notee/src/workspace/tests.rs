use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};

use notee_core::NoteeError;
use tempfile::tempdir;

use super::*;
use crate::workspace::paths::xdg_path;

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
