use std::fs;
use std::path::Path;
use std::process::{Command, Output};

use serde_json::Value;
use tempfile::tempdir;

fn write(path: &Path, content: &str) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(path, content).unwrap();
}

fn run_notee(root: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_notee"))
        .arg("--root")
        .arg(root)
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn cli_run_json_and_input_flags() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let note = root.join("note.md");
    write(
        &note,
        "@input who=\"world\"\n@property collection=\"测试\" tag=\"t\"\n@py\nprint(f\"hello {who}\")\n@end\n",
    );

    let output = run_notee(
        root,
        &[
            "--json",
            "run",
            note.to_str().unwrap(),
            "--input",
            "who=notee",
        ],
    );
    assert_eq!(
        output.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let json: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(json["ok"], true);
    assert_eq!(json["command"], "run");
    assert_eq!(json["stdout"], "hello notee\n");
    assert_eq!(json["exit_code"], 0);
    assert_eq!(json["blocks"], 1);
    assert_eq!(json["inputs"]["who"], "notee");
    assert!(json["state_path"]
        .as_str()
        .unwrap()
        .ends_with(".state/note.md.json"));

    let output = run_notee(root, &["check", note.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(0));
    assert!(output.stdout.is_empty());
    assert!(output.stderr.is_empty());
}

#[test]
fn cli_check_syntax_error_reports_and_exits_nonzero() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let note = root.join("bad.md");
    write(&note, "@py\nprint(\n@end\n");

    let output = run_notee(root, &["check", note.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("SyntaxError"), "stderr: {stderr}");
    assert!(stderr.contains("notee: python compile check failed"));

    let output = run_notee(root, &["--json", "check", note.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(1));
    let json: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(json["ok"], false);
    assert_eq!(json["command"], "check");
    assert!(json["error"].is_string());
    assert!(json["stderr"].as_str().unwrap().contains("SyntaxError"));
}

#[test]
fn cli_run_forwards_stdout_and_returns_one_on_runtime_error() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let note = root.join("fail.md");
    write(
        &note,
        "@py\nprint(\"out\")\nraise RuntimeError(\"nope\")\n@end\n",
    );

    let output = run_notee(root, &["run", note.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(String::from_utf8_lossy(&output.stdout), "out\n");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("RuntimeError: nope"));
    assert!(stderr.contains("notee: python exited with status 1"));

    let output = run_notee(root, &["--json", "run", note.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(1));
    let json: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(json["ok"], false);
    assert_eq!(json["stdout"], "out\n");
    assert_eq!(json["exit_code"], 1);
}

#[test]
fn cli_missing_input_is_a_structured_error() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let note = root.join("input.md");
    write(&note, "@input who\n@py\nprint(who)\n@end\n");

    let output = run_notee(root, &["--json", "run", note.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(1));
    let json: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(json["ok"], false);
    assert_eq!(json["error"]["kind"], "input");
    assert!(json["error"]["message"].as_str().unwrap().contains("who"));
}

#[test]
fn cli_inspect_reports_parsed_metadata_without_executing() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    write(&root.join(".notee"), "");
    let note = root.join("inspect.md");
    write(
        &note,
        "# Inspect me\n@property collection=\"测试\" tag=\"a\",\"b\"\n@input who\n@input date=\"2026-12-23\"\n@query work = collection=\"测试\" tag=\"a\" sort=title\n@trigger every day 08:00\n@output out/report.md\n@py\nopen(\"marker.txt\", \"w\").write(\"ran\")\n@end\n",
    );

    let output = run_notee(root, &["--json", "inspect", note.to_str().unwrap()]);
    assert_eq!(
        output.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let json: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(json["ok"], true);
    assert_eq!(json["command"], "inspect");
    assert_eq!(json["title"], "Inspect me");
    assert_eq!(json["blocks"], 1);
    assert_eq!(json["collection"], "测试");
    assert_eq!(json["tags"], serde_json::json!(["a", "b"]));
    assert_eq!(
        json["inputs"],
        serde_json::json!([
            {"name": "who", "required": true, "default": null, "line": 3},
            {"name": "date", "required": false, "default": "2026-12-23", "line": 4}
        ])
    );
    assert_eq!(json["queries"][0]["var"], "work");
    assert_eq!(
        json["queries"][0]["collections"],
        serde_json::json!(["测试"])
    );
    assert_eq!(json["queries"][0]["tags"], serde_json::json!(["a"]));
    assert_eq!(json["queries"][0]["sort"], "title");
    assert_eq!(json["triggers"], serde_json::json!(["every day 08:00"]));
    assert_eq!(json["output"], "out/report.md");
    assert!(
        !root.join("marker.txt").exists(),
        "inspect must not execute @py"
    );

    let human = run_notee(root, &["inspect", note.to_str().unwrap()]);
    assert_eq!(human.status.code(), Some(0));
    let stdout = String::from_utf8_lossy(&human.stdout);
    assert!(stdout.contains("title: Inspect me"), "stdout: {stdout}");
    assert!(stdout.contains("input: who (required)"), "stdout: {stdout}");
    assert!(
        stdout.contains("trigger: every day 08:00"),
        "stdout: {stdout}"
    );

    let bad = root.join("bad.md");
    write(&bad, "@unknown directive\n");
    let output = run_notee(root, &["--json", "inspect", bad.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(1));
    let json: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(json["ok"], false);
    assert_eq!(json["command"], "inspect");
    assert_eq!(json["error"]["kind"], "parse");
}

#[test]
fn cli_daemon_once_history_and_triggers() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    write(&root.join(".notee"), "");
    let note = root.join("minutely.md");
    write(
        &note,
        "# Minutely\n@input who=\"world\"\n@trigger cron=\"* * * * *\"\n@py\nprint(f\"hi {who}\")\n@end\n",
    );

    let output = run_notee(root, &["--json", "daemon", "--once"]);
    assert_eq!(
        output.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let json: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(json["ok"], true);
    assert_eq!(json["command"], "daemon");
    assert_eq!(json["once"], true);
    assert_eq!(json["fired"].as_array().unwrap().len(), 1);
    assert_eq!(json["fired"][0]["note"], "minutely.md");
    assert_eq!(json["fired"][0]["trigger"], "cron=\"* * * * *\"");
    assert_eq!(json["fired"][0]["status"], "ok");

    // A second run in the same minute must not re-fire the trigger.
    let output = run_notee(root, &["--json", "daemon", "--once"]);
    assert_eq!(output.status.code(), Some(0));
    let json: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(json["fired"].as_array().unwrap().len(), 0);

    let output = run_notee(root, &["--json", "history", "--limit", "5"]);
    assert_eq!(output.status.code(), Some(0));
    let json: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(json["ok"], true);
    assert_eq!(json["command"], "history");
    let entries = json["entries"].as_array().unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0]["note"], "minutely.md");
    assert_eq!(entries[0]["trigger"], "cron=\"* * * * *\"");
    assert_eq!(entries[0]["stdout"], "hi world\n");

    // Manual run is recorded with no trigger.
    let output = run_notee(root, &["--json", "run", note.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(0));
    let output = run_notee(root, &["--json", "history", "--limit", "5"]);
    let json: Value = serde_json::from_slice(&output.stdout).unwrap();
    let entries = json["entries"].as_array().unwrap();
    assert_eq!(entries.len(), 2);
    assert!(entries[1]["trigger"].is_null());

    let output = run_notee(root, &["--json", "triggers"]);
    assert_eq!(output.status.code(), Some(0));
    let json: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(json["ok"], true);
    assert_eq!(json["command"], "triggers");
    let triggers = json["triggers"].as_array().unwrap();
    assert_eq!(triggers.len(), 1);
    assert_eq!(triggers[0]["note"], "minutely.md");
    assert_eq!(triggers[0]["status"], "armed");
    assert!(triggers[0]["next_run_ms"].is_u64());

    // Human output paths are also usable.
    let output = run_notee(root, &["history"]);
    assert_eq!(output.status.code(), Some(0));
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("minutely.md"), "stdout: {stdout}");
    let output = run_notee(root, &["triggers"]);
    assert_eq!(output.status.code(), Some(0));
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("cron=\"* * * * *\""), "stdout: {stdout}");
    assert!(stdout.contains("Minutely"), "stdout: {stdout}");
    assert!(stdout.contains("minutely.md"), "stdout: {stdout}");
    assert!(stdout.contains("armed"), "stdout: {stdout}");
}

#[cfg(unix)]
#[test]
fn cli_daemon_notifies_every_triggered_note() {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempdir().unwrap();
    let root = dir.path();
    write(&root.join(".notee"), "");
    write(
        &root.join("reminder.md"),
        "# 去看一下电路实验吧\n@trigger cron=\"* * * * *\"\n",
    );
    write(
        &root.join("output.md"),
        "# 今日复习\n@trigger cron=\"* * * * *\"\n@py\nprint(\"\\n# 今日复习 · 2026-12-24\\n- item\")\n@end\n",
    );

    let bin_dir = dir.path().join("bin");
    fs::create_dir_all(&bin_dir).unwrap();
    let fake = bin_dir.join("notify-send");
    fs::write(
        &fake,
        "#!/bin/sh\nprintf '%s\\n' \"$@\" >> \"$NOTEE_TEST_NOTIFY_LOG\"\n",
    )
    .unwrap();
    fs::set_permissions(&fake, fs::Permissions::from_mode(0o755)).unwrap();
    let log = dir.path().join("notify.log");
    let path = format!(
        "{}:{}",
        bin_dir.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let output = Command::new(env!("CARGO_BIN_EXE_notee"))
        .arg("--root")
        .arg(root)
        .args(["--json", "daemon", "--once"])
        .env("PATH", path)
        .env("NOTEE_TEST_NOTIFY_LOG", &log)
        .output()
        .unwrap();
    assert_eq!(
        output.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let logged = fs::read_to_string(&log).unwrap();
    let lines: Vec<&str> = logged.lines().collect();
    assert_eq!(lines.len(), 8, "log: {logged}");
    assert_eq!(
        lines,
        vec![
            "--app-name=NoteE",
            "--icon=dialog-information",
            "今日复习",
            "今日复习 · 2026-12-24",
            "--app-name=NoteE",
            "--icon=dialog-information",
            "去看一下电路实验吧",
            "定时提醒 · cron=\"* * * * *\"",
        ],
        "log: {logged}"
    );

    // Manual runs never send notifications.
    let output = run_notee(root, &["run", root.join("reminder.md").to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(0));
    let logged = fs::read_to_string(&log).unwrap();
    assert_eq!(logged.lines().count(), 8, "log: {logged}");

    // Reminder-only notes (no @py) succeed without a Python interpreter.
    let output = Command::new(env!("CARGO_BIN_EXE_notee"))
        .arg("--root")
        .arg(root)
        .args([
            "--python",
            "/nonexistent/python",
            "run",
            root.join("reminder.md").to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert_eq!(
        output.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn cli_quick_requires_interactive_terminal() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    write(&root.join(".notee"), "");
    let output = run_notee(root, &["quick"]);
    assert_eq!(output.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("interactive terminal"), "stderr: {stderr}");
    assert!(!root.join(".state").join("quick-draft.md").exists());
}
