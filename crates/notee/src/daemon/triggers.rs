use std::path::{Path, PathBuf};

use notee_core::{list_triggers, now_ms, NoteeError, TriggerInfo};
use serde_json::{json, Value};

use crate::ui::shorten_home;
use crate::workspace;

use super::status::{collect_last_runs, daemon_status_line, daemon_view, trigger_line};
use super::util::{prefixed_warning, with_root};

pub fn run_triggers(root: Option<&Path>, json_mode: bool) -> Result<(), NoteeError> {
    let scope = workspace::resolve_scope(root)?;
    let multi = scope.roots.len() != 1;
    let mut warnings = scope.warnings.clone();
    let mut triggers: Vec<(PathBuf, TriggerInfo)> = Vec::new();
    let now = now_ms();
    let daemon = daemon_view(&scope.roots, now);
    let last_runs = collect_last_runs(&scope.roots);
    for workspace_root in &scope.roots {
        match list_triggers(workspace_root, now) {
            Ok(list) => {
                for warning in list.warnings {
                    warnings.push(prefixed_warning(workspace_root, &warning, multi));
                }
                for info in list.triggers {
                    triggers.push((workspace_root.clone(), info));
                }
            }
            Err(error) => {
                if scope.roots.len() == 1 {
                    return Err(error);
                }
                warnings.push(format!("{}: {error}", shorten_home(workspace_root)));
            }
        }
    }
    triggers.sort_by(|(root_a, a), (root_b, b)| {
        a.next_run_ms
            .unwrap_or(u64::MAX)
            .cmp(&b.next_run_ms.unwrap_or(u64::MAX))
            .then_with(|| root_a.cmp(root_b))
            .then_with(|| a.note.cmp(&b.note))
            .then_with(|| a.trigger.cmp(&b.trigger))
    });
    if json_mode {
        let daemon_json = json!({
            "alive": daemon.alive,
            "heartbeat_ms": daemon.heartbeat_ms,
            "roots": daemon.roots,
            "watching": daemon.watching,
        });
        if scope.roots.len() == 1 {
            let values: Vec<Value> = triggers
                .iter()
                .map(|(_, info)| serde_json::to_value(info).unwrap_or(Value::Null))
                .collect();
            println!(
                "{}",
                json!({
                    "ok": true,
                    "command": "triggers",
                    "root": scope.roots[0].display().to_string(),
                    "daemon": daemon_json,
                    "triggers": values,
                    "warnings": warnings,
                })
            );
        } else {
            let values: Vec<Value> = triggers
                .iter()
                .map(|(root, info)| {
                    with_root(serde_json::to_value(info).unwrap_or(Value::Null), root)
                })
                .collect();
            println!(
                "{}",
                json!({
                    "ok": true,
                    "command": "triggers",
                    "roots": scope.roots.iter().map(|r| r.display().to_string()).collect::<Vec<_>>(),
                    "daemon": daemon_json,
                    "triggers": values,
                    "warnings": warnings,
                })
            );
        }
        return Ok(());
    }
    println!("{}", daemon_status_line(&daemon, &scope.roots, now));
    if multi {
        let mut printed = false;
        for workspace_root in &scope.roots {
            let entries: Vec<&TriggerInfo> = triggers
                .iter()
                .filter(|(root, _)| root == workspace_root)
                .map(|(_, info)| info)
                .collect();
            if entries.is_empty() {
                continue;
            }
            printed = true;
            println!("{}", shorten_home(workspace_root));
            for info in entries {
                let last = last_runs.get(workspace_root, &info.note, &info.trigger);
                println!("  {}", trigger_line(info, last));
            }
        }
        if !printed {
            println!("{}", tr!("（暂无 @trigger）", "(No @trigger entries)"));
        }
    } else if triggers.is_empty() {
        println!("{}", tr!("（暂无 @trigger）", "(No @trigger entries)"));
    } else {
        for (workspace_root, info) in &triggers {
            let last = last_runs.get(workspace_root, &info.note, &info.trigger);
            println!("{}", trigger_line(info, last));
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
