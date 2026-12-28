use std::path::Path;

use notee_core::NoteeError;
use serde_json::json;

use super::model::Registry;
use super::vault::{expand_tilde, prepare_workspace, vault_meta};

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
