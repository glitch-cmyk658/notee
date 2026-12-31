use std::path::Path;

use notee_core::NoteeError;
use serde_json::json;

use super::model::Registry;
use super::vault::{expand_tilde, prepare_workspace, vault_meta};

fn print_json(payload: &serde_json::Value) -> Result<(), NoteeError> {
    let line = serde_json::to_string(payload).map_err(|error| {
        NoteeError::Invalid(message!(
            "序列化输出失败：{error}",
            "failed to serialize output: {error}"
        ))
    })?;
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
        eprintln!(
            "{}",
            tr!(
                "notee: 还没有登记任何工作区；用 `notee workspace add <路径>` 添加",
                "notee: No workspaces registered. Use `notee workspace add <path>` to add one."
            )
        );
        return Ok(());
    }
    for entry in &entries {
        println!("{}", entry.path.display());
    }
    for entry in entries.iter().filter(|entry| !entry.valid) {
        eprintln!(
            "{}",
            message!(
                "notee: 警告: 工作区目录不存在：{}",
                "notee: warning: workspace directory missing: {}",
                entry.path.display()
            )
        );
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
                "{}",
                message!(
                    "已添加工作区（并创建 .notee 标记）：{}",
                    "Added workspace and created .notee marker: {}",
                    canonical.display()
                )
            );
        } else {
            println!(
                "{}",
                message!(
                    "已添加工作区：{}",
                    "Added workspace: {}",
                    canonical.display()
                )
            );
        }
    } else {
        println!(
            "{}",
            message!(
                "工作区已在登记表中：{}",
                "Workspace already registered: {}",
                canonical.display()
            )
        );
    }
    Ok(())
}

pub fn remove_workspace_cli(path: &Path, json_mode: bool) -> Result<(), NoteeError> {
    let path = expand_tilde(path);
    let mut registry = Registry::load_default()?;
    if !registry.remove_workspace(&path) {
        return Err(NoteeError::Invalid(message!(
            "工作区不在登记表中：{}",
            "Workspace not registered: {}",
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
    println!(
        "{}",
        message!("已移出工作区：{}", "Removed workspace: {}", path.display())
    );
    Ok(())
}
