use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use notee_core::{exec::status_until, TriggerRun};

// Bound the sender even when D-Bus activation hangs. Popup lifetime is independent.
const NOTIFY_TIMEOUT: Duration = Duration::from_secs(3);

/// Send a desktop notification for every fired trigger.
///
/// A plain reminder note just needs `@trigger at 20:00` + a title line; the
/// title becomes the notification summary and no `@notify`/`@py` boilerplate
/// is required. If `@py` prints something, its first non-empty line is used as
/// the body instead.
pub fn notify_fired(run: &TriggerRun) -> bool {
    let (summary, body) = notification_for(run);
    notify_raw(&summary, &body)
}

/// Send a desktop notification for a standalone `notee remind` reminder.
pub fn notify_reminder(text: &str, schedule: &str, late_minutes: u64) -> bool {
    let (summary, body) = reminder_notification(text, schedule, late_minutes);
    notify_raw(&summary, &body)
}

fn reminder_notification(text: &str, schedule: &str, late_minutes: u64) -> (String, String) {
    let body = if late_minutes > 0 {
        message!(
            "补发 · 定时提醒 · {schedule}",
            "Late · Reminder · {schedule}"
        )
    } else {
        message!("定时提醒 · {schedule}", "Reminder · {schedule}")
    };
    (text.to_string(), body)
}

fn notify_raw(summary: &str, body: &str) -> bool {
    // Resolve the icon relative to the installed binary, including custom prefixes.
    let icon = std::env::current_exe()
        .ok()
        .and_then(|exe| {
            exe.parent()?
                .parent()
                .map(|prefix| prefix.join("share/icons/hicolor/scalable/apps/notee.svg"))
        })
        .filter(|path| path.is_file())
        .unwrap_or_else(|| "dialog-information".into());
    let mut icon_arg = std::ffi::OsString::from("--icon=");
    icon_arg.push(icon);
    let mut command = Command::new("notify-send");
    command
        .arg("--app-name=NoteE")
        .arg(icon_arg)
        .arg("--")
        .arg(summary)
        .arg(body)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    matches!(status_until(&mut command, Instant::now() + NOTIFY_TIMEOUT),
        Ok(Some(status)) if status.success())
}

fn notification_for(run: &TriggerRun) -> (String, String) {
    let summary = if run.title.trim().is_empty() {
        run.note.clone()
    } else {
        run.title.clone()
    };
    let Some(report) = run.report.as_ref() else {
        let reason = run
            .error
            .as_deref()
            .unwrap_or(tr!("执行失败", "execution failed"));
        return (
            summary,
            message!("运行失败：{reason}", "Run failed: {reason}"),
        );
    };
    let body = if !report.ok {
        let reason = report.error.clone().unwrap_or_else(|| {
            let status = report.status.label(crate::language::current());
            message!("状态：{status}", "status: {status}")
        });
        message!("运行失败：{reason}", "Run failed: {reason}")
    } else if let Some(line) = report
        .stdout
        .lines()
        .map(|line| line.trim().trim_start_matches('#').trim())
        .find(|line| !line.is_empty())
    {
        truncate_chars(line, 200)
    } else if let Some(name) = report
        .output_path
        .as_ref()
        .and_then(|path| path.file_name())
    {
        message!("已写入 {}", "Wrote {}", name.to_string_lossy())
    } else {
        message!("定时提醒 · {}", "Reminder · {}", run.trigger)
    };
    if run.late_minutes > 0 {
        (summary, message!("补发 · {body}", "Late · {body}"))
    } else {
        (summary, body)
    }
}

fn truncate_chars(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let mut out: String = text.chars().take(max.saturating_sub(1)).collect();
    out.push('…');
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use notee_core::{RunReport, RunStatus};
    use std::path::PathBuf;

    fn run_with(stdout: &str, ok: bool) -> TriggerRun {
        let report = RunReport {
            ok,
            status: if ok { RunStatus::Ok } else { RunStatus::Error },
            blocks: 1,
            exit_code: if ok { Some(0) } else { Some(1) },
            stdout: stdout.to_string(),
            stderr: String::new(),
            error: if ok {
                None
            } else {
                Some("Python exited with status 1".to_string())
            },
            duration_ms: 1,
            state_path: PathBuf::from(".state/note.md.json"),
            output_path: Some(PathBuf::from("/tmp/out/今日复习.md")),
            output_written: ok,
            inputs: Default::default(),
        };
        TriggerRun {
            note: "plan/board.md".to_string(),
            title: "期末复习看板".to_string(),
            trigger: "every day 21:00".to_string(),
            report: Some(report),
            error: None,
            late_minutes: 0,
        }
    }

    #[test]
    fn notify_uses_stdout_output_or_trigger_fallback() {
        let first_line = notification_for(&run_with("\n# 今日复习 · 2026-12-24\n- item", true));
        assert_eq!(
            first_line,
            ("期末复习看板".into(), "今日复习 · 2026-12-24".into())
        );
        let output_only = notification_for(&run_with("", true));
        assert_eq!(output_only.1, "已写入 今日复习.md");
        let failed = notification_for(&run_with("hi", false));
        assert_eq!(failed.1, "运行失败：Python exited with status 1");
        let plain = TriggerRun {
            note: "复习.md".into(),
            title: "去看一下电路实验吧".into(),
            trigger: "at 20:00".into(),
            report: Some(RunReport {
                stdout: String::new(),
                output_path: None,
                ..run_with("", true).report.unwrap()
            }),
            error: None,
            late_minutes: 0,
        };
        assert_eq!(
            notification_for(&plain),
            ("去看一下电路实验吧".into(), "定时提醒 · at 20:00".into())
        );
    }

    #[test]
    fn notify_reports_pre_execution_errors() {
        let run = TriggerRun {
            note: "bad.md".into(),
            title: "坏笔记".into(),
            trigger: "at 20:00".into(),
            report: None,
            error: Some("line 1: unknown directive".into()),
            late_minutes: 0,
        };
        assert_eq!(
            notification_for(&run).1,
            "运行失败：line 1: unknown directive"
        );
    }

    #[test]
    fn reminder_notification_marks_schedule_and_catch_up() {
        assert_eq!(
            reminder_notification("吃药", "每天 08:00", 0),
            ("吃药".into(), "定时提醒 · 每天 08:00".into())
        );
        assert_eq!(
            reminder_notification("交作业", "昨天 17:00", 5),
            ("交作业".into(), "补发 · 定时提醒 · 昨天 17:00".into())
        );
    }

    #[test]
    fn notify_marks_caught_up_triggers() {
        let mut run = run_with("", true);
        run.late_minutes = 65;
        assert_eq!(
            notification_for(&run),
            ("期末复习看板".into(), "补发 · 已写入 今日复习.md".into())
        );
    }
}
