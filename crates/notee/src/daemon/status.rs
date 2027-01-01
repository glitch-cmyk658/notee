use std::collections::HashMap;
use std::path::{Path, PathBuf};

use notee_core::{format_local_minute, read_history, HistoryEntry, TriggerInfo};

use crate::ui::shorten_home;

use super::heartbeat::{heartbeat_path, read_heartbeat_at, HEARTBEAT_FRESH_MS};

pub(super) struct DaemonView {
    pub(super) alive: bool,
    pub(super) heartbeat_ms: Option<u64>,
    pub(super) roots: Vec<String>,
    pub(super) watching: bool,
}

pub(super) fn daemon_view(scope_roots: &[PathBuf], now: u64) -> DaemonView {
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
        message!("{} 秒", "{} s", ms / 1000)
    } else if ms < 3_600_000 {
        message!("{} 分钟", "{} min", ms / 60_000)
    } else if ms < 86_400_000 {
        message!("{} 小时", "{} h", ms / 3_600_000)
    } else {
        message!("{} 天", "{} d", ms / 86_400_000)
    }
}

pub(super) fn daemon_status_line(view: &DaemonView, scope_roots: &[PathBuf], now: u64) -> String {
    if view.alive {
        let beat = view.heartbeat_ms.unwrap_or(now);
        let status = message!(
            "运行中（心跳 {}前）",
            "running (heartbeat {} ago)",
            format_age(now.saturating_sub(beat))
        );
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
        return message!(
            "daemon: {status}，但没有监听：{} —— 这些库的 @trigger 不会触发",
            "daemon: {status}, but @trigger will not run in unwatched vaults: {}",
            missing.join(tr!("、", ", "))
        );
    }
    match view.heartbeat_ms {
        Some(beat) if beat > now => {
            tr!("daemon: 未运行（心跳时间在未来，检查系统时钟）—— @trigger 不会自动触发","daemon: not running (future heartbeat, check system clock). @trigger will not run automatically.").to_string()
        }
        Some(beat) => message!("daemon: 未运行（最后心跳 {}前）—— @trigger 不会自动触发","daemon: not running (last heartbeat {} ago). @trigger will not run automatically.",
            format_age(now.saturating_sub(beat))
        ),
        None => tr!("daemon: 未运行（没有心跳）—— @trigger 不会自动触发","daemon: not running (no heartbeat). @trigger will not run automatically.").to_string(),
    }
}

pub(super) struct LastRuns {
    by_trigger: HashMap<(PathBuf, String, String), (HistoryEntry, bool)>,
    manual: HashMap<(PathBuf, String), HistoryEntry>,
}

impl LastRuns {
    pub(super) fn get(
        &self,
        root: &Path,
        note: &str,
        trigger: &str,
    ) -> Option<(&HistoryEntry, bool, bool)> {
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

pub(super) fn collect_last_runs(roots: &[PathBuf]) -> LastRuns {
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

pub(super) fn run_status_label(status: &str) -> &str {
    use notee_core::RunStatus;
    [RunStatus::Ok, RunStatus::Error, RunStatus::Timeout]
        .into_iter()
        .find(|value| value.as_str() == status)
        .map_or(status, |value| value.label(crate::language::current()))
}

pub(super) fn trigger_line(
    info: &TriggerInfo,
    last_run: Option<(&HistoryEntry, bool, bool)>,
) -> String {
    let when = format!("{:<16}", info.next_run.as_deref().unwrap_or("—"));
    let status = crate::ui::pad_right(
        crate::language::trigger_status_label(&info.status, crate::language::current()),
        8,
    );
    let mut line = format!(
        "{when}  {status}  {} ({})  [{}]",
        info.title, info.note, info.trigger
    );
    if let Some(message) = &info.message {
        line.push_str(&format!("  — {message}"));
    }
    if let Some((entry, manual, late)) = last_run {
        let mut last = message!(
            "上次 {} {}",
            "last run {} {}",
            format_local_minute(entry.started_at_ms),
            run_status_label(&entry.status)
        );
        if late {
            last.push_str(tr!("（补发）", " (late)"));
        }
        if manual {
            last.push_str(tr!("（手动）", " (manual)"));
        }
        line.push_str(&format!("  · {last}"));
    }
    line
}
