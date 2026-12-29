use std::fs;
use std::path::Path;

use notee_core::{
    due_reminders, format_local_minute, mark_fired, now_ms, parse_remind_words, schedule_label,
    NoteeError, Reminder, ReminderStore, REMINDER_FORMAT_VERSION,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::daemon::format_age;
use crate::notify;
use crate::workspace;

const REMINDERS_FILE: &str = "reminders.json";
const REMINDER_HEARTBEAT_FILE: &str = "remind-daemon.json";
const HEARTBEAT_VERSION: u32 = 1;
const HEARTBEAT_FRESH_MS: u64 = 120_000;

#[derive(Debug, Clone, Serialize, Deserialize)]
struct RemindHeartbeat {
    #[serde(default = "heartbeat_version")]
    version: u32,
    #[serde(default)]
    pid: u32,
    #[serde(default)]
    heartbeat_ms: u64,
}

fn heartbeat_version() -> u32 {
    HEARTBEAT_VERSION
}

struct ServiceStatus {
    running: bool,
    heartbeat_ms: Option<u64>,
    future: bool,
}

fn service_status(state_dir: &Path, now: u64) -> ServiceStatus {
    let path = state_dir.join(REMINDER_HEARTBEAT_FILE);
    let beat = fs::read_to_string(&path)
        .ok()
        .and_then(|text| serde_json::from_str::<RemindHeartbeat>(&text).ok())
        .filter(|beat| beat.heartbeat_ms > 0 && beat.version <= HEARTBEAT_VERSION);
    let Some(beat) = beat else {
        return ServiceStatus {
            running: false,
            heartbeat_ms: None,
            future: false,
        };
    };
    if beat.heartbeat_ms > now {
        return ServiceStatus {
            running: false,
            heartbeat_ms: Some(beat.heartbeat_ms),
            future: true,
        };
    }
    ServiceStatus {
        running: now.saturating_sub(beat.heartbeat_ms) <= HEARTBEAT_FRESH_MS,
        heartbeat_ms: Some(beat.heartbeat_ms),
        future: false,
    }
}

fn service_line(status: &ServiceStatus, now: u64) -> String {
    if status.running {
        let beat = status.heartbeat_ms.unwrap_or(now);
        return format!(
            "提醒服务：运行中（心跳 {}前）",
            format_age(now.saturating_sub(beat))
        );
    }
    if status.future {
        return "提醒服务：未运行（心跳时间在未来）—— 到点的提醒不会弹出来".to_string();
    }
    match status.heartbeat_ms {
        Some(beat) => format!(
            "提醒服务：未运行（最后心跳 {}前）—— 到点的提醒不会弹出来",
            format_age(now.saturating_sub(beat))
        ),
        None => "提醒服务：未运行—— 到点的提醒不会弹出来".to_string(),
    }
}

fn load_store(path: &Path) -> Result<ReminderStore, NoteeError> {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(source) if source.kind() == std::io::ErrorKind::NotFound => {
            return Ok(ReminderStore::default());
        }
        Err(source) => return Err(NoteeError::io(path.display().to_string(), source)),
    };
    let mut store: ReminderStore = serde_json::from_str(&text).map_err(|error| {
        NoteeError::Invalid(format!("提醒文件损坏（{}）：{error}", path.display()))
    })?;
    if store.version > REMINDER_FORMAT_VERSION {
        return Err(NoteeError::Invalid(format!(
            "提醒文件版本 {} 太新（当前支持 {}）：{}",
            store.version,
            REMINDER_FORMAT_VERSION,
            path.display()
        )));
    }
    store.version = REMINDER_FORMAT_VERSION;
    if store.next_id == 0 {
        store.next_id = 1;
    }
    Ok(store)
}

fn save_store(path: &Path, store: &ReminderStore) -> Result<(), NoteeError> {
    workspace::atomic_write_json(path, store)
}

fn write_heartbeat(path: &Path, now: u64) -> Result<(), NoteeError> {
    let beat = RemindHeartbeat {
        version: HEARTBEAT_VERSION,
        pid: std::process::id(),
        heartbeat_ms: now,
    };
    workspace::atomic_write_json(path, &beat)
}

fn reminder_json(reminder: &Reminder, now: u64) -> Value {
    json!({
        "id": reminder.id,
        "text": reminder.text,
        "kind": reminder.kind,
        "time": reminder.time,
        "date": reminder.date,
        "schedule": schedule_label(reminder, now),
        "created_ms": reminder.created_ms,
        "last_fired_minute": reminder.last_fired_minute,
    })
}

fn print_json(payload: Value) {
    println!(
        "{}",
        serde_json::to_string(&payload).unwrap_or_else(|_| "{}".to_string())
    );
}

/// `notee remind ...`: add, list, or cancel lightweight reminders.
pub fn run_remind(args: &[String], json_mode: bool) -> Result<(), NoteeError> {
    let now = now_ms();
    let state_dir = workspace::default_state_dir()?;
    let path = state_dir.join(REMINDERS_FILE);
    let first = args.first().map(String::as_str);
    if args.is_empty() || (args.len() == 1 && matches!(first, Some("list" | "ls" | "列表"))) {
        return list_reminders(&state_dir, &path, now, json_mode);
    }
    match first {
        Some("cancel" | "rm" | "取消") => cancel_reminder(args, &path, now, json_mode),
        _ => add_reminder(args, &state_dir, &path, now, json_mode),
    }
}

fn list_reminders(
    state_dir: &Path,
    path: &Path,
    now: u64,
    json_mode: bool,
) -> Result<(), NoteeError> {
    let store = load_store(path)?;
    let status = service_status(state_dir, now);
    if json_mode {
        let reminders: Vec<Value> = store
            .reminders
            .iter()
            .map(|reminder| reminder_json(reminder, now))
            .collect();
        print_json(json!({
            "ok": true,
            "command": "remind",
            "action": "list",
            "daemon": {
                "running": status.running,
                "heartbeat_ms": status.heartbeat_ms,
            },
            "reminders": reminders,
        }));
        return Ok(());
    }
    println!("{}", service_line(&status, now));
    if store.reminders.is_empty() {
        println!("还没有提醒。用 `notee remind 17:00 吃药` 这样加一条。");
        return Ok(());
    }
    for reminder in &store.reminders {
        let mut line = format!(
            "#{}  {}  {}",
            reminder.id,
            schedule_label(reminder, now),
            reminder.text
        );
        if let Some(last) = reminder.last_fired_minute {
            let last_ms = (last.max(0) as u64).saturating_mul(60_000);
            line.push_str(&format!("  · 上次 {}", format_local_minute(last_ms)));
        }
        println!("{line}");
    }
    println!("取消某条：notee remind cancel <编号>");
    Ok(())
}

fn add_reminder(
    args: &[String],
    state_dir: &Path,
    path: &Path,
    now: u64,
    json_mode: bool,
) -> Result<(), NoteeError> {
    let request = parse_remind_words(args, now)?;
    let _lock = workspace::acquire_file_lock(&workspace::lock_path_for(path))?;
    let mut store = load_store(path)?;
    let reminder = Reminder {
        id: store.allocate_id(),
        text: request.text,
        kind: request.kind,
        time: request.time,
        date: request.date,
        created_ms: now,
        last_fired_minute: None,
    };
    store.reminders.push(reminder.clone());
    save_store(path, &store)?;
    let status = service_status(state_dir, now);
    if json_mode {
        print_json(json!({
            "ok": true,
            "command": "remind",
            "action": "add",
            "reminder": reminder_json(&reminder, now),
            "daemon": {
                "running": status.running,
                "heartbeat_ms": status.heartbeat_ms,
            },
        }));
    } else {
        println!(
            "已添加提醒 #{}：{} {}",
            reminder.id,
            schedule_label(&reminder, now),
            reminder.text
        );
        if !status.running {
            eprintln!(
                "notee: 注意: 提醒服务没在运行，到点不会自动弹通知（启动 notee-daemon.service 或运行 `notee daemon`）"
            );
        }
    }
    Ok(())
}

fn cancel_reminder(
    args: &[String],
    path: &Path,
    now: u64,
    json_mode: bool,
) -> Result<(), NoteeError> {
    if args.len() != 2 {
        return Err(NoteeError::Invalid(
            "用法：notee remind cancel <编号>".to_string(),
        ));
    }
    let raw = args[1].trim().trim_start_matches('#');
    let id: u64 = raw.parse().map_err(|_| {
        NoteeError::Invalid(format!(
            "提醒编号要是数字，比如：notee remind cancel 3（收到 “{}”）",
            args[1]
        ))
    })?;
    let _lock = workspace::acquire_file_lock(&workspace::lock_path_for(path))?;
    let mut store = load_store(path)?;
    let Some(index) = store
        .reminders
        .iter()
        .position(|reminder| reminder.id == id)
    else {
        return Err(NoteeError::Invalid(format!("没有编号为 {id} 的提醒")));
    };
    let removed = store.reminders.remove(index);
    save_store(path, &store)?;
    if json_mode {
        print_json(json!({
            "ok": true,
            "command": "remind",
            "action": "cancel",
            "id": id,
            "reminder": reminder_json(&removed, now),
        }));
    } else {
        println!(
            "已取消提醒 #{}：{} {}",
            id,
            schedule_label(&removed, now),
            removed.text
        );
    }
    Ok(())
}

/// Called once per daemon minute: refresh the remind-service heartbeat and
/// deliver any due reminders. Safe to call from multiple daemons because the
/// whole read/notify/save cycle runs under the reminders file lock.
pub fn daemon_tick(json_mode: bool, now: u64, warn: &mut dyn FnMut(String)) {
    if let Err(error) = try_daemon_tick(json_mode, now, warn) {
        warn(error.to_string());
    }
}

fn try_daemon_tick(
    json_mode: bool,
    now: u64,
    warn: &mut dyn FnMut(String),
) -> Result<(), NoteeError> {
    let state_dir = workspace::default_state_dir()?;
    let path = state_dir.join(REMINDERS_FILE);
    let _lock = workspace::acquire_file_lock(&workspace::lock_path_for(&path))?;
    let mut store = load_store(&path)?;
    if let Err(error) = write_heartbeat(&state_dir.join(REMINDER_HEARTBEAT_FILE), now) {
        warn(format!("写入提醒服务心跳失败：{error}"));
    }
    let due = due_reminders(&store, now);
    if due.is_empty() {
        return Ok(());
    }
    let mut fired = Vec::new();
    let mut changed = false;
    for item in &due {
        let sent = notify::notify_reminder(&item.text, &item.schedule, item.late_minutes);
        if sent {
            mark_fired(&mut store, item);
            changed = true;
        } else {
            warn(format!(
                "桌面通知发送失败（notify-send 不可用、超时或返回非零），下一分钟重试：{}",
                item.text
            ));
        }
        fired.push((item.clone(), sent));
    }
    if changed {
        if let Err(error) = save_store(&path, &store) {
            warn(format!("保存提醒状态失败（下分钟可能重复提醒）：{error}"));
        }
    }
    for (item, sent) in &fired {
        if json_mode {
            print_json(json!({
                "event": "remind",
                "id": item.id,
                "text": item.text,
                "kind": item.kind,
                "schedule": item.schedule,
                "scheduled_ms": item.scheduled_ms,
                "late_minutes": item.late_minutes,
                "notified": sent,
            }));
        } else {
            let when = if item.late_minutes > 0 {
                format!("{} · 补发 {} 分钟", item.schedule, item.late_minutes)
            } else {
                item.schedule.clone()
            };
            let status = if *sent {
                String::new()
            } else {
                " → 通知失败，稍后重试".to_string()
            };
            println!(
                "{now}  remind #{} {} [{when}]{status}",
                item.id,
                item.text,
                now = notee_core::format_local_ms(now)
            );
        }
    }
    Ok(())
}
