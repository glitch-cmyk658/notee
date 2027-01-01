use std::path::{Path, PathBuf};

use notee_core::{format_local_ms, read_history, HistoryEntry, NoteeError};
use serde_json::{json, Value};

use crate::ui::shorten_home;
use crate::workspace;

use super::util::{with_root, workspace_note};

pub fn run_history(root: Option<&Path>, limit: usize, json_mode: bool) -> Result<(), NoteeError> {
    let scope = workspace::resolve_scope(root)?;
    let multi = scope.roots.len() != 1;
    let mut warnings = scope.warnings.clone();
    let mut merged: Vec<(PathBuf, HistoryEntry)> = Vec::new();
    for workspace_root in &scope.roots {
        match read_history(workspace_root) {
            Ok(entries) => {
                merged.extend(
                    entries
                        .into_iter()
                        .map(|entry| (workspace_root.clone(), entry)),
                );
            }
            Err(error) => {
                if scope.roots.len() == 1 {
                    return Err(error);
                }
                warnings.push(format!("{}: {error}", shorten_home(workspace_root)));
            }
        }
    }
    merged.sort_by(|(root_a, a), (root_b, b)| {
        a.started_at_ms
            .cmp(&b.started_at_ms)
            .then_with(|| root_a.cmp(root_b))
    });
    let start = merged.len().saturating_sub(limit);
    let entries = &merged[start..];
    if json_mode {
        if scope.roots.len() == 1 {
            let values: Vec<Value> = entries
                .iter()
                .map(|(_, entry)| serde_json::to_value(entry).unwrap_or(Value::Null))
                .collect();
            println!(
                "{}",
                json!({
                    "ok": true,
                    "command": "history",
                    "root": scope.roots[0].display().to_string(),
                    "entries": values,
                })
            );
        } else {
            let values: Vec<Value> = entries
                .iter()
                .map(|(root, entry)| {
                    with_root(serde_json::to_value(entry).unwrap_or(Value::Null), root)
                })
                .collect();
            println!(
                "{}",
                json!({
                    "ok": true,
                    "command": "history",
                    "roots": scope.roots.iter().map(|r| r.display().to_string()).collect::<Vec<_>>(),
                    "entries": values,
                    "warnings": warnings,
                })
            );
        }
        return Ok(());
    }
    if entries.is_empty() {
        println!("{}", tr!("（暂无执行历史）", "(No run history)"));
    } else {
        for (workspace_root, entry) in entries {
            let time = format_local_ms(entry.started_at_ms);
            let trigger = entry
                .trigger
                .as_deref()
                .unwrap_or(tr!("手动", "manual"))
                .replace("（补发）", tr!("（补发）", " (late)"));
            let note = if multi {
                workspace_note(workspace_root, &entry.note)
            } else {
                entry.note.clone()
            };
            let mut line = format!(
                "{time}  {}  {:>6}ms  {}  [{}]",
                crate::ui::pad_right(super::status::run_status_label(&entry.status), 7),
                entry.duration_ms,
                note,
                trigger
            );
            if let Some(error) = &entry.error {
                line.push_str("  ← ");
                line.push_str(error);
            }
            println!("{line}");
        }
    }
    for warning in &warnings {
        eprintln!(
            "{}",
            message!("notee: 警告: {warning}", "notee: warning: {warning}")
        );
    }
    Ok(())
}
