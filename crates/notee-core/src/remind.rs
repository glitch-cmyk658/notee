//! Lightweight standalone reminders (`notee remind`).
//!
//! Reminders are deliberately independent from notes/vaults: a single command
//! stores a time + text in `~/.local/state/notee/reminders.json`, and the
//! regular daemon delivers desktop notifications when they are due.

use crate::language::Language;
use serde::{Deserialize, Serialize};

use crate::ast::Trigger;
use crate::error::NoteeError;
use crate::schedule::{local_time, minute_of_ms, next_run_ms, LocalTime};

pub const REMINDER_FORMAT_VERSION: u32 = 1;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ReminderKind {
    Daily,
    Once,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Reminder {
    pub id: u64,
    pub text: String,
    pub kind: ReminderKind,
    /// Canonical local time, e.g. `08:00`.
    pub time: String,
    /// Local date `YYYY-MM-DD` for one-shot reminders; `None` for daily ones.
    #[serde(default)]
    pub date: Option<String>,
    pub created_ms: u64,
    /// Minute index of the last scheduled occurrence that fired (daily only).
    #[serde(default)]
    pub last_fired_minute: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ReminderStore {
    #[serde(default = "default_version")]
    pub version: u32,
    #[serde(default = "default_next_id")]
    pub next_id: u64,
    #[serde(default)]
    pub reminders: Vec<Reminder>,
}

fn default_version() -> u32 {
    REMINDER_FORMAT_VERSION
}

fn default_next_id() -> u64 {
    1
}

impl Default for ReminderStore {
    fn default() -> Self {
        Self {
            version: REMINDER_FORMAT_VERSION,
            next_id: 1,
            reminders: Vec::new(),
        }
    }
}

impl ReminderStore {
    /// Reserve a fresh stable id. Existing ids are never reused after cancel.
    pub fn allocate_id(&mut self) -> u64 {
        let max_existing = self.reminders.iter().map(|r| r.id).max().unwrap_or(0);
        let id = self.next_id.max(max_existing.saturating_add(1)).max(1);
        self.next_id = id.saturating_add(1);
        id
    }
}

/// What the user asked to add, after resolving relative dates like tomorrow.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewReminder {
    pub text: String,
    pub kind: ReminderKind,
    pub time: String,
    pub date: Option<String>,
}

/// One reminder occurrence that is due at the evaluated time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DueReminder {
    pub id: u64,
    pub text: String,
    pub kind: ReminderKind,
    pub schedule: String,
    pub scheduled_ms: u64,
    pub late_minutes: u64,
}

fn parse_time(input: &str) -> Option<(u32, u32)> {
    let (hour, minute) = input.split_once(':')?;
    if hour.is_empty() || minute.is_empty() || minute.contains(':') || hour.contains(':') {
        return None;
    }
    if !hour.chars().all(|c| c.is_ascii_digit()) || !minute.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    if hour.len() > 2 || minute.len() != 2 {
        return None;
    }
    let hour: u32 = hour.parse().ok()?;
    let minute: u32 = minute.parse().ok()?;
    (hour <= 23 && minute <= 59).then_some((hour, minute))
}

fn canonical_time(hour: u32, minute: u32) -> String {
    format!("{hour:02}:{minute:02}")
}

fn epoch_secs(ms: u64) -> i64 {
    (ms / 1000).min(i64::MAX as u64) as i64
}

fn date_of(local: &LocalTime) -> String {
    format!("{:04}-{:02}-{:02}", local.year, local.month, local.day)
}

fn date_of_ms(ms: u64) -> String {
    date_of(&local_time(epoch_secs(ms)))
}

fn parse_date(input: &str) -> Option<(i32, u32, u32)> {
    let mut parts = input.split('-');
    let year = parts.next()?.parse().ok()?;
    let month = parts.next()?.parse().ok()?;
    let day = parts.next()?.parse().ok()?;
    if parts.next().is_some() {
        return None;
    }
    ((1..=12).contains(&month) && (1..=31).contains(&day)).then_some((year, month, day))
}

/// Convert a local calendar date+time to epoch ms using the system timezone.
fn epoch_ms_for_local(year: i32, month: u32, day: u32, hour: u32, minute: u32) -> Option<i64> {
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    tm.tm_year = year - 1900;
    tm.tm_mon = (month as i32) - 1;
    tm.tm_mday = day as i32;
    tm.tm_hour = hour as i32;
    tm.tm_min = minute as i32;
    tm.tm_sec = 0;
    tm.tm_isdst = -1;
    let secs = unsafe { libc::mktime(&mut tm) };
    (secs != -1).then_some(secs as i64 * 1000)
}

/// Like [`epoch_ms_for_local`], but confirms the resolved timestamp still
/// falls on the requested local calendar date. This accepts `mktime`'s
/// normalization of nonexistent DST-gap times (02:30 -> 03:30 on the same
/// day) while rejecting any jump to a different day.
fn local_datetime_ms(year: i32, month: u32, day: u32, hour: u32, minute: u32) -> Option<u64> {
    let ms = epoch_ms_for_local(year, month, day, hour, minute)?;
    let ms = u64::try_from(ms).ok()?;
    let local = local_time(epoch_secs(ms));
    (local.year == year && local.month == month && local.day == day).then_some(ms)
}

/// Calendar date `delta` days away from the given local date. Uses local noon
/// so DST transitions (23h/25h days) cannot land on the wrong day.
fn shift_local_date(year: i32, month: u32, day: u32, delta: i32) -> Option<(i32, u32, u32)> {
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    tm.tm_year = year - 1900;
    tm.tm_mon = (month as i32) - 1;
    tm.tm_mday = day as i32 + delta;
    tm.tm_hour = 12;
    tm.tm_min = 0;
    tm.tm_sec = 0;
    tm.tm_isdst = -1;
    let secs = unsafe { libc::mktime(&mut tm) };
    if secs == -1 {
        return None;
    }
    let local = local_time(secs as i64);
    Some((local.year, local.month, local.day))
}

fn format_ymd((year, month, day): (i32, u32, u32)) -> String {
    format!("{year:04}-{month:02}-{day:02}")
}

/// Parse `notee remind` arguments into a concrete reminder request.
///
/// Accepted forms:
/// - `17:00 去看电路实验` (today, or tomorrow if that time already passed)
/// - `tomorrow 09:30 交作业` / `明天 09:30 交作业`
/// - `daily 08:00 吃药` / `每天 08:00 吃药`
pub fn parse_remind_words(words: &[String], now_ms: u64) -> Result<NewReminder, NoteeError> {
    parse_remind_words_in(words, now_ms, Language::Chinese)
}

pub fn parse_remind_words_in(
    words: &[String],
    now_ms: u64,
    lang: Language,
) -> Result<NewReminder, NoteeError> {
    if words.is_empty() {
        return Err(NoteeError::Invalid(
            lang.text(
                "缺少提醒时间和内容；用法：notee remind 17:00 内容",
                "Expected time and text, e.g. notee remind 17:00 Take a break",
            )
            .to_string(),
        ));
    }
    let first = words[0].trim();
    let lower = first.to_ascii_lowercase();
    let (mode, rest): (&str, &[String]) = match lower.as_str() {
        "daily" | "每天" | "每日" => ("daily", &words[1..]),
        "tomorrow" | "明天" => ("tomorrow", &words[1..]),
        _ => ("once", words),
    };
    let Some(time_token) = rest.first() else {
        return Err(NoteeError::Invalid(
            lang.text(
                "缺少时间；用法：notee remind daily 08:00 吃药",
                "Missing time, e.g. notee remind daily 08:00 Breakfast",
            )
            .to_string(),
        ));
    };
    let Some((hour, minute)) = parse_time(time_token.trim()) else {
        return Err(NoteeError::Invalid(match lang {
            Language::Chinese => format!(
                "看不懂时间 “{}”，请用 24 小时制 HH:MM，比如 17:00",
                time_token.trim()
            ),
            Language::English => format!(
                "Invalid time “{}”. Use 24-hour HH:MM, e.g. 17:00",
                time_token.trim()
            ),
        }));
    };
    let text = rest[1..]
        .iter()
        .map(|part| part.trim())
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    if text.is_empty() {
        return Err(NoteeError::Invalid(
            lang.text(
                "提醒内容不能为空，比如：notee remind 17:00 吃药",
                "Missing reminder text, e.g. notee remind 17:00 Take a break",
            )
            .to_string(),
        ));
    }
    let time = canonical_time(hour, minute);
    if mode == "daily" {
        return Ok(NewReminder {
            text,
            kind: ReminderKind::Daily,
            time,
            date: None,
        });
    }
    let trigger = Trigger::At(time.clone());
    let now_local = local_time(epoch_secs(now_ms));
    let date = if mode == "tomorrow" {
        let tomorrow = shift_local_date(now_local.year, now_local.month, now_local.day, 1)
            .ok_or_else(|| {
                NoteeError::Invalid(match lang {
                    Language::Chinese => format!("无法计算明天 {time} 的时间"),
                    Language::English => format!("Cannot calculate tomorrow at {time}"),
                })
            })?;
        local_datetime_ms(tomorrow.0, tomorrow.1, tomorrow.2, hour, minute).ok_or_else(|| {
            NoteeError::Invalid(match lang {
                Language::Chinese => format!("无法计算明天 {time} 的时间"),
                Language::English => format!("Cannot calculate tomorrow at {time}"),
            })
        })?;
        format_ymd(tomorrow)
    } else {
        let target = next_run_ms(&trigger, now_ms).ok_or_else(|| {
            NoteeError::Invalid(match lang {
                Language::Chinese => format!("无法计算 {time} 的下一次提醒时间"),
                Language::English => format!("Cannot calculate next reminder at {time}"),
            })
        })?;
        date_of_ms(target)
    };
    Ok(NewReminder {
        text,
        kind: ReminderKind::Once,
        time,
        date: Some(date),
    })
}

/// Human-friendly schedule label relative to `now_ms`.
pub fn schedule_label(reminder: &Reminder, now_ms: u64) -> String {
    schedule_label_in(reminder, now_ms, Language::Chinese)
}

pub fn schedule_label_in(reminder: &Reminder, now_ms: u64, lang: Language) -> String {
    match reminder.kind {
        ReminderKind::Daily => format!("{} {}", lang.text("每天", "Daily"), reminder.time),
        ReminderKind::Once => {
            let Some(date) = reminder.date.as_deref() else {
                return reminder.time.clone();
            };
            let now_local = local_time(epoch_secs(now_ms));
            let today = date_of(&now_local);
            let tomorrow = shift_local_date(now_local.year, now_local.month, now_local.day, 1)
                .map(format_ymd)
                .unwrap_or_default();
            let yesterday = shift_local_date(now_local.year, now_local.month, now_local.day, -1)
                .map(format_ymd)
                .unwrap_or_default();
            if date == today {
                format!("{} {}", lang.text("今天", "Today"), reminder.time)
            } else if date == tomorrow {
                format!("{} {}", lang.text("明天", "Tomorrow"), reminder.time)
            } else if date == yesterday {
                format!("{} {}", lang.text("昨天", "Yesterday"), reminder.time)
            } else if date.starts_with(&today[..today.len().min(5)]) {
                let month_day = date.get(5..).unwrap_or(date);
                format!("{month_day} {}", reminder.time)
            } else {
                format!("{date} {}", reminder.time)
            }
        }
    }
}

/// All reminders that should fire at `now_ms`.
///
/// Daily reminders fire once per occurrence; if one was missed it catches up
/// the latest occurrence (today's, or yesterday's when today's time is still
/// ahead), so a sleeping computer does not replay days of notifications.
/// One-shot reminders fire once when their scheduled minute has arrived (late
/// if the daemon was not running) and are removed by [`mark_fired`].
pub fn due_reminders(store: &ReminderStore, now_ms: u64) -> Vec<DueReminder> {
    let now_minute = minute_of_ms(now_ms);
    let now_local = local_time(epoch_secs(now_ms));
    let mut due = Vec::new();
    for reminder in &store.reminders {
        let Some((hour, minute)) = parse_time(&reminder.time) else {
            continue;
        };
        match reminder.kind {
            ReminderKind::Daily => {
                let Some(today_ms) =
                    local_datetime_ms(now_local.year, now_local.month, now_local.day, hour, minute)
                else {
                    continue;
                };
                let today_minute = (today_ms / 60_000) as i64;
                let candidate = if today_minute <= now_minute {
                    today_minute
                } else {
                    let Some((year, month, day)) =
                        shift_local_date(now_local.year, now_local.month, now_local.day, -1)
                    else {
                        continue;
                    };
                    let Some(yesterday_ms) = local_datetime_ms(year, month, day, hour, minute)
                    else {
                        continue;
                    };
                    (yesterday_ms / 60_000) as i64
                };
                // Never fire for a future occurrence (defensive around odd DST
                // transitions and clock changes).
                if candidate > now_minute {
                    continue;
                }
                if candidate <= minute_of_ms(reminder.created_ms) {
                    continue;
                }
                if reminder
                    .last_fired_minute
                    .is_some_and(|last| last >= candidate)
                {
                    continue;
                }
                due.push(DueReminder {
                    id: reminder.id,
                    text: reminder.text.clone(),
                    kind: reminder.kind,
                    schedule: schedule_label(reminder, now_ms),
                    scheduled_ms: u64::try_from(candidate).unwrap_or(0).saturating_mul(60_000),
                    late_minutes: (now_minute - candidate).max(0) as u64,
                });
            }
            ReminderKind::Once => {
                let Some((year, month, day)) = reminder.date.as_deref().and_then(parse_date) else {
                    continue;
                };
                let Some(scheduled_ms) = local_datetime_ms(year, month, day, hour, minute) else {
                    continue;
                };
                let scheduled_minute = (scheduled_ms / 60_000) as i64;
                if scheduled_minute > now_minute {
                    continue;
                }
                due.push(DueReminder {
                    id: reminder.id,
                    text: reminder.text.clone(),
                    kind: reminder.kind,
                    schedule: schedule_label(reminder, now_ms),
                    scheduled_ms,
                    late_minutes: (now_minute - scheduled_minute).max(0) as u64,
                });
            }
        }
    }
    due.sort_by_key(|item| (item.scheduled_ms, item.id));
    due
}

/// Apply a delivered reminder to the store: one-shot reminders are removed,
/// daily reminders record the occurrence minute so they are not fired twice.
pub fn mark_fired(store: &mut ReminderStore, due: &DueReminder) {
    match due.kind {
        ReminderKind::Once => store.reminders.retain(|reminder| reminder.id != due.id),
        ReminderKind::Daily => {
            let scheduled_minute = (due.scheduled_ms / 60_000) as i64;
            if let Some(reminder) = store
                .reminders
                .iter_mut()
                .find(|reminder| reminder.id == due.id)
            {
                reminder.last_fired_minute = Some(scheduled_minute);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(list: &[&str]) -> Vec<String> {
        list.iter().map(|item| item.to_string()).collect()
    }

    fn local_ms(year: i32, month: u32, day: u32, hour: u32, minute: u32) -> u64 {
        epoch_ms_for_local(year, month, day, hour, minute).unwrap() as u64
    }

    fn reminder(
        id: u64,
        kind: ReminderKind,
        time: &str,
        date: Option<&str>,
        created_ms: u64,
    ) -> Reminder {
        Reminder {
            id,
            text: format!("text-{id}"),
            kind,
            time: time.to_string(),
            date: date.map(str::to_string),
            created_ms,
            last_fired_minute: None,
        }
    }

    #[test]
    fn parse_time_accepts_24h_hhmm() {
        assert_eq!(parse_time("17:00"), Some((17, 0)));
        assert_eq!(parse_time("8:05"), Some((8, 5)));
        assert_eq!(parse_time("00:00"), Some((0, 0)));
        assert_eq!(parse_time("23:59"), Some((23, 59)));
        assert_eq!(parse_time("24:00"), None);
        assert_eq!(parse_time("12:60"), None);
        assert_eq!(parse_time("12:5"), None);
        assert_eq!(parse_time("abc"), None);
        assert_eq!(parse_time("12:00:00"), None);
    }

    #[test]
    fn parse_words_resolves_today_tomorrow_and_daily() {
        // 2026-12-27 16:00 local
        let now = local_ms(2026, 12, 27, 16, 0);
        let today = parse_remind_words(&words(&["17:00", "去看", "电路实验"]), now).unwrap();
        assert_eq!(today.kind, ReminderKind::Once);
        assert_eq!(today.time, "17:00");
        assert_eq!(today.date.as_deref(), Some("2026-12-27"));
        assert_eq!(today.text, "去看 电路实验");

        // A time that already passed rolls to tomorrow.
        let passed = parse_remind_words(&words(&["09:00", "已经过了"]), now).unwrap();
        assert_eq!(passed.date.as_deref(), Some("2026-12-28"));

        let tomorrow = parse_remind_words(&words(&["tomorrow", "09:30", "交作业"]), now).unwrap();
        assert_eq!(tomorrow.date.as_deref(), Some("2026-12-28"));
        // "tomorrow 17:00" is still tomorrow even though 17:00 is later today.
        let tomorrow_evening =
            parse_remind_words(&words(&["明天", "17:00", "交作业"]), now).unwrap();
        assert_eq!(tomorrow_evening.date.as_deref(), Some("2026-12-28"));

        let daily = parse_remind_words(&words(&["daily", "8:00", "吃药"]), now).unwrap();
        assert_eq!(daily.kind, ReminderKind::Daily);
        assert_eq!(daily.time, "08:00");
        assert_eq!(daily.date, None);

        let daily_cn = parse_remind_words(&words(&["每天", "08:00", "吃药"]), now).unwrap();
        assert_eq!(daily_cn.kind, ReminderKind::Daily);
    }

    #[test]
    fn parse_words_reports_clear_errors() {
        let now = local_ms(2026, 12, 27, 16, 0);
        let error = parse_remind_words(&words(&[]), now).unwrap_err();
        assert!(error.to_string().contains("用法"), "{error}");
        let error = parse_remind_words(&words(&["25:00", "x"]), now).unwrap_err();
        assert!(error.to_string().contains("24 小时制"), "{error}");
        let error = parse_remind_words(&words(&["17:00"]), now).unwrap_err();
        assert!(error.to_string().contains("内容不能为空"), "{error}");
        let error = parse_remind_words(&words(&["daily", "08:00"]), now).unwrap_err();
        assert!(error.to_string().contains("内容不能为空"), "{error}");
    }

    #[test]
    fn schedule_labels_are_relative_to_today() {
        let now = local_ms(2026, 12, 27, 16, 0);
        let daily = reminder(1, ReminderKind::Daily, "08:00", None, now);
        assert_eq!(schedule_label(&daily, now), "每天 08:00");
        for (date, expected) in [
            ("2026-12-27", "今天 17:00"),
            ("2026-12-28", "明天 17:00"),
            ("2026-12-26", "昨天 17:00"),
            ("2026-12-30", "12-30 17:00"),
            ("2027-01-02", "2027-01-02 17:00"),
        ] {
            let once = reminder(2, ReminderKind::Once, "17:00", Some(date), now);
            assert_eq!(schedule_label(&once, now), expected);
        }
    }

    #[test]
    fn daily_due_fires_once_and_catches_up_latest_occurrence() {
        // Created at 07:00; due at 08:00.
        let created = local_ms(2026, 12, 27, 7, 0);
        let daily = reminder(1, ReminderKind::Daily, "08:00", None, created);
        let store = ReminderStore {
            reminders: vec![daily.clone()],
            ..Default::default()
        };
        assert!(due_reminders(&store, local_ms(2026, 12, 27, 7, 59)).is_empty());
        let due = due_reminders(&store, local_ms(2026, 12, 27, 8, 0));
        assert_eq!(due.len(), 1);
        assert_eq!(due[0].late_minutes, 0);
        assert_eq!(due[0].schedule, "每天 08:00");

        // Fired at 08:00; same minute/next minute must not fire again.
        let mut fired = store.clone();
        mark_fired(&mut fired, &due[0]);
        assert!(due_reminders(&fired, local_ms(2026, 12, 27, 8, 0)).is_empty());
        assert!(due_reminders(&fired, local_ms(2026, 12, 27, 8, 1)).is_empty());
        // Before tomorrow's 08:00 nothing is due either.
        assert!(due_reminders(&fired, local_ms(2026, 12, 28, 7, 59)).is_empty());
        let next_day = due_reminders(&fired, local_ms(2026, 12, 28, 8, 0));
        assert_eq!(next_day.len(), 1);
        assert_eq!(next_day[0].late_minutes, 0);

        // Unexpected long gap: only the latest occurrence is caught up once.
        let caught = due_reminders(&store, local_ms(2026, 12, 30, 9, 15));
        assert_eq!(caught.len(), 1);
        assert_eq!(caught[0].late_minutes, 75);
    }

    #[test]
    fn daily_created_at_or_after_time_waits_for_next_day() {
        let created = local_ms(2026, 12, 27, 8, 0); // 08:00:00 created for 08:00
        let daily = reminder(1, ReminderKind::Daily, "08:00", None, created);
        let store = ReminderStore {
            reminders: vec![daily],
            ..Default::default()
        };
        assert!(due_reminders(&store, local_ms(2026, 12, 27, 8, 1)).is_empty());
        assert!(due_reminders(&store, local_ms(2026, 12, 28, 7, 59)).is_empty());
        assert_eq!(due_reminders(&store, local_ms(2026, 12, 28, 8, 0)).len(), 1);
    }

    #[test]
    fn one_shot_due_fires_late_and_is_removed() {
        let created = local_ms(2026, 12, 27, 16, 0);
        let once = reminder(2, ReminderKind::Once, "17:00", Some("2026-12-27"), created);
        let mut store = ReminderStore {
            reminders: vec![once],
            ..Default::default()
        };
        assert!(due_reminders(&store, local_ms(2026, 12, 27, 16, 59)).is_empty());
        let due = due_reminders(&store, local_ms(2026, 12, 27, 17, 3));
        assert_eq!(due.len(), 1);
        assert_eq!(due[0].late_minutes, 3);
        assert_eq!(due[0].schedule, "今天 17:00");
        mark_fired(&mut store, &due[0]);
        assert!(store.reminders.is_empty());
        assert!(due_reminders(&store, local_ms(2026, 12, 27, 17, 4)).is_empty());

        // A tomorrow reminder is not due today.
        let mut future = ReminderStore {
            reminders: vec![reminder(
                3,
                ReminderKind::Once,
                "09:30",
                Some("2026-12-28"),
                created,
            )],
            ..Default::default()
        };
        assert!(due_reminders(&future, local_ms(2026, 12, 27, 23, 59)).is_empty());
        let due = due_reminders(&future, local_ms(2026, 12, 28, 9, 30));
        assert_eq!(due.len(), 1);
        assert_eq!(due[0].late_minutes, 0);
        mark_fired(&mut future, &due[0]);
        assert!(future.reminders.is_empty());
    }

    #[test]
    fn local_date_arithmetic_handles_month_and_year_rollover() {
        assert_eq!(shift_local_date(2026, 12, 31, 1), Some((2027, 1, 1)));
        assert_eq!(shift_local_date(2026, 3, 1, -1), Some((2026, 2, 28)));
        assert_eq!(shift_local_date(2027, 1, 1, -1), Some((2026, 12, 31)));
        let ms = local_datetime_ms(2027, 1, 1, 0, 0).unwrap();
        assert_eq!(date_of_ms(ms), "2027-01-01");
    }

    #[test]
    fn allocate_id_never_reuses_existing_ids() {
        let mut store = ReminderStore::default();
        assert_eq!(store.allocate_id(), 1);
        store
            .reminders
            .push(reminder(1, ReminderKind::Daily, "08:00", None, 0));
        assert_eq!(store.allocate_id(), 2);
        store.reminders[0].id = 9;
        assert_eq!(store.allocate_id(), 10);
    }
}
