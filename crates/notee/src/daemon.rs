use std::collections::BTreeSet;
use std::collections::HashMap;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread;
use std::time::Duration;

use notee_core::NoteeError;
use notee_core::{
    format_local_minute, format_local_ms, list_triggers, minute_of_ms, now_ms, read_history,
    run_due, run_due_since, HistoryEntry, ScheduleOptions, TickReport, TriggerInfo, TriggerRun,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::notify;
use crate::ui::shorten_home;
use crate::workspace::{self, Scope};

const HEARTBEAT_FILE: &str = "daemon.json";
const HEARTBEAT_VERSION: u32 = 1;
const LOCK_FILE: &str = "daemon.lock";
/// A heartbeat older than this means the daemon is not running.
const HEARTBEAT_FRESH_MS: u64 = 120_000;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
struct DaemonHeartbeat {
    #[serde(default = "heartbeat_version")]
    version: u32,
    #[serde(default)]
    pid: u32,
    /// Wall-clock liveness timestamp, refreshed before and after each tick.
    #[serde(default)]
    heartbeat_ms: u64,
    /// Start time of the last fully evaluated tick. Used by a restarted daemon
    /// to catch up missed minutes only after this point.
    #[serde(default)]
    evaluated_ms: u64,
}

fn heartbeat_version() -> u32 {
    HEARTBEAT_VERSION
}

fn heartbeat_path(root: &Path) -> PathBuf {
    root.join(".state").join(HEARTBEAT_FILE)
}

fn lock_path(root: &Path) -> PathBuf {
    let root = fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    root.join(".state").join(LOCK_FILE)
}

/// Take this vault's scheduler lock for one tick. If another daemon already
/// owns the vault it owns the minute, so skip the vault rather than running
/// the same triggers twice.
fn try_vault_lock(
    root: &Path,
    multi: bool,
    warnings: &mut Vec<String>,
) -> Option<workspace::FileLock> {
    match workspace::try_acquire_file_lock(&lock_path(root)) {
        Ok(Some(lock)) => Some(lock),
        Ok(None) => {
            warnings.push(prefixed_warning(
                root,
                "另一个 notee daemon 正在处理该库，本次跳过",
                multi,
            ));
            None
        }
        Err(error) => {
            warnings.push(prefixed_warning(
                root,
                &format!("无法获取 daemon 锁，本次跳过：{error}"),
                multi,
            ));
            None
        }
    }
}

fn read_heartbeat_at(path: &Path) -> Option<DaemonHeartbeat> {
    let text = fs::read_to_string(path).ok()?;
    let beat: DaemonHeartbeat = serde_json::from_str(&text).ok()?;
    (beat.heartbeat_ms > 0 && beat.version <= HEARTBEAT_VERSION).then_some(beat)
}

fn write_heartbeat_at(path: &Path, beat: &DaemonHeartbeat) -> Result<(), NoteeError> {
    let parent = path.parent().ok_or_else(|| {
        NoteeError::Invalid(format!("invalid heartbeat path: {}", path.display()))
    })?;
    fs::create_dir_all(parent)
        .map_err(|source| NoteeError::io(parent.display().to_string(), source))?;
    let text = serde_json::to_string_pretty(beat).map_err(|error| {
        NoteeError::Invalid(format!("failed to serialize daemon heartbeat: {error}"))
    })?;
    let tmp = parent.join(format!(".{HEARTBEAT_FILE}.tmp-{}", std::process::id()));
    fs::write(&tmp, format!("{text}\n"))
        .map_err(|source| NoteeError::io(tmp.display().to_string(), source))?;
    if let Err(source) = fs::rename(&tmp, path) {
        let _ = fs::remove_file(&tmp);
        return Err(NoteeError::io(path.display().to_string(), source));
    }
    Ok(())
}

fn heartbeat_for(heartbeat_ms: u64, evaluated_ms: u64) -> DaemonHeartbeat {
    DaemonHeartbeat {
        version: HEARTBEAT_VERSION,
        pid: std::process::id(),
        heartbeat_ms,
        evaluated_ms,
    }
}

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

enum VaultTick {
    Done {
        root: PathBuf,
        multi: bool,
        tick_now: u64,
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
                notify::notify_fired(run);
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
                eprintln!("notee daemon: 错误: {message}");
            }
        }
    }
    let finished = now_ms();
    let evaluated_ms = last_evaluated.get(&root).copied().unwrap_or(0);
    if let Err(error) = write_heartbeat_at(
        &heartbeat_path(&root),
        &heartbeat_for(finished, evaluated_ms),
    ) {
        let message = format!("写入 daemon 心跳失败（{}）：{error}", shorten_home(&root));
        emit_warning(json_mode, &message, seen_warnings);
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
            let mut lock_warnings = Vec::new();
            let Some(_lock) = try_vault_lock(workspace_root, multi, &mut lock_warnings) else {
                warnings.extend(lock_warnings);
                continue;
            };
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

    let (initial, initial_error) = match scope_for_fixed(fixed.as_ref()) {
        Ok(scope) => (scope, None),
        // Reminders are global and must keep working even if the workspace
        // registry is unreadable; the per-tick scope resolution below retries
        // and reports the error.
        Err(error) if fixed.is_none() => (
            Scope::default(),
            Some(format!("读取工作区登记表失败：{error}")),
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
            last_evaluated.retain(|root, _| scope.roots.contains(root));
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
                    let message =
                        format!("写入 daemon 心跳失败（{}）：{error}", shorten_home(root));
                    emit_warning(json_mode, &message, &mut seen_warnings);
                }
                let since_ms = last_evaluated
                    .get(root)
                    .copied()
                    .filter(|since| *since <= now)
                    .unwrap_or_else(|| now.saturating_sub(60_000));
                let thread_root = root.clone();
                let thread_options = options.clone();
                let tx = tick_tx.clone();
                in_flight.insert(root.clone());
                // Run each vault on its own thread so a slow note in one
                // workspace does not delay other workspaces or reminders.
                thread::spawn(move || {
                    let _lock = lock;
                    let result = run_due_since(&thread_root, since_ms, now, &thread_options);
                    let _ = tx.send(VaultTick::Done {
                        root: thread_root,
                        multi,
                        tick_now: now,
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
        format!("{} · 补发 {} 分钟", run.trigger, run.late_minutes)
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
                println!("  error: {error}");
            }
        }
        None => {
            let error = run.error.as_deref().unwrap_or("unknown error");
            println!("{time}  run {note} [{trigger}] → 未执行: {error}");
        }
    }
}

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

struct DaemonView {
    alive: bool,
    heartbeat_ms: Option<u64>,
    roots: Vec<String>,
    watching: bool,
}

fn daemon_view(scope_roots: &[PathBuf], now: u64) -> DaemonView {
    let mut fresh_roots: Vec<PathBuf> = Vec::new();
    let mut fresh_ms: Option<u64> = None;
    let mut latest_ms: Option<u64> = None;
    for root in scope_roots {
        let Some(beat) = read_heartbeat_at(&heartbeat_path(root)) else {
            continue;
        };
        latest_ms = Some(latest_ms.map_or(beat.heartbeat_ms, |ms| ms.max(beat.heartbeat_ms)));
        let fresh =
            beat.heartbeat_ms <= now && now.saturating_sub(beat.heartbeat_ms) <= HEARTBEAT_FRESH_MS;
        if fresh {
            fresh_roots.push(root.clone());
            fresh_ms = Some(fresh_ms.map_or(beat.heartbeat_ms, |ms| ms.max(beat.heartbeat_ms)));
        }
    }
    let alive = !fresh_roots.is_empty();
    let watching = alive && fresh_roots.len() == scope_roots.len();
    DaemonView {
        alive,
        heartbeat_ms: fresh_ms.or(latest_ms),
        roots: fresh_roots
            .iter()
            .map(|root| root.display().to_string())
            .collect(),
        watching,
    }
}

pub(crate) fn format_age(ms: u64) -> String {
    if ms < 60_000 {
        format!("{} 秒", ms / 1000)
    } else if ms < 3_600_000 {
        format!("{} 分钟", ms / 60_000)
    } else if ms < 86_400_000 {
        format!("{} 小时", ms / 3_600_000)
    } else {
        format!("{} 天", ms / 86_400_000)
    }
}

fn daemon_status_line(view: &DaemonView, scope_roots: &[PathBuf], now: u64) -> String {
    if view.alive {
        let beat = view.heartbeat_ms.unwrap_or(now);
        let status = format!("运行中（心跳 {}前）", format_age(now.saturating_sub(beat)));
        if view.watching {
            return format!("daemon: {status}");
        }
        let missing: Vec<String> = scope_roots
            .iter()
            .filter(|root| {
                !view
                    .roots
                    .iter()
                    .any(|watched| Path::new(watched) == root.as_path())
            })
            .map(|root| shorten_home(root))
            .collect();
        return format!(
            "daemon: {status}，但没有监听：{} —— 这些库的 @trigger 不会触发",
            missing.join("、")
        );
    }
    match view.heartbeat_ms {
        Some(beat) if beat > now => {
            "daemon: 未运行（心跳时间在未来，检查系统时钟）—— @trigger 不会自动触发".to_string()
        }
        Some(beat) => format!(
            "daemon: 未运行（最后心跳 {}前）—— @trigger 不会自动触发",
            format_age(now.saturating_sub(beat))
        ),
        None => "daemon: 未运行（没有心跳）—— @trigger 不会自动触发".to_string(),
    }
}

struct LastRuns {
    by_trigger: HashMap<(PathBuf, String, String), (HistoryEntry, bool)>,
    manual: HashMap<(PathBuf, String), HistoryEntry>,
}

impl LastRuns {
    fn get(&self, root: &Path, note: &str, trigger: &str) -> Option<(&HistoryEntry, bool, bool)> {
        if let Some((entry, late)) =
            self.by_trigger
                .get(&(root.to_path_buf(), note.to_string(), trigger.to_string()))
        {
            return Some((entry, false, *late));
        }
        self.manual
            .get(&(root.to_path_buf(), note.to_string()))
            .map(|entry| (entry, true, false))
    }
}

fn trigger_label_tokens(label: &str) -> impl Iterator<Item = (&str, bool)> {
    label.split(", ").map(|part| {
        let part = part.trim();
        match part.strip_suffix("（补发）") {
            Some(token) => (token, true),
            None => (part, false),
        }
    })
}

fn collect_last_runs(roots: &[PathBuf]) -> LastRuns {
    let mut runs = LastRuns {
        by_trigger: HashMap::new(),
        manual: HashMap::new(),
    };
    for root in roots {
        let Ok(entries) = read_history(root) else {
            continue;
        };
        for entry in entries {
            if let Some(label) = &entry.trigger {
                for (token, late) in trigger_label_tokens(label) {
                    let key = (root.clone(), entry.note.clone(), token.to_string());
                    let replace = runs
                        .by_trigger
                        .get(&key)
                        .is_none_or(|(prev, _)| entry.started_at_ms >= prev.started_at_ms);
                    if replace {
                        runs.by_trigger.insert(key, (entry.clone(), late));
                    }
                }
            } else {
                let key = (root.clone(), entry.note.clone());
                let replace = runs
                    .manual
                    .get(&key)
                    .is_none_or(|prev| entry.started_at_ms >= prev.started_at_ms);
                if replace {
                    runs.manual.insert(key, entry.clone());
                }
            }
        }
    }
    runs
}

fn trigger_line(info: &TriggerInfo, last_run: Option<(&HistoryEntry, bool, bool)>) -> String {
    let when = format!("{:<16}", info.next_run.as_deref().unwrap_or("—"));
    let mut line = format!(
        "{when}  {:<8}  {} ({})  [{}]",
        info.status, info.title, info.note, info.trigger
    );
    if let Some(message) = &info.message {
        line.push_str(&format!("  — {message}"));
    }
    if let Some((entry, manual, late)) = last_run {
        let mut last = format!(
            "上次 {} {}",
            format_local_minute(entry.started_at_ms),
            entry.status
        );
        if late {
            last.push_str("（补发）");
        }
        if manual {
            last.push_str("（手动）");
        }
        line.push_str(&format!("  · {last}"));
    }
    line
}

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
            println!("（暂无 @trigger）");
        }
    } else if triggers.is_empty() {
        println!("（暂无 @trigger）");
    } else {
        for (workspace_root, info) in &triggers {
            let last = last_runs.get(workspace_root, &info.note, &info.trigger);
            println!("{}", trigger_line(info, last));
        }
    }
    for warning in &warnings {
        eprintln!("notee: 警告: {warning}");
    }
    Ok(())
}
