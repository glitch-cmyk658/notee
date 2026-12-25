use std::collections::BTreeSet;
use std::env;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::Duration;

use notee_core::NoteeError;
use notee_core::{
    format_local_ms, list_triggers, minute_of_ms, now_ms, read_history, run_due, HistoryEntry,
    ScheduleOptions, TriggerInfo, TriggerRun,
};
use serde_json::{json, Value};

use crate::notify;
use crate::ui::shorten_home;
use crate::workspace::{self, Scope};

fn workspace_note(root: &Path, note: &str) -> String {
    let shown = shorten_home(root);
    format!("{}/{}", shown.trim_end_matches('/'), note)
}

fn with_root(mut value: Value, root: &Path) -> Value {
    if let Some(object) = value.as_object_mut() {
        object.insert("root".to_string(), json!(root.display().to_string()));
    }
    value
}

fn prefixed_warning(root: &Path, message: &str, multi: bool) -> String {
    if multi {
        format!("{}: {message}", shorten_home(root))
    } else {
        message.to_string()
    }
}

fn fixed_root(root: Option<&Path>) -> Result<Option<PathBuf>, NoteeError> {
    if root.is_some() || env::var_os("NOTEE_ROOT").is_some() {
        workspace::resolve_vault_root(root).map(Some)
    } else {
        Ok(None)
    }
}

fn scope_for_fixed(fixed: Option<&PathBuf>) -> Result<Scope, NoteeError> {
    match fixed {
        Some(root) => Ok(Scope {
            roots: vec![root.clone()],
            warnings: Vec::new(),
        }),
        None => workspace::registered_scope(),
    }
}

fn emit_warning(json_mode: bool, message: &str, seen: &mut BTreeSet<String>) {
    if !seen.insert(message.to_string()) {
        return;
    }
    if json_mode {
        println!("{}", json!({"event": "warning", "message": message}));
    } else {
        eprintln!("notee daemon: 警告: {message}");
    }
}

pub fn run_daemon(
    root: Option<&Path>,
    once: bool,
    json_mode: bool,
    python: &str,
    timeout: Duration,
) -> Result<(), NoteeError> {
    let fixed = fixed_root(root)?;
    let options = ScheduleOptions {
        python: python.to_string(),
        timeout,
    };

    if once {
        let scope = scope_for_fixed(fixed.as_ref())?;
        let multi = scope.roots.len() != 1;
        let mut warnings = scope.warnings.clone();
        let mut fired: Vec<(PathBuf, TriggerRun)> = Vec::new();
        let now = now_ms();
        for workspace_root in &scope.roots {
            match run_due(workspace_root, now, &options) {
                Ok(report) => {
                    for warning in report.warnings {
                        warnings.push(prefixed_warning(workspace_root, &warning, multi));
                    }
                    for run in report.fired {
                        notify::notify_fired(&run);
                        fired.push((workspace_root.clone(), run));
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
        if json_mode {
            if scope.roots.len() == 1 {
                let fired_json: Vec<Value> = fired
                    .iter()
                    .map(|(_, run)| fired_payload(run, None))
                    .collect();
                println!(
                    "{}",
                    json!({
                        "ok": true,
                        "command": "daemon",
                        "once": true,
                        "root": scope.roots[0].display().to_string(),
                        "fired": fired_json,
                        "warnings": warnings,
                    })
                );
            } else {
                let fired_json: Vec<Value> = fired
                    .iter()
                    .map(|(root, run)| fired_payload(run, Some(root)))
                    .collect();
                println!(
                    "{}",
                    json!({
                        "ok": true,
                        "command": "daemon",
                        "once": true,
                        "roots": scope.roots.iter().map(|r| r.display().to_string()).collect::<Vec<_>>(),
                        "fired": fired_json,
                        "warnings": warnings,
                    })
                );
            }
        } else {
            for warning in &warnings {
                eprintln!("notee daemon: 警告: {warning}");
            }
            if fired.is_empty() {
                println!("notee daemon: 当前分钟没有到期的 @trigger");
            } else {
                for (workspace_root, run) in &fired {
                    print_fired_human(run, workspace_root, multi);
                }
            }
        }
        return Ok(());
    }

    let initial = scope_for_fixed(fixed.as_ref())?;
    let mut watched_roots = initial.roots.clone();
    let mut seen_warnings = BTreeSet::new();
    for warning in &initial.warnings {
        emit_warning(json_mode, warning, &mut seen_warnings);
    }
    if json_mode {
        if let Some(root) = &fixed {
            println!(
                "{}",
                json!({"event": "start", "root": root.display().to_string()})
            );
        } else {
            println!(
                "{}",
                json!({
                    "event": "start",
                    "roots": watched_roots.iter().map(|r| r.display().to_string()).collect::<Vec<_>>(),
                })
            );
        }
    } else {
        let mut total = 0usize;
        let multi = watched_roots.len() != 1;
        for root in &watched_roots {
            let list = match list_triggers(root, now_ms()) {
                Ok(list) => list,
                Err(error) => {
                    let message = prefixed_warning(root, &error.to_string(), multi);
                    emit_warning(json_mode, &message, &mut seen_warnings);
                    continue;
                }
            };
            total += list.triggers.len();
            for warning in &list.warnings {
                let message = prefixed_warning(root, warning, multi);
                emit_warning(json_mode, &message, &mut seen_warnings);
            }
        }
        match &fixed {
            Some(root) => println!(
                "notee daemon: watching {} @trigger(s) in {}",
                total,
                root.display()
            ),
            None => {
                println!(
                    "notee daemon: watching {} @trigger(s) in {} workspace(s)",
                    total,
                    watched_roots.len()
                );
                for root in &watched_roots {
                    println!("  {}", shorten_home(root));
                }
            }
        }
    }

    let mut last_minute: Option<i64> = None;
    loop {
        let now = now_ms();
        let minute = minute_of_ms(now);
        if last_minute != Some(minute) {
            last_minute = Some(minute);
            let scope = match scope_for_fixed(fixed.as_ref()) {
                Ok(scope) => scope,
                Err(error) => {
                    let message = format!("读取工作区登记表失败：{error}");
                    emit_warning(json_mode, &message, &mut seen_warnings);
                    Scope {
                        roots: watched_roots.clone(),
                        warnings: Vec::new(),
                    }
                }
            };
            for warning in &scope.warnings {
                emit_warning(json_mode, warning, &mut seen_warnings);
            }
            if scope.roots != watched_roots {
                watched_roots = scope.roots.clone();
                if json_mode {
                    println!(
                        "{}",
                        json!({
                            "event": "workspaces",
                            "roots": watched_roots.iter().map(|r| r.display().to_string()).collect::<Vec<_>>(),
                        })
                    );
                } else {
                    println!("notee daemon: 现在监听 {} 个工作区", watched_roots.len());
                    for root in &watched_roots {
                        println!("  {}", shorten_home(root));
                    }
                }
            }
            let multi = scope.roots.len() != 1;
            for root in &scope.roots {
                match run_due(root, now, &options) {
                    Ok(report) => {
                        for warning in report.warnings {
                            let message = prefixed_warning(root, &warning, multi);
                            emit_warning(json_mode, &message, &mut seen_warnings);
                        }
                        for run in &report.fired {
                            notify::notify_fired(run);
                            if json_mode {
                                let mut payload = fired_payload(run, multi.then_some(root));
                                payload["event"] = json!("run");
                                println!("{payload}");
                            } else {
                                print_fired_human(run, root, multi);
                            }
                        }
                    }
                    Err(error) => {
                        let message = prefixed_warning(root, &error.to_string(), multi);
                        if json_mode {
                            println!("{}", json!({"event": "error", "message": message}));
                        } else {
                            eprintln!("notee daemon: 错误: {message}");
                        }
                    }
                }
            }
            continue;
        }
        sleep_until_next_minute();
    }
}

fn fired_payload(run: &TriggerRun, root: Option<&Path>) -> Value {
    let payload = match &run.report {
        Some(report) => json!({
            "note": run.note,
            "title": run.title,
            "trigger": run.trigger,
            "ok": report.ok,
            "status": report.status.as_str(),
            "exit_code": report.exit_code,
            "duration_ms": report.duration_ms,
            "error": report.error,
        }),
        None => json!({
            "note": run.note,
            "title": run.title,
            "trigger": run.trigger,
            "ok": false,
            "status": "error",
            "exit_code": null,
            "duration_ms": null,
            "error": run.error,
        }),
    };
    match root {
        Some(root) => with_root(payload, root),
        None => payload,
    }
}

fn print_fired_human(run: &TriggerRun, root: &Path, show_root: bool) {
    let time = format_local_ms(now_ms());
    let note = if show_root {
        workspace_note(root, &run.note)
    } else {
        run.note.clone()
    };
    match &run.report {
        Some(report) => {
            println!(
                "{time}  run {note} [{}] → {} ({}ms)",
                run.trigger,
                report.status.as_str(),
                report.duration_ms
            );
            if let Some(error) = &report.error {
                println!("  error: {error}");
            }
        }
        None => {
            let error = run.error.as_deref().unwrap_or("unknown error");
            println!("{time}  run {note} [{}] → 未执行: {error}", run.trigger);
        }
    }
}

fn sleep_until_next_minute() {
    loop {
        let now = now_ms();
        let next = (now / 60_000 + 1) * 60_000;
        let wait = next.saturating_sub(now).max(1);
        thread::sleep(Duration::from_millis(wait));
        if now_ms() >= next {
            break;
        }
    }
}

pub fn run_history(
    root: Option<&Path>,
    limit: usize,
    json_mode: bool,
    last: bool,
) -> Result<(), NoteeError> {
    let scope = workspace::resolve_scope(root, last)?;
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
        println!("（暂无执行历史）");
    } else {
        for (workspace_root, entry) in entries {
            let time = format_local_ms(entry.started_at_ms);
            let trigger = entry.trigger.as_deref().unwrap_or("manual");
            let note = if multi {
                workspace_note(workspace_root, &entry.note)
            } else {
                entry.note.clone()
            };
            let mut line = format!(
                "{time}  {:<7}  {:>6}ms  {}  [{}]",
                entry.status, entry.duration_ms, note, trigger
            );
            if let Some(error) = &entry.error {
                line.push_str("  ← ");
                line.push_str(error);
            }
            println!("{line}");
        }
    }
    for warning in &warnings {
        eprintln!("notee: 警告: {warning}");
    }
    Ok(())
}

fn trigger_line(info: &TriggerInfo) -> String {
    let when = format!("{:<16}", info.next_run.as_deref().unwrap_or("—"));
    let mut line = format!(
        "{when}  {:<8}  {} ({})  [{}]",
        info.status, info.title, info.note, info.trigger
    );
    if let Some(message) = &info.message {
        line.push_str(&format!("  — {message}"));
    }
    line
}

pub fn run_triggers(root: Option<&Path>, json_mode: bool, last: bool) -> Result<(), NoteeError> {
    let scope = workspace::resolve_scope(root, last)?;
    let multi = scope.roots.len() != 1;
    let mut warnings = scope.warnings.clone();
    let mut triggers: Vec<(PathBuf, TriggerInfo)> = Vec::new();
    let now = now_ms();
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
                    "triggers": values,
                    "warnings": warnings,
                })
            );
        }
        return Ok(());
    }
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
                println!("  {}", trigger_line(info));
            }
        }
        if !printed {
            println!("（暂无 @trigger）");
        }
    } else if triggers.is_empty() {
        println!("（暂无 @trigger）");
    } else {
        for (_, info) in &triggers {
            println!("{}", trigger_line(info));
        }
    }
    for warning in &warnings {
        eprintln!("notee: 警告: {warning}");
    }
    Ok(())
}
