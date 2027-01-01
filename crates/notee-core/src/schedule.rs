use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::ast::Trigger;
use crate::error::NoteeError;
use crate::language::{diagnostics, localized, Language};

pub const TRIGGER_STATE_FILE: &str = "triggers.json";

/// The furthest ahead `next_run_ms` looks for a cron match. Nine years covers
/// the longest possible gap between two Feb 29 dates (2096 -> 2104).
const CRON_SEARCH_MINUTES: i64 = 9 * 366 * 24 * 60;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LocalTime {
    pub year: i32,
    pub month: u32,
    pub day: u32,
    pub hour: u32,
    pub minute: u32,
    pub second: u32,
    /// 0 = Sunday .. 6 = Saturday.
    pub weekday: u32,
}

/// Current wall-clock time in the machine's local timezone.
#[allow(clippy::unnecessary_cast)]
fn local_time_from_epoch(epoch_secs: i64) -> LocalTime {
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    let time = epoch_secs as libc::time_t;
    // SAFETY: `tm` is a valid pointer for the call; `localtime_r` only writes to it.
    let result = unsafe { libc::localtime_r(&time, &mut tm) };
    if result.is_null() {
        return LocalTime {
            year: 1970,
            month: 1,
            day: 1,
            hour: 0,
            minute: 0,
            second: 0,
            weekday: 4,
        };
    }
    LocalTime {
        year: tm.tm_year + 1900,
        month: (tm.tm_mon + 1) as u32,
        day: tm.tm_mday as u32,
        hour: tm.tm_hour as u32,
        minute: tm.tm_min as u32,
        second: tm.tm_sec as u32,
        weekday: tm.tm_wday as u32,
    }
}

pub fn local_time(epoch_secs: i64) -> LocalTime {
    local_time_from_epoch(epoch_secs)
}

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as u64)
        .unwrap_or(0)
}

pub fn minute_of_ms(ms: u64) -> i64 {
    (ms / 60_000) as i64
}

/// First minute boundary strictly after `after_ms`.
pub fn next_minute_boundary_ms(after_ms: u64) -> u64 {
    (after_ms / 60_000 + 1) * 60_000
}

fn epoch_secs(epoch_ms: u64) -> i64 {
    (epoch_ms / 1000).min(i64::MAX as u64) as i64
}

pub fn format_local_ms(epoch_ms: u64) -> String {
    let time = local_time(epoch_secs(epoch_ms));
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
        time.year, time.month, time.day, time.hour, time.minute, time.second
    )
}

pub fn format_local_minute(epoch_ms: u64) -> String {
    let time = local_time(epoch_secs(epoch_ms));
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}",
        time.year, time.month, time.day, time.hour, time.minute
    )
}

/// A parsed five-field cron expression.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cron {
    minutes: u64,
    hours: u32,
    days_of_month: u32,
    months: u16,
    days_of_week: u8,
    dom_star: bool,
    dow_star: bool,
}

impl Cron {
    pub fn parse(expr: &str) -> Result<Self, String> {
        Self::parse_in(expr, diagnostics(Language::English))
    }

    pub(crate) fn parse_in(expr: &str, language: Language) -> Result<Self, String> {
        let fields: Vec<&str> = expr.split_whitespace().collect();
        if fields.len() != 5 {
            return Err(localized!(
                language,
                "无效的 cron 表达式 `{expr}`（需要 5 个字段：分、时、日、月、星期）",
                "invalid cron `{expr}` (expected 5 fields: minute hour day month weekday)"
            ));
        }
        let minutes = parse_cron_field(language, fields[0], 0, 59)?;
        let hours = parse_cron_field(language, fields[1], 0, 23)? as u32;
        let days_of_month = parse_cron_field(language, fields[2], 1, 31)? as u32;
        let months = parse_cron_field(language, fields[3], 1, 12)? as u16;
        let mut days_of_week = parse_cron_field(language, fields[4], 0, 7)?;
        // Cron accepts both 0 and 7 for Sunday.
        if days_of_week & (1 << 7) != 0 {
            days_of_week = (days_of_week & !(1 << 7)) | 1;
        }
        Ok(Self {
            minutes,
            hours,
            days_of_month,
            months,
            days_of_week: days_of_week as u8,
            dom_star: fields[2].starts_with('*'),
            dow_star: fields[4].starts_with('*'),
        })
    }

    pub fn matches_local(&self, local: &LocalTime) -> bool {
        if local.minute > 59 || local.hour > 23 || local.day > 31 || local.month > 12 {
            return false;
        }
        if (self.minutes >> local.minute) & 1 == 0 {
            return false;
        }
        if (self.hours >> local.hour) & 1 == 0 {
            return false;
        }
        if (self.months >> local.month) & 1 == 0 {
            return false;
        }
        let dom_ok = (self.days_of_month >> local.day) & 1 != 0;
        let dow_ok = local.weekday <= 6 && (self.days_of_week >> local.weekday) & 1 != 0;
        // Vixie cron: when both day fields are restricted, either may match;
        // otherwise both must match (a `*` field always matches).
        if self.dom_star || self.dow_star {
            dom_ok && dow_ok
        } else {
            dom_ok || dow_ok
        }
    }

    /// First matching minute boundary strictly after `after_ms`.
    pub fn next_after_ms(&self, after_ms: u64) -> Option<u64> {
        let start = next_minute_boundary_ms(after_ms);
        for offset in 0..=CRON_SEARCH_MINUTES {
            let ms = start.checked_add(offset as u64 * 60_000)?;
            let local = local_time(epoch_secs(ms));
            if self.matches_local(&local) {
                return Some(ms);
            }
        }
        None
    }
}

fn digits(s: &str) -> Option<u32> {
    (!s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
        .then(|| s.parse().ok())
        .flatten()
}

fn parse_cron_field(language: Language, field: &str, min: u32, max: u32) -> Result<u64, String> {
    let mut bits: u64 = 0;
    for part in field.split(',') {
        if part.is_empty() {
            return Err(localized!(
                language,
                "cron 字段 `{field}` 中有空项",
                "empty item in cron field `{field}`"
            ));
        }
        let (base, raw_step) = part
            .split_once('/')
            .map_or((part, None), |(b, s)| (b, Some(s)));
        let step = match raw_step {
            None => 1,
            Some(step) => digits(step).ok_or_else(|| {
                localized!(
                    language,
                    "cron 字段 `{field}` 的步长 `{step}` 无效",
                    "invalid cron step `{step}` in field `{field}`"
                )
            })?,
        };
        if step == 0 {
            return Err(localized!(
                language,
                "cron 字段 `{field}` 的步长必须大于 0",
                "cron step must be > 0 in field `{field}`"
            ));
        }
        let (start, end) = if base == "*" {
            (min, max)
        } else if let Some((a, b)) = base.split_once('-') {
            let (Some(a), Some(b)) = (digits(a), digits(b)) else {
                return Err(localized!(
                    language,
                    "cron 字段 `{field}` 的范围 `{base}` 无效",
                    "invalid cron range `{base}` in field `{field}`"
                ));
            };
            if a < min || b > max || a > b {
                return Err(localized!(
                    language,
                    "cron 字段 `{field}` 的范围 `{base}` 超出限制（{min}-{max}）",
                    "cron range `{base}` out of bounds for field `{field}` ({min}-{max})"
                ));
            }
            (a, b)
        } else {
            let value = digits(base).ok_or_else(|| {
                localized!(
                    language,
                    "cron 字段 `{field}` 的值 `{base}` 无效",
                    "invalid cron value `{base}` in field `{field}`"
                )
            })?;
            if value < min || value > max {
                return Err(localized!(
                    language,
                    "cron 字段 `{field}` 的值 `{base}` 超出限制（{min}-{max}）",
                    "cron value `{base}` out of bounds for field `{field}` ({min}-{max})"
                ));
            }
            (value, if step > 1 { max } else { value })
        };
        let mut value = start;
        while value <= end {
            bits |= 1 << value;
            match value.checked_add(step) {
                Some(next) => value = next,
                None => break,
            }
        }
    }
    Ok(bits)
}

fn parse_hhmm(time: &str) -> Option<(u32, u32)> {
    let (hour, minute) = time.split_once(':')?;
    if minute.contains(':') {
        return None;
    }
    let hour: u32 = hour.parse().ok()?;
    let minute: u32 = minute.parse().ok()?;
    (hour <= 23 && minute <= 59).then_some((hour, minute))
}

/// Canonical display form (also used as the state key and history trigger).
pub fn trigger_display(trigger: &Trigger) -> String {
    match trigger {
        Trigger::At(time) => format!("at {time}"),
        Trigger::EveryDay(time) => format!("every day {time}"),
        Trigger::Cron(expr) => format!("cron=\"{expr}\""),
    }
}

pub fn trigger_matches(trigger: &Trigger, local: &LocalTime) -> bool {
    match trigger {
        Trigger::At(time) | Trigger::EveryDay(time) => {
            parse_hhmm(time) == Some((local.hour, local.minute))
        }
        Trigger::Cron(expr) => Cron::parse(expr)
            .map(|cron| cron.matches_local(local))
            .unwrap_or(false),
    }
}

/// Latest minute index strictly after `since_ms`'s minute and up to `now_ms`'s
/// minute whose local time matches `trigger`. The daemon uses this to catch up
/// triggers missed while the computer was asleep or the daemon was stopped,
/// without re-evaluating a minute that was already checked.
pub(crate) fn latest_match_minute_in(trigger: &Trigger, since_ms: u64, now_ms: u64) -> Option<i64> {
    if since_ms > now_ms {
        return None;
    }
    let start = minute_of_ms(since_ms).checked_add(1)?;
    let end = minute_of_ms(now_ms);
    if start > end {
        return None;
    }
    for minute in (start..=end).rev() {
        let ms = u64::try_from(minute).ok()?.saturating_mul(60_000);
        if trigger_matches(trigger, &local_time(epoch_secs(ms))) {
            return Some(minute);
        }
    }
    None
}

/// First occurrence strictly after `after_ms`.
pub fn next_run_ms(trigger: &Trigger, after_ms: u64) -> Option<u64> {
    match trigger {
        Trigger::At(time) | Trigger::EveryDay(time) => {
            let (hour, minute) = parse_hhmm(time)?;
            let start = next_minute_boundary_ms(after_ms);
            for offset in 0..=(2 * 24 * 60) {
                let ms = start + offset * 60_000;
                let local = local_time(epoch_secs(ms));
                if local.hour == hour && local.minute == minute {
                    return Some(ms);
                }
            }
            None
        }
        Trigger::Cron(expr) => Cron::parse(expr).ok()?.next_after_ms(after_ms),
    }
}

/// Stable content fingerprint used to re-arm one-shot `at` triggers only when
/// the note's contents actually change.
pub fn content_fingerprint(text: &str) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in text.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{hash:016x}")
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct FiredRecord {
    #[serde(default)]
    pub last_fired_minute: i64,
    #[serde(default)]
    pub fingerprint: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct TriggerState {
    #[serde(default)]
    pub entries: BTreeMap<String, BTreeMap<String, FiredRecord>>,
}

impl TriggerState {
    pub fn path(root: &Path) -> PathBuf {
        root.join(".state").join(TRIGGER_STATE_FILE)
    }

    pub fn load(root: &Path) -> Result<Self, NoteeError> {
        let path = Self::path(root);
        let text = match fs::read_to_string(&path) {
            Ok(text) => text,
            Err(source) if source.kind() == std::io::ErrorKind::NotFound => {
                return Ok(Self::default())
            }
            Err(source) => return Err(NoteeError::io(path.display().to_string(), source)),
        };
        if text.trim().is_empty() {
            return Ok(Self::default());
        }
        serde_json::from_str(&text).map_err(|error| {
            NoteeError::Invalid(localized!(
                diagnostics(Language::English),
                "触发器状态文件 `{}` 无效：{error}",
                "invalid trigger state `{}`: {error}",
                path.display()
            ))
        })
    }

    pub fn save(&self, root: &Path) -> Result<(), NoteeError> {
        let path = Self::path(root);
        let mut bytes = serde_json::to_vec_pretty(self).map_err(|error| {
            NoteeError::Invalid(localized!(
                diagnostics(Language::English),
                "序列化触发器状态失败：{error}",
                "failed to serialize trigger state: {error}"
            ))
        })?;
        bytes.push(b'\n');
        crate::exec::atomic_write(&path, &bytes)
            .map_err(|source| NoteeError::io(path.display(), source))
    }

    pub fn get(&self, note: &str, trigger: &str) -> Option<&FiredRecord> {
        self.entries
            .get(note)
            .and_then(|triggers| triggers.get(trigger))
    }

    pub fn record(&mut self, note: &str, trigger: &str, record: FiredRecord) {
        self.entries
            .entry(note.to_string())
            .or_default()
            .insert(trigger.to_string(), record);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn cron_parses_wildcards_lists_ranges_steps_and_sunday() {
        let cron = Cron::parse("0,15,30 8-10 1,15 1-12 1-5").unwrap();
        assert!(cron.matches_local(&LocalTime {
            year: 2026,
            month: 12,
            day: 15,
            hour: 9,
            minute: 30,
            second: 0,
            weekday: 2,
        }));
        assert!(!cron.matches_local(&LocalTime {
            year: 2026,
            month: 12,
            day: 15,
            hour: 9,
            minute: 31,
            second: 0,
            weekday: 2,
        }));

        let step = Cron::parse("*/15 */2 * * *").unwrap();
        let base = LocalTime {
            year: 2026,
            month: 12,
            day: 23,
            hour: 4,
            minute: 45,
            second: 0,
            weekday: 3,
        };
        assert!(step.matches_local(&base));
        assert!(!step.matches_local(&LocalTime { hour: 5, ..base }));

        let sunday = Cron::parse("0 0 * * 7").unwrap();
        let sunday_time = LocalTime {
            year: 2026,
            month: 12,
            day: 27,
            hour: 0,
            minute: 0,
            second: 0,
            weekday: 0,
        };
        assert!(sunday.matches_local(&sunday_time));

        let start_step = Cron::parse("5/15 * * * *").unwrap();
        assert!(start_step.matches_local(&LocalTime {
            minute: 5,
            ..sunday_time
        }));
        assert!(start_step.matches_local(&LocalTime {
            minute: 20,
            ..sunday_time
        }));
        assert!(!start_step.matches_local(&LocalTime {
            minute: 6,
            ..sunday_time
        }));
    }

    #[test]
    fn cron_dom_and_dow_follow_vixie_or_semantics() {
        // Both fields restricted: either matches.
        let both = Cron::parse("0 0 13 * 5").unwrap();
        let friday_13th = LocalTime {
            year: 2026,
            month: 11,
            day: 13,
            hour: 0,
            minute: 0,
            second: 0,
            weekday: 5,
        };
        let other_friday = LocalTime {
            year: 2026,
            month: 11,
            day: 20,
            hour: 0,
            minute: 0,
            second: 0,
            weekday: 5,
        };
        let other_13th = LocalTime {
            year: 2026,
            month: 11,
            day: 13,
            hour: 0,
            minute: 0,
            second: 0,
            weekday: 5,
        };
        let other_day = LocalTime {
            year: 2026,
            month: 11,
            day: 19,
            hour: 0,
            minute: 0,
            second: 0,
            weekday: 4,
        };
        assert!(both.matches_local(&friday_13th));
        assert!(both.matches_local(&other_friday));
        assert!(both.matches_local(&other_13th));
        assert!(!both.matches_local(&other_day));

        // One field wildcard: the restricted field must match.
        let dom_only = Cron::parse("0 0 15 * *").unwrap();
        assert!(dom_only.matches_local(&LocalTime {
            day: 15,
            weekday: 1,
            ..friday_13th
        }));
        assert!(!dom_only.matches_local(&LocalTime {
            day: 16,
            weekday: 5,
            ..friday_13th
        }));
    }

    #[test]
    fn cron_reports_same_errors_as_parser_validation() {
        assert!(Cron::parse("* * * *")
            .unwrap_err()
            .contains("expected 5 fields"));
        assert!(Cron::parse("60 * * * *")
            .unwrap_err()
            .contains("out of bounds"));
        assert!(Cron::parse("* * * * */0")
            .unwrap_err()
            .contains("must be > 0"));
        assert!(Cron::parse("* * * * x")
            .unwrap_err()
            .contains("invalid cron value"));
        assert!(Cron::parse("5-1 * * * *")
            .unwrap_err()
            .contains("out of bounds"));
    }

    #[test]
    fn next_run_finds_minute_boundaries_and_local_times() {
        let base = 1_766_400_000_000u64; // arbitrary fixed instant
        let next_minute = next_run_ms(&Trigger::EveryDay("00:00".to_string()), 0);
        assert!(next_minute.is_some());

        let every_minute = Trigger::Cron("* * * * *".to_string());
        let next = next_run_ms(&every_minute, base).unwrap();
        assert_eq!(next, next_minute_boundary_ms(base));
        assert!(next > base);

        // Pick the next local occurrence of a daily trigger and verify the
        // returned instant lands on that HH:MM in local time.
        let local = local_time(epoch_secs(base));
        let time = format!("{:02}:{:02}", local.hour, local.minute);
        let trigger = Trigger::At(time.clone());
        let next = next_run_ms(&trigger, base).unwrap();
        let next_local = local_time(epoch_secs(next));
        assert_eq!(
            format!("{:02}:{:02}", next_local.hour, next_local.minute),
            time
        );
        assert!(next > base);
        assert_eq!(next % 60_000, 0);

        let impossible = Trigger::Cron("0 0 31 2 *".to_string());
        assert_eq!(next_run_ms(&impossible, base), None);
    }

    #[test]
    fn trigger_matching_uses_local_clock() {
        let local = LocalTime {
            year: 2026,
            month: 12,
            day: 23,
            hour: 21,
            minute: 30,
            second: 15,
            weekday: 3,
        };
        assert!(trigger_matches(&Trigger::At("21:30".to_string()), &local));
        assert!(trigger_matches(
            &Trigger::EveryDay("21:30".to_string()),
            &local
        ));
        assert!(trigger_matches(
            &Trigger::Cron("30 21 * * 3".to_string()),
            &local
        ));
        assert!(!trigger_matches(
            &Trigger::Cron("31 21 * * *".to_string()),
            &local
        ));
        assert!(!trigger_matches(&Trigger::At("21:31".to_string()), &local));
    }

    #[test]
    fn state_roundtrip_and_fingerprint_change_with_text() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let mut state = TriggerState::default();
        state.record(
            "daily.md",
            "at 21:30",
            FiredRecord {
                last_fired_minute: 123,
                fingerprint: Some(content_fingerprint("a")),
            },
        );
        state.save(root).unwrap();
        let loaded = TriggerState::load(root).unwrap();
        assert_eq!(loaded, state);
        assert_eq!(
            loaded
                .get("daily.md", "at 21:30")
                .unwrap()
                .last_fired_minute,
            123
        );
        assert_ne!(content_fingerprint("a"), content_fingerprint("b"));
        assert_eq!(content_fingerprint("a"), content_fingerprint("a"));
    }

    #[test]
    fn state_load_handles_missing_invalid_and_empty_files() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        assert_eq!(TriggerState::load(root).unwrap(), TriggerState::default());
        fs::create_dir_all(root.join(".state")).unwrap();
        fs::write(TriggerState::path(root), "").unwrap();
        assert_eq!(TriggerState::load(root).unwrap(), TriggerState::default());
        fs::write(TriggerState::path(root), "{not json").unwrap();
        assert!(TriggerState::load(root).is_err());
    }

    #[test]
    fn local_formatting_is_stable_shape() {
        let text = format_local_ms(1_766_400_000_000);
        assert_eq!(text.len(), 19);
        assert_eq!(&text[4..5], "-");
        assert_eq!(&text[13..14], ":");
    }
}
