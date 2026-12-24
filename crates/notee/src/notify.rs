use std::process::{Command, Stdio};

use notee_core::{RunReport, TriggerRun};

/// Send a desktop notification for a triggered run when the note has `@notify`.
pub fn notify_fired(run: &TriggerRun) {
    let Some((summary, body)) = notification_for(run) else {
        return;
    };
    let _ = Command::new("notify-send")
        .arg("--app-name=NoteE")
        .arg("--icon=dialog-information")
        .arg(&summary)
        .arg(&body)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

/// Build the notification `(summary, body)` for a fired trigger.
///
/// Returns `None` when the note has no `@notify`. A bare `@notify` uses the
/// first non-empty stdout line (with leading Markdown `#` stripped) as the
/// body; failed runs report the failure instead of the configured text.
pub fn notification_for(run: &TriggerRun) -> Option<(String, String)> {
    let report = run.report.as_ref()?;
    let custom = report.notify.as_deref()?;
    let summary = if run.title.trim().is_empty() {
        run.note.clone()
    } else {
        run.title.clone()
    };
    let body = if !report.ok {
        let reason = report
            .error
            .clone()
            .unwrap_or_else(|| format!("状态：{}", report.status.as_str()));
        format!("运行失败：{reason}")
    } else if !custom.trim().is_empty() {
        truncate_chars(custom.trim(), 200)
    } else {
        default_body(report)
    };
    Some((summary, body))
}

fn default_body(report: &RunReport) -> String {
    if let Some(line) = report
        .stdout
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
    {
        let line = line.trim_start_matches('#').trim();
        if !line.is_empty() {
            return truncate_chars(line, 200);
        }
    }
    if let Some(name) = report
        .output_path
        .as_ref()
        .and_then(|path| path.file_name())
    {
        return format!("已写入 {}", name.to_string_lossy());
    }
    "定时任务已运行".to_string()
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
    use notee_core::RunStatus;
    use std::path::PathBuf;

    fn run_with(stdout: &str, notify: Option<&str>, ok: bool) -> TriggerRun {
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
                Some("python exited with status 1".to_string())
            },
            duration_ms: 1,
            state_path: PathBuf::from(".state/note.md.json"),
            output_path: Some(PathBuf::from("/tmp/out/今日复习.md")),
            output_written: ok,
            notify: notify.map(str::to_string),
            inputs: Default::default(),
        };
        TriggerRun {
            note: "plan/board.md".to_string(),
            title: "期末复习看板".to_string(),
            trigger: "every day 21:00".to_string(),
            report: Some(report),
            error: None,
        }
    }

    #[test]
    fn notify_requires_directive_and_uses_custom_or_stdout_body() {
        assert!(notification_for(&run_with("hi", None, true)).is_none());
        let custom = notification_for(&run_with("hi", Some("今日复习清单已生成"), true)).unwrap();
        assert_eq!(custom, ("期末复习看板".into(), "今日复习清单已生成".into()));
        let bare = notification_for(&run_with(
            "\n# 今日复习 · 2026-12-24\n- item",
            Some(""),
            true,
        ))
        .unwrap();
        assert_eq!(
            bare,
            ("期末复习看板".into(), "今日复习 · 2026-12-24".into())
        );
        let output_only = notification_for(&run_with("", Some(""), true)).unwrap();
        assert_eq!(output_only.1, "已写入 今日复习.md");
        let failed = notification_for(&run_with("hi", Some("今日复习清单已生成"), false)).unwrap();
        assert_eq!(failed.1, "运行失败：python exited with status 1");
    }
}
