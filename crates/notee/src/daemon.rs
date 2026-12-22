use std::collections::BTreeSet;
use std::path::Path;
use std::thread;
use std::time::Duration;

use notee_core::NoteeError;
use notee_core::{
    format_local_ms, list_triggers, minute_of_ms, now_ms, read_history, run_due, ScheduleOptions,
    TriggerRun,
};
use serde_json::{json, Value};

use crate::tui::resolve_vault_root;

pub fn run_daemon(
    root: Option<&Path>,
    once: bool,
    json_mode: bool,
    python: &str,
    timeout: Duration,
) -> Result<(), NoteeError> {
    let root = resolve_vault_root(root)?;
    let options = ScheduleOptions {
        python: python.to_string(),
        timeout,
    };

    if once {
        let report = run_due(&root, now_ms(), &options)?;
        if json_mode {
            let fired: Vec<Value> = report.fired.iter().map(fired_payload).collect();
            println!(
                "{}",
                json!({
                    "ok": true,
                    "command": "daemon",
                    "once": true,
                    "root": root.display().to_string(),
                    "fired": fired,
                    "warnings": report.warnings,
                })
            );
        } else {
            for warning in &report.warnings {
                eprintln!("notee daemon: 警告: {warning}");
            }
            if report.fired.is_empty() {
                println!("notee daemon: 当前分钟没有到期的 @trigger");
            } else {
                for run in &report.fired {
                    print_fired_human(run);
                }
            }
        }
        return Ok(());
    }

    let mut seen_warnings = BTreeSet::new();
    if json_mode {
        println!(
            "{}",
            json!({"event": "start", "root": root.display().to_string()})
        );
    } else {
        let list = list_triggers(&root, now_ms())?;
        for warning in list.warnings {
            if seen_warnings.insert(warning.clone()) {
                eprintln!("notee daemon: 警告: {warning}");
            }
        }
        println!(
            "notee daemon: watching {} @trigger(s) in {}",
            list.triggers.len(),
            root.display()
        );
    }

    let mut last_minute: Option<i64> = None;
    loop {
        let now = now_ms();
        let minute = minute_of_ms(now);
        if last_minute != Some(minute) {
            last_minute = Some(minute);
            match run_due(&root, now, &options) {
                Ok(report) => {
                    for warning in report.warnings {
                        if seen_warnings.insert(warning.clone()) {
                            if json_mode {
                                println!("{}", json!({"event": "warning", "message": warning}));
                            } else {
                                eprintln!("notee daemon: 警告: {warning}");
                            }
                        }
                    }
                    for run in &report.fired {
                        if json_mode {
                            let mut payload = fired_payload(run);
                            payload["event"] = json!("run");
                            println!("{payload}");
                        } else {
                            print_fired_human(run);
                        }
                    }
                }
                Err(error) => {
                    if json_mode {
                        println!(
                            "{}",
                            json!({"event": "error", "message": error.to_string()})
                        );
                    } else {
                        eprintln!("notee daemon: 错误: {error}");
                    }
                }
            }
            continue;
        }
        sleep_until_next_minute();
    }
}

fn fired_payload(run: &TriggerRun) -> Value {
    match &run.report {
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
    }
}

fn print_fired_human(run: &TriggerRun) {
    let time = format_local_ms(now_ms());
    match &run.report {
        Some(report) => {
            println!(
                "{time}  run {} [{}] → {} ({}ms)",
                run.note,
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
            println!(
                "{time}  run {} [{}] → 未执行: {error}",
                run.note, run.trigger
            );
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

pub fn run_history(root: Option<&Path>, limit: usize, json_mode: bool) -> Result<(), NoteeError> {
    let root = resolve_vault_root(root)?;
    let all = read_history(&root)?;
    let start = all.len().saturating_sub(limit);
    let entries = &all[start..];
    if json_mode {
        println!(
            "{}",
            json!({
                "ok": true,
                "command": "history",
                "root": root.display().to_string(),
                "entries": entries,
            })
        );
    } else if entries.is_empty() {
        println!("（暂无执行历史）");
    } else {
        for entry in entries {
            let time = format_local_ms(entry.started_at_ms);
            let trigger = entry.trigger.as_deref().unwrap_or("manual");
            let mut line = format!(
                "{time}  {:<7}  {:>6}ms  {}  [{}]",
                entry.status, entry.duration_ms, entry.note, trigger
            );
            if let Some(error) = &entry.error {
                line.push_str("  ← ");
                line.push_str(error);
            }
            println!("{line}");
        }
    }
    Ok(())
}

pub fn run_triggers(root: Option<&Path>, json_mode: bool) -> Result<(), NoteeError> {
    let root = resolve_vault_root(root)?;
    let list = list_triggers(&root, now_ms())?;
    if json_mode {
        println!(
            "{}",
            json!({
                "ok": true,
                "command": "triggers",
                "root": root.display().to_string(),
                "triggers": list.triggers,
                "warnings": list.warnings,
            })
        );
    } else {
        if list.triggers.is_empty() {
            println!("（暂无 @trigger）");
        } else {
            for info in &list.triggers {
                let when = info
                    .next_run
                    .clone()
                    .unwrap_or_else(|| match info.status.as_str() {
                        "fired" => "已触发".to_string(),
                        "disabled" => "未启用".to_string(),
                        "never" => "永不触发".to_string(),
                        _ => "-".to_string(),
                    });
                let mut line = format!(
                    "{when}  {:<7}  {}  [{}]",
                    info.status, info.note, info.trigger
                );
                if let Some(message) = &info.message {
                    line.push_str(&format!("  — {message}"));
                }
                println!("{line}");
            }
        }
        for warning in &list.warnings {
            eprintln!("notee: 警告: {warning}");
        }
    }
    Ok(())
}
