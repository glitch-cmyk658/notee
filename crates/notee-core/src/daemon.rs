use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::time::Duration;

use serde::Serialize;

use crate::ast::Trigger;
use crate::error::NoteeError;
use crate::exec::{run_reviewed_note_in, RunOptions, RunReport};
use crate::language::{diagnostics, localized, Language};
use crate::schedule::{
    content_fingerprint, format_local_minute, latest_match_minute_in, minute_of_ms, next_run_ms,
    trigger_display, FiredRecord, TriggerState,
};
use crate::vault::Vault;

/// How far back the daemon looks for triggers missed while asleep or stopped.
pub const CATCHUP_WINDOW_MS: u64 = 24 * 60 * 60 * 1000;

#[derive(Debug, Clone)]
pub struct ScheduleOptions {
    pub python: String,
    pub timeout: Duration,
}

#[derive(Debug, Clone)]
pub struct TriggerRun {
    pub note: String,
    pub title: String,
    pub trigger: String,
    pub report: Option<RunReport>,
    pub error: Option<String>,
    /// Minutes past the scheduled occurrence when a trigger is caught up after
    /// sleep/restart; `0` for on-time runs.
    pub late_minutes: u64,
}

#[derive(Debug, Clone, Default)]
pub struct TickReport {
    pub minute: i64,
    pub fired: Vec<TriggerRun>,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct TriggerInfo {
    pub note: String,
    pub title: String,
    pub trigger: String,
    /// `armed` / `fired` (one-shot already consumed) / `disabled` / `never`.
    pub status: String,
    pub next_run_ms: Option<u64>,
    pub next_run: Option<String>,
    pub message: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct TriggerList {
    pub triggers: Vec<TriggerInfo>,
    pub warnings: Vec<String>,
}

fn load_state(root: &Path, warnings: &mut Vec<String>) -> TriggerState {
    match TriggerState::load(root) {
        Ok(state) => state,
        Err(error) => {
            warnings.push(localized!(
                diagnostics(Language::Chinese),
                "无法读取触发器状态，已按空状态处理（{error}）",
                "Could not read trigger state, using an empty state ({error})"
            ));
            TriggerState::default()
        }
    }
}

fn canonical_root(root: &Path) -> Result<std::path::PathBuf, NoteeError> {
    fs::canonicalize(root).map_err(|source| NoteeError::io(root.display().to_string(), source))
}

fn missing_inputs_message(note: &str, required_inputs: &[String]) -> String {
    localized!(
        diagnostics(Language::Chinese),
        "{note}: 定时笔记缺少带默认值的 @input（{}）；已跳过该笔记的 @trigger",
        "{note}: missing @input defaults ({}), skipping @trigger for this note",
        required_inputs.join(", ")
    )
}

/// Evaluate all `@trigger` declarations for the minute containing `now_ms`
/// and run the notes that are due. Runs are recorded in `.state/history.jsonl`
/// by `run_note`; trigger state lives in `.state/triggers.json`.
pub fn run_due(root: &Path, now_ms: u64, opts: &ScheduleOptions) -> Result<TickReport, NoteeError> {
    run_due_since(root, now_ms.saturating_sub(60_000), now_ms, opts)
}

/// Like [`run_due`], but also catches up the latest missed occurrence for each
/// trigger whose minute is strictly after `since_ms`'s minute and up to
/// `now_ms` (bounded by [`CATCHUP_WINDOW_MS`]). Usually `since_ms` is the
/// previous tick or daemon heartbeat time. Each trigger fires at most once per
/// call; the latest matching minute is recorded so the same occurrence cannot
/// run again.
pub fn run_due_since(
    root: &Path,
    since_ms: u64,
    now_ms: u64,
    opts: &ScheduleOptions,
) -> Result<TickReport, NoteeError> {
    let root_abs = canonical_root(root)?;
    let mut warnings = Vec::new();
    let mut state = load_state(&root_abs, &mut warnings);
    let state_before = state.clone();

    let vault = Vault::load(&root_abs)?;
    warnings.extend(vault.warnings().iter().cloned());
    let lookback_start = since_ms.max(now_ms.saturating_sub(CATCHUP_WINDOW_MS));
    let minute = minute_of_ms(now_ms);
    let mut fired = Vec::new();

    for note in vault.notes() {
        if note.triggers.is_empty() {
            continue;
        }
        if !note.required_inputs.is_empty() {
            warnings.push(missing_inputs_message(
                &note.rel_path.to_string_lossy(),
                &note.required_inputs,
            ));
            continue;
        }
        let note_rel = note.rel_path.to_string_lossy().into_owned();
        let fingerprint = if note
            .triggers
            .iter()
            .any(|trigger| matches!(trigger, Trigger::At(_)))
        {
            Some(content_fingerprint(&note.text))
        } else {
            None
        };

        let mut due: Vec<(bool, String, i64)> = Vec::new();
        for trigger in &note.triggers {
            let display = trigger_display(trigger);
            let Some(matched_minute) = latest_match_minute_in(trigger, lookback_start, now_ms)
            else {
                continue;
            };
            // A one-shot `at` that was created/edited after its scheduled
            // minute must wait for the next occurrence (`next_run_ms` shows
            // tomorrow), not be caught up immediately from an old heartbeat.
            if matches!(trigger, Trigger::At(_))
                && matched_minute < minute
                && note.mtime_ms > u128::from((matched_minute.max(0) as u64).saturating_mul(60_000))
            {
                continue;
            }
            if let Some(record) = state.get(&note_rel, &display) {
                if record.last_fired_minute == matched_minute {
                    continue;
                }
                if matches!(trigger, Trigger::At(_))
                    && record.fingerprint.as_deref() == fingerprint.as_deref()
                {
                    continue;
                }
            }
            due.push((matches!(trigger, Trigger::At(_)), display, matched_minute));
        }
        if due.is_empty() {
            continue;
        }

        let label = due
            .iter()
            .map(|(_, display, _)| display.clone())
            .collect::<Vec<_>>()
            .join(", ");
        let late_minutes = due
            .iter()
            .map(|(_, _, matched_minute)| (minute - matched_minute).max(0) as u64)
            .max()
            .unwrap_or(0);
        let history_label = due
            .iter()
            .map(|(_, display, matched_minute)| {
                if *matched_minute < minute {
                    format!("{display}（补发）")
                } else {
                    display.clone()
                }
            })
            .collect::<Vec<_>>()
            .join(", ");
        let run_options = RunOptions {
            root: root_abs.clone(),
            python: opts.python.clone(),
            timeout: opts.timeout,
            inputs: BTreeMap::new(),
            trigger: Some(history_label),
        };
        // Earlier tasks or an editor can change this note during the tick.
        // Never apply a stale schedule to new code.
        match run_reviewed_note_in(
            &note.abs_path,
            &note.text,
            &run_options,
            diagnostics(Language::English),
        ) {
            Ok(report) => {
                for (is_at, display, matched_minute) in &due {
                    let record = if *is_at {
                        FiredRecord {
                            last_fired_minute: *matched_minute,
                            fingerprint: fingerprint.clone(),
                        }
                    } else {
                        FiredRecord {
                            last_fired_minute: *matched_minute,
                            fingerprint: None,
                        }
                    };
                    state.record(&note_rel, display, record);
                }
                fired.push(TriggerRun {
                    note: note_rel.clone(),
                    title: note.title.clone(),
                    trigger: label,
                    report: Some(report),
                    error: None,
                    late_minutes,
                });
            }
            Err(error) => {
                fired.push(TriggerRun {
                    note: note_rel,
                    title: note.title.clone(),
                    trigger: label,
                    report: None,
                    error: Some(error.to_string()),
                    late_minutes,
                });
            }
        }
    }

    if state != state_before {
        if let Err(error) = state.save(&root_abs) {
            warnings.push(localized!(
                diagnostics(Language::Chinese),
                "保存触发器状态失败：{error}",
                "Failed to save trigger state: {error}"
            ));
        }
    }

    Ok(TickReport {
        minute,
        fired,
        warnings,
    })
}

/// List every `@trigger` in the vault with its next run time (when armed).
pub fn list_triggers(root: &Path, now_ms: u64) -> Result<TriggerList, NoteeError> {
    let root_abs = canonical_root(root)?;
    let mut warnings = Vec::new();
    let state = load_state(&root_abs, &mut warnings);
    let vault = Vault::load(&root_abs)?;
    warnings.extend(vault.warnings().iter().cloned());
    let mut triggers = Vec::new();

    for note in vault.notes() {
        if note.triggers.is_empty() {
            continue;
        }
        let note_rel = note.rel_path.to_string_lossy().into_owned();
        let fingerprint = content_fingerprint(&note.text);
        for trigger in &note.triggers {
            let display = trigger_display(trigger);
            if !note.required_inputs.is_empty() {
                triggers.push(TriggerInfo {
                    note: note_rel.clone(),
                    title: note.title.clone(),
                    trigger: display,
                    status: "disabled".to_string(),
                    next_run_ms: None,
                    next_run: None,
                    message: Some(localized!(
                        diagnostics(Language::Chinese),
                        "缺少带默认值的 @input: {}",
                        "Missing @input defaults: {}",
                        note.required_inputs.join(", ")
                    )),
                });
                continue;
            }
            if matches!(trigger, Trigger::At(_)) {
                if let Some(record) = state.get(&note_rel, &display) {
                    if record.fingerprint.as_deref() == Some(fingerprint.as_str()) {
                        triggers.push(TriggerInfo {
                            note: note_rel.clone(),
                            title: note.title.clone(),
                            trigger: display,
                            status: "fired".to_string(),
                            next_run_ms: None,
                            next_run: None,
                            message: Some(localized!(
                                diagnostics(Language::Chinese),
                                "一次性触发已执行；修改笔记内容后会重新武装",
                                "One-time trigger already fired. Edit the note to enable it again."
                            )),
                        });
                        continue;
                    }
                }
            }
            match next_run_ms(trigger, now_ms) {
                Some(next_ms) => triggers.push(TriggerInfo {
                    note: note_rel.clone(),
                    title: note.title.clone(),
                    trigger: display,
                    status: "armed".to_string(),
                    next_run_ms: Some(next_ms),
                    next_run: Some(format_local_minute(next_ms)),
                    message: None,
                }),
                None => triggers.push(TriggerInfo {
                    note: note_rel.clone(),
                    title: note.title.clone(),
                    trigger: display,
                    status: "never".to_string(),
                    next_run_ms: None,
                    next_run: None,
                    message: Some(localized!(
                        diagnostics(Language::Chinese),
                        "未来 9 年内没有匹配时间（检查 cron 日期）",
                        "No matching time in the next 9 years (check the cron date)"
                    )),
                }),
            }
        }
    }

    // Soonest upcoming first; fired/disabled/never keep vault order after them.
    triggers.sort_by_key(|info| info.next_run_ms.unwrap_or(u64::MAX));

    Ok(TriggerList { triggers, warnings })
}
