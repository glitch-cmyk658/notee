use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread;
use std::time::Duration;

use notee_core::{
    format_local_ms, list_triggers, minute_of_ms, now_ms, run_due, run_due_since, NoteeError,
    ScheduleOptions, TickReport, TriggerRun,
};
use serde_json::{json, Value};

use crate::notify;
use crate::settings::{Notifications, Timeouts};
use crate::ui::shorten_home;
use crate::workspace::Scope;

use super::heartbeat::{
    heartbeat_for, heartbeat_path, read_heartbeat_at, try_vault_lock, write_heartbeat_at,
};
use super::util::{
    emit_warning, fixed_root, prefixed_warning, scope_for_fixed, with_root, workspace_note,
};

fn notify_trigger(policy: Notifications, run: &TriggerRun) {
    let send = match policy {
        Notifications::All => true,
        Notifications::Failures => run.report.as_ref().is_none_or(|report| !report.ok),
        Notifications::Off => false,
    };
    if send {
        notify::notify_fired(run);
    }
}

enum VaultTick {
    Done {
        root: PathBuf,
        multi: bool,
        tick_now: u64,
        notifications: Notifications,
        result: Result<TickReport, NoteeError>,
    },
}

fn handle_vault_done(
    done: VaultTick,
    json_mode: bool,
    seen_warnings: &mut BTreeSet<String>,
    last_evaluated: &mut HashMap<PathBuf, u64>,
    in_flight: &mut BTreeSet<PathBuf>,
) {
    let VaultTick::Done {
        root,
        multi,
        tick_now,
        notifications,
        result,
    } = done;
    in_flight.remove(&root);
    match result {
        Ok(report) => {
            last_evaluated.insert(root.clone(), tick_now);
            for warning in report.warnings {
                let message = prefixed_warning(&root, &warning, multi);
                emit_warning(json_mode, &message, seen_warnings);
            }
            for run in &report.fired {
                notify_trigger(notifications, run);
                if json_mode {
                    let mut payload = fired_payload(run, multi.then_some(root.as_path()));
                    payload["event"] = json!("run");
                    println!("{payload}");
                } else {
                    print_fired_human(run, &root, multi);
                }
            }
        }
        Err(error) => {
            let message = prefixed_warning(&root, &error.to_string(), multi);
            if json_mode {
                println!("{}", json!({"event": "error", "message": message}));
            } else {
                eprintln!(
                    "{}",
                    message!(
                        "notee daemon: 错误: {message}",
                        "notee daemon: error: {message}"
                    )
                );
            }
        }
    }
    let finished = now_ms();
    let evaluated_ms = last_evaluated.get(&root).copied().unwrap_or(0);
    if let Err(error) = write_heartbeat_at(
        &heartbeat_path(&root),
        &heartbeat_for(finished, evaluated_ms),
    ) {
        let message = message!(
            "写入 daemon 心跳失败（{}）：{error}",
            "Failed to write daemon heartbeat ({}): {error}",
            shorten_home(&root)
        );
        emit_warning(json_mode, &message, seen_warnings);
    }
}

pub fn run_daemon(
    root: Option<&Path>,
    once: bool,
    json_mode: bool,
    python: &str,
    timeout: Option<f64>,
) -> Result<(), NoteeError> {
    let fixed = fixed_root(root)?;

    // CLI errors are fatal. File errors must not prevent global reminders.
    let pinned = timeout.map(|secs| Timeouts::load(Some(secs))).transpose()?;
    if once {
        let (timeouts, notifications) = Timeouts::for_daemon(pinned)?;
        let scope = scope_for_fixed(fixed.as_ref())?;
        let multi = scope.roots.len() != 1;
        let mut warnings = scope.warnings.clone();
        let mut fired: Vec<(PathBuf, TriggerRun)> = Vec::new();
        let now = now_ms();
        for workspace_root in &scope.roots {
            let mut lock_warnings = Vec::new();
            let Some(_lock) = try_vault_lock(workspace_root, multi, &mut lock_warnings) else {
                warnings.extend(lock_warnings);
                continue;
            };
            match timeouts.for_root(workspace_root).and_then(|timeout| {
                run_due(
                    workspace_root,
                    now,
                    &ScheduleOptions {
                        python: python.to_string(),
                        timeout,
                    },
                )
            }) {
                Ok(report) => {
                    for warning in report.warnings {
                        warnings.push(prefixed_warning(workspace_root, &warning, multi));
                    }
                    for run in report.fired {
                        notify_trigger(notifications, &run);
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
                eprintln!(
                    "{}",
                    message!(
                        "notee daemon: 警告: {warning}",
                        "notee daemon: warning: {warning}"
                    )
                );
            }
            if fired.is_empty() {
                println!(
                    "{}",
                    tr!(
                        "notee daemon: 当前分钟没有到期的 @trigger",
                        "notee daemon: no @trigger due this minute"
                    )
                );
            } else {
                for (workspace_root, run) in &fired {
                    print_fired_human(run, workspace_root, multi);
                }
            }
        }
        return Ok(());
    }

    let (initial, initial_error) = match scope_for_fixed(fixed.as_ref()) {
        Ok(scope) => (scope, None),
        // Reminders are global and must keep working even if the workspace
        // registry is unreadable; the per-tick scope resolution below retries
        // and reports the error.
        Err(error) if fixed.is_none() => (
            Scope::default(),
            Some(message!(
                "读取工作区登记表失败：{error}",
                "Failed to read workspace registry: {error}"
            )),
        ),
        Err(error) => return Err(error),
    };
    let mut watched_roots = initial.roots.clone();
    let mut seen_warnings = BTreeSet::new();
    if let Some(message) = &initial_error {
        emit_warning(json_mode, message, &mut seen_warnings);
    }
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

    let mut last_evaluated: HashMap<PathBuf, u64> = HashMap::new();
    let startup_now = now_ms();
    for root in &watched_roots {
        if let Some(beat) = read_heartbeat_at(&heartbeat_path(root)) {
            if beat.evaluated_ms > 0 && beat.evaluated_ms <= startup_now {
                last_evaluated.insert(root.clone(), beat.evaluated_ms);
            }
        }
    }
    let mut last_minute: Option<i64> = None;
    let (tick_tx, tick_rx) = mpsc::channel::<VaultTick>();
    let mut in_flight: BTreeSet<PathBuf> = BTreeSet::new();
    loop {
        while let Ok(done) = tick_rx.try_recv() {
            handle_vault_done(
                done,
                json_mode,
                &mut seen_warnings,
                &mut last_evaluated,
                &mut in_flight,
            );
        }
        let now = now_ms();
        let minute = minute_of_ms(now);
        if last_minute != Some(minute) {
            last_minute = Some(minute);
            {
                let mut warn = |message: String| {
                    emit_warning(json_mode, &message, &mut seen_warnings);
                };
                crate::remind::daemon_tick(json_mode, now, &mut warn);
            }
            let scope = match scope_for_fixed(fixed.as_ref()) {
                Ok(scope) => scope,
                Err(error) => {
                    let message = message!(
                        "读取工作区登记表失败：{error}",
                        "Failed to read workspace registry: {error}"
                    );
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
                    println!(
                        "{}",
                        message!(
                            "notee daemon: 现在监听 {} 个工作区",
                            "notee daemon: watching {} workspaces",
                            watched_roots.len()
                        )
                    );
                    for root in &watched_roots {
                        println!("  {}", shorten_home(root));
                    }
                }
            }
            last_evaluated.retain(|root, _| scope.roots.contains(root));
            let (timeouts, notifications) = match Timeouts::for_daemon(pinned) {
                Ok(value) => value,
                Err(error) => {
                    emit_warning(json_mode, &error.to_string(), &mut seen_warnings);
                    continue;
                }
            };
            let multi = scope.roots.len() != 1;
            for root in &scope.roots {
                if in_flight.contains(root) {
                    // The previous tick for this vault is still running; its
                    // `since_ms` stays unchanged so the next tick catches up.
                    continue;
                }
                let mut lock_warnings = Vec::new();
                let Some(lock) = try_vault_lock(root, multi, &mut lock_warnings) else {
                    for warning in lock_warnings {
                        emit_warning(json_mode, &warning, &mut seen_warnings);
                    }
                    continue;
                };
                let evaluated_ms = last_evaluated.get(root).copied().unwrap_or(0);
                if let Err(error) =
                    write_heartbeat_at(&heartbeat_path(root), &heartbeat_for(now, evaluated_ms))
                {
                    let message = message!(
                        "写入 daemon 心跳失败（{}）：{error}",
                        "Failed to write daemon heartbeat ({}): {error}",
                        shorten_home(root)
                    );
                    emit_warning(json_mode, &message, &mut seen_warnings);
                }
                let since_ms = last_evaluated
                    .get(root)
                    .copied()
                    .filter(|since| *since <= now)
                    .unwrap_or_else(|| now.saturating_sub(60_000));
                let thread_root = root.clone();
                let python = python.to_string();
                let tx = tick_tx.clone();
                in_flight.insert(root.clone());
                // Run each vault on its own thread so a slow note in one
                // workspace does not delay other workspaces or reminders.
                thread::spawn(move || {
                    let _lock = lock;
                    let result = timeouts.for_root(&thread_root).and_then(|timeout| {
                        run_due_since(
                            &thread_root,
                            since_ms,
                            now,
                            &ScheduleOptions { python, timeout },
                        )
                    });
                    let _ = tx.send(VaultTick::Done {
                        root: thread_root,
                        multi,
                        tick_now: now,
                        notifications,
                        result,
                    });
                });
            }
            continue;
        }
        let next_minute = (now / 60_000 + 1) * 60_000;
        let wait = next_minute.saturating_sub(now).max(1);
        match tick_rx.recv_timeout(Duration::from_millis(wait)) {
            Ok(done) => handle_vault_done(
                done,
                json_mode,
                &mut seen_warnings,
                &mut last_evaluated,
                &mut in_flight,
            ),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break Ok(()),
        }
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
            "late_minutes": run.late_minutes,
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
            "late_minutes": run.late_minutes,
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
    let trigger = if run.late_minutes > 0 {
        message!(
            "{} · 补发 {} 分钟",
            "{} · {} min late",
            run.trigger,
            run.late_minutes
        )
    } else {
        run.trigger.clone()
    };
    match &run.report {
        Some(report) => {
            println!(
                "{time}  run {note} [{}] → {} ({}ms)",
                trigger,
                report.status.as_str(),
                report.duration_ms
            );
            if let Some(error) = &report.error {
                println!("{}", message!("  错误：{error}", "  error: {error}"));
            }
        }
        None => {
            let error = run
                .error
                .as_deref()
                .unwrap_or(tr!("未知错误", "unknown error"));
            println!(
                "{}",
                message!(
                    "{time}  run {note} [{trigger}] → 未执行: {error}",
                    "{time}  run {note} [{trigger}] → skipped: {error}"
                )
            );
        }
    }
}
