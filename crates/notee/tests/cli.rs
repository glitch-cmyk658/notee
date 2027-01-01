mod common;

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

// A developer may have installed the logo under target/share for local use.
#[cfg(unix)]
fn without_installed_icon(bin_dir: &Path) -> std::path::PathBuf {
    let exe = bin_dir.join("notee");
    // A concurrent fork in the test runner can inherit a writable descriptor
    // until exec and make the copied binary fail with ETXTBSY on Linux.
    assert!(Command::new("cp")
        .arg(env!("CARGO_BIN_EXE_notee"))
        .arg(&exe)
        .status()
        .unwrap()
        .success());
    exe
}

fn run_notee(root: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_notee"))
        .args(["--lang", "zh-CN"])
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
    assert!(stderr.contains("notee: Python 编译检查失败"));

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
    assert!(stderr.contains("notee: Python 退出，状态码为 1"));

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
    assert!(stdout.contains("标题： Inspect me"), "stdout: {stdout}");
    assert!(stdout.contains("输入： who （必填）"), "stdout: {stdout}");
    assert!(
        stdout.contains("触发器： every day 08:00"),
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
fn cli_daemon_once_localizes_run_label() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    write(&root.join(".notee"), "");
    write(
        &root.join("timer.md"),
        "# Timer\n@trigger cron=\"* * * * *\"\n",
    );
    let out = common::daemon_once(root).output().unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success() && text.contains("运行 timer.md"),
        "{out:?}"
    );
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

    let output = common::daemon_once(root).arg("--json").output().unwrap();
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
    assert_eq!(json["fired"][0]["late_minutes"], 0);

    // A second run in the same minute must not re-fire the trigger.
    let output = common::daemon_once(root).arg("--json").output().unwrap();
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
    assert!(stdout.contains("已启用"), "stdout: {stdout}");
}

#[cfg(unix)]
#[test]
fn cli_daemon_once_skips_vault_locked_by_another_daemon() {
    use std::process::Stdio;
    use std::time::{Duration, Instant};

    let dir = tempdir().unwrap();
    let root = dir.path();
    write(&root.join(".notee"), "");
    // Make sure the one-shot trigger's minute does not roll over mid-test.
    let into_minute = notee_core::now_ms() % 60_000;
    if into_minute > 55_000 {
        std::thread::sleep(Duration::from_millis(60_000 - into_minute + 200));
    }
    let local = notee_core::local_time((notee_core::now_ms() / 1000) as i64);
    let time = format!("{:02}:{:02}", local.hour, local.minute);
    write(
        &root.join("slow.md"),
        &format!(
            "# Slow\n@trigger at {time}\n@py\nfrom pathlib import Path\nimport time\nPath(\"started\").write_text(\"1\")\ndeadline = time.time() + 10\nwhile not Path(\"release\").exists() and time.time() < deadline:\n    time.sleep(0.02)\nprint(\"slow ran\")\n@end\n"
        ),
    );

    let first = common::daemon_once(root)
        .arg("--json")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let started = root.join("started");
    let deadline = Instant::now() + Duration::from_secs(5);
    while !started.exists() {
        assert!(
            Instant::now() < deadline,
            "first daemon never started the note"
        );
        std::thread::sleep(Duration::from_millis(20));
    }

    // While the first daemon still holds the vault lock, a second --once must
    // skip the vault instead of running the same trigger again.
    let second = common::daemon_once(root).arg("--json").output().unwrap();
    assert_eq!(
        second.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&second.stderr)
    );
    let second_json: Value = serde_json::from_slice(&second.stdout).unwrap();
    assert_eq!(second_json["fired"].as_array().unwrap().len(), 0);
    let warnings = second_json["warnings"].as_array().unwrap();
    assert!(
        warnings
            .iter()
            .any(|w| w.as_str().unwrap().contains("另一个 notee daemon")),
        "warnings: {warnings:?}"
    );

    // Release the slow note only after the competing daemon was skipped.
    write(&root.join("release"), "");
    let first_output = first.wait_with_output().unwrap();
    assert!(
        first_output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&first_output.stderr)
    );
    let first_json: Value = serde_json::from_slice(&first_output.stdout).unwrap();
    assert_eq!(first_json["fired"].as_array().unwrap().len(), 1);
    let history = notee_core::read_history(root).unwrap();
    assert_eq!(history.len(), 1, "slow note must run exactly once");
    assert_eq!(history[0].stdout, "slow ran\n");

    // The lock is released after the tick.
    let third = common::daemon_once(root).arg("--json").output().unwrap();
    assert_eq!(third.status.code(), Some(0));
    let third_json: Value = serde_json::from_slice(&third.stdout).unwrap();
    assert_eq!(third_json["fired"].as_array().unwrap().len(), 0);
    assert!(
        !third_json["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|w| w.as_str().unwrap().contains("另一个 notee daemon")),
        "lock should be free after the first tick: {third_json}"
    );
}

#[cfg(unix)]
#[test]
fn cli_daemon_runs_vaults_concurrently() {
    use std::os::unix::fs::PermissionsExt;
    use std::process::Stdio;
    use std::time::{Duration, Instant};

    let dir = tempdir().unwrap();
    let base = fs::canonicalize(dir.path()).unwrap();
    let config = base.join("config");
    let state = base.join("state");
    let cwd = base.join("cwd");
    fs::create_dir_all(&cwd).unwrap();
    let slow_root = base.join("a-slow");
    let fast_root = base.join("b-fast");
    fs::create_dir_all(&slow_root).unwrap();
    fs::create_dir_all(&fast_root).unwrap();
    write(&slow_root.join(".notee"), "");
    write(&fast_root.join(".notee"), "");
    write(
        &slow_root.join("slow.md"),
        "# Slow\n@trigger cron=\"* * * * *\"\n@py\nfrom pathlib import Path\nimport time\nPath(\"started\").write_text(\"1\")\ndeadline = time.time() + 10\nwhile not Path(\"release\").exists() and time.time() < deadline:\n    time.sleep(0.02)\nprint(\"slow ran\")\n@end\n",
    );
    write(
        &fast_root.join("fast.md"),
        "# Fast\n@trigger cron=\"* * * * *\"\n@py\nprint(\"fast ran\")\n@end\n",
    );
    write_registry(
        &config,
        &state,
        &[&slow_root, &fast_root],
        &[(&slow_root, 200), (&fast_root, 100)],
    );
    let bin_dir = base.join("bin");
    fs::create_dir_all(&bin_dir).unwrap();
    let fake = bin_dir.join("notify-send");
    fs::write(&fake, "#!/bin/sh\nexit 0\n").unwrap();
    fs::set_permissions(&fake, fs::Permissions::from_mode(0o755)).unwrap();
    let path = format!(
        "{}:{}",
        bin_dir.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let mut child = Command::new(env!("CARGO_BIN_EXE_notee"))
        .args(["daemon"])
        .current_dir(&cwd)
        .env("PATH", &path)
        .env("XDG_CONFIG_HOME", &config)
        .env("XDG_STATE_HOME", &state)
        .env_remove("NOTEE_ROOT")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let started = slow_root.join("started");
    let deadline = Instant::now() + Duration::from_secs(6);
    let mut overlapped = false;
    while Instant::now() < deadline {
        let slow_started = started.exists();
        let slow_finished = notee_core::read_history(&slow_root)
            .map(|entries| !entries.is_empty())
            .unwrap_or(false);
        let fast_finished = notee_core::read_history(&fast_root)
            .map(|entries| !entries.is_empty())
            .unwrap_or(false);
        if slow_started && !slow_finished && fast_finished {
            overlapped = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    write(&slow_root.join("release"), "");
    let _ = child.kill();
    let output = child.wait_with_output().unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        overlapped,
        "fast vault did not finish while the slow vault was still running\nstdout: {stdout}\nstderr: {stderr}"
    );
}

#[test]
fn cli_daemon_marks_trigger_fired_even_if_history_write_fails() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    write(&root.join(".notee"), "");
    write(
        &root.join("minutely.md"),
        "# Minutely\n@trigger cron=\"* * * * *\"\n@py\nprint(\"hi\")\n@end\n",
    );
    // Make the derived history log unwritable while state files still work.
    fs::create_dir_all(root.join(".state/history.jsonl")).unwrap();

    let output = common::daemon_once(root).arg("--json").output().unwrap();
    assert_eq!(
        output.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let json: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(json["fired"].as_array().unwrap().len(), 1);
    assert_eq!(json["fired"][0]["status"], "ok");
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("写入执行历史失败"),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    // The trigger was still recorded as fired, so it does not run again in
    // the same minute even though the history log could not be written.
    let again = common::daemon_once(root).arg("--json").output().unwrap();
    assert_eq!(again.status.code(), Some(0));
    let again_json: Value = serde_json::from_slice(&again.stdout).unwrap();
    assert_eq!(again_json["fired"].as_array().unwrap().len(), 0);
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
    let standalone = without_installed_icon(&bin_dir);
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
    let output = Command::new(&standalone)
        .args(["--lang", "zh-CN"])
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
    assert_eq!(lines.len(), 10, "log: {logged}");
    assert_eq!(
        lines,
        vec![
            "--app-name=NoteE",
            "--icon=dialog-information",
            "--",
            "今日复习",
            "今日复习 · 2026-12-24",
            "--app-name=NoteE",
            "--icon=dialog-information",
            "--",
            "去看一下电路实验吧",
            "定时提醒 · cron=\"* * * * *\"",
        ],
        "log: {logged}"
    );

    // Manual runs never send notifications.
    let output = run_notee(root, &["run", root.join("reminder.md").to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(0));
    let logged = fs::read_to_string(&log).unwrap();
    assert_eq!(logged.lines().count(), 10, "log: {logged}");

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
    for (lang, expected) in [("zh-CN", "交互式终端"), ("en", "interactive terminal")] {
        let output = Command::new(env!("CARGO_BIN_EXE_notee"))
            .args(["--lang", lang, "--root"])
            .arg(root)
            .arg("quick")
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(1));
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(stderr.contains(expected), "stderr: {stderr}");
    }
    assert!(!root.join(".state").join("quick-draft.md").exists());
}

fn run_global(config: &Path, state: &Path, cwd: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_notee"))
        .args(["--lang", "zh-CN"])
        .args(args)
        .current_dir(cwd)
        .env("XDG_CONFIG_HOME", config)
        .env("XDG_STATE_HOME", state)
        .env_remove("NOTEE_ROOT")
        .output()
        .unwrap()
}

#[test]
fn cli_search_reports_matches_filters_regex_and_limit() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    write(
        &root.join("a.md"),
        "# Alpha\n@property collection=\"工作\" tag=\"期末\" status=\"doing\"\n项目计划正文\n第二行 项目\n",
    );
    write(
        &root.join("b.md"),
        "# Beta\n@property collection=\"工作\" tag=\"复习\" status=\"todo\"\n项目 计划 只在行里\n",
    );
    write(
        &root.join("c.md"),
        "# Gamma\n@property collection=\"学习\"\n随便写\n",
    );
    write(
        &root.join("d.md"),
        "# Delta\n@property collection=\"学习\" status=\"todo\"\n只有计划\n",
    );

    let output = run_notee(root, &["search", "项目", "计划"]);
    assert_eq!(output.status.code(), Some(0));
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("a.md:3: 项目计划正文"), "{stdout}");
    assert!(stdout.contains("a.md:4: 第二行 项目"), "{stdout}");
    assert!(stdout.contains("b.md:3: 项目 计划 只在行里"), "{stdout}");
    assert!(!stdout.contains("d.md"), "{stdout}");
    assert!(!stdout.contains("c.md"), "{stdout}");

    let output = run_notee(root, &["--json", "search", "项目", "计划"]);
    assert_eq!(output.status.code(), Some(0));
    let json: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(json["query"], "项目 计划");
    assert_eq!(json["regex"], false);
    assert_eq!(
        json["root"],
        fs::canonicalize(root).unwrap().display().to_string()
    );
    let results = json["results"].as_array().unwrap();
    assert_eq!(results.len(), 2);
    assert_eq!(results[0]["title"], "Alpha");
    assert_eq!(results[0]["matches"].as_array().unwrap().len(), 2);
    assert_eq!(results[0]["matches"][0]["line"], 3);
    assert_eq!(results[0]["matches"][1]["line"], 4);
    assert_eq!(results[1]["title"], "Beta");
    assert!(results[0].get("root").is_none());

    // Filters: collection/tag are OR within one flag and AND across flags;
    // property equality is ANDed.
    let filtered = run_notee(
        root,
        &[
            "--json",
            "search",
            "项目",
            "--collection",
            "工作",
            "--tag",
            "复习",
        ],
    );
    let filtered_json: Value = serde_json::from_slice(&filtered.stdout).unwrap();
    let titles: Vec<&str> = filtered_json["results"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["title"].as_str().unwrap())
        .collect();
    assert_eq!(titles, vec!["Beta"]);
    let by_prop = run_notee(
        root,
        &["--json", "search", "项目", "--property", "status=doing"],
    );
    let by_prop_json: Value = serde_json::from_slice(&by_prop.stdout).unwrap();
    let titles: Vec<&str> = by_prop_json["results"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["title"].as_str().unwrap())
        .collect();
    assert_eq!(titles, vec!["Alpha"]);

    let bad_prop = run_notee(root, &["search", "项目", "--property", "bad"]);
    assert_eq!(bad_prop.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&bad_prop.stderr);
    assert!(stderr.contains("--property 应为 KEY=VALUE"), "{stderr}");
    let reserved_prop = run_notee(root, &["--json", "search", "项目", "--property", "sort=x"]);
    assert_eq!(reserved_prop.status.code(), Some(1));
    let reserved_json: Value = serde_json::from_slice(&reserved_prop.stdout).unwrap();
    assert_eq!(reserved_json["error"]["kind"], "invalid");

    // Regex mode covers the whole query, case-insensitively.
    let regex = run_notee(root, &["--json", "search", "--regex", "^# (alpha|beta)$"]);
    assert_eq!(regex.status.code(), Some(0));
    let regex_json: Value = serde_json::from_slice(&regex.stdout).unwrap();
    assert_eq!(regex_json["regex"], true);
    let titles: Vec<&str> = regex_json["results"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["title"].as_str().unwrap())
        .collect();
    assert_eq!(titles, vec!["Alpha", "Beta"]);

    let limited = run_notee(root, &["--json", "search", "项目", "计划", "--limit", "1"]);
    let limited_json: Value = serde_json::from_slice(&limited.stdout).unwrap();
    assert_eq!(limited_json["results"].as_array().unwrap().len(), 1);
    assert_eq!(limited_json["results"][0]["title"], "Alpha");
    let limited_human = run_notee(root, &["search", "项目", "计划", "--limit", "1"]);
    let stdout = String::from_utf8_lossy(&limited_human.stdout);
    assert!(stdout.contains("共 2 篇匹配，显示前 1 篇"), "{stdout}");

    let none = run_notee(root, &["search", "not-here"]);
    assert_eq!(none.status.code(), Some(0));
    assert!(String::from_utf8_lossy(&none.stdout).contains("没有匹配的笔记"));
}

#[test]
fn cli_search_covers_all_registered_workspaces() {
    let dir = tempdir().unwrap();
    let base = fs::canonicalize(dir.path()).unwrap();
    let config = base.join("config");
    let state = base.join("state");
    let cwd = base.join("elsewhere");
    fs::create_dir_all(&cwd).unwrap();
    let a = base.join("alpha");
    let b = base.join("beta");
    let missing = base.join("missing");
    make_vault(&a, "a.md", "# Alpha\n主题在改\n");
    make_vault(&b, "b.md", "# Beta\n主题也在\n");
    write_registry(
        &config,
        &state,
        &[&a, &b, &missing],
        &[(&a, 100), (&b, 200)],
    );

    let output = run_global(&config, &state, &cwd, &["--json", "search", "主题"]);
    assert_eq!(
        output.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let json: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(json["command"], "search");
    assert_eq!(json["roots"].as_array().unwrap().len(), 2);
    assert!(
        json["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|warning| warning.as_str().unwrap().contains("missing")),
        "warnings: {}",
        json["warnings"]
    );
    let results = json["results"].as_array().unwrap();
    assert_eq!(results.len(), 2);
    for result in results {
        assert!(result["root"].is_string());
    }
    let alpha = results.iter().find(|r| r["title"] == "Alpha").unwrap();
    assert_eq!(alpha["root"], a.display().to_string());
    let beta = results.iter().find(|r| r["title"] == "Beta").unwrap();
    assert_eq!(beta["root"], b.display().to_string());

    // Explicit --root narrows to one workspace and uses the single-root shape.
    let narrow = Command::new(env!("CARGO_BIN_EXE_notee"))
        .args(["--root", a.to_str().unwrap(), "--json", "search", "主题"])
        .env_remove("NOTEE_ROOT")
        .output()
        .unwrap();
    assert_eq!(narrow.status.code(), Some(0));
    let narrow_json: Value = serde_json::from_slice(&narrow.stdout).unwrap();
    assert_eq!(narrow_json["results"].as_array().unwrap().len(), 1);
    assert!(narrow_json["root"].is_string());
    assert!(narrow_json["results"][0].get("root").is_none());
}

fn write_registry(config: &Path, state: &Path, workspaces: &[&Path], opened: &[(&Path, u64)]) {
    let paths: Vec<String> = workspaces
        .iter()
        .map(|path| path.display().to_string())
        .collect();
    write(
        &config.join("notee/config.json"),
        &serde_json::to_string_pretty(&serde_json::json!({
            "version": 1,
            "workspaces": paths,
        }))
        .unwrap(),
    );
    let vaults: Vec<Value> = opened
        .iter()
        .map(|(path, ms)| {
            serde_json::json!({
                "path": path.display().to_string(),
                "last_opened_ms": ms,
            })
        })
        .collect();
    write(
        &state.join("notee/state.json"),
        &serde_json::to_string_pretty(&serde_json::json!({
            "version": 1,
            "vaults": vaults,
        }))
        .unwrap(),
    );
}

fn make_vault(path: &Path, note: &str, body: &str) {
    write(&path.join(".notee"), "");
    write(&path.join(note), body);
}

#[test]
fn cli_commands_run_outside_vault_with_all_and_root_scopes() {
    let dir = tempdir().unwrap();
    let base = fs::canonicalize(dir.path()).unwrap();
    let config = base.join("config");
    let state = base.join("state");
    let cwd = base.join("elsewhere");
    fs::create_dir_all(&cwd).unwrap();
    let a = base.join("alpha");
    let b = base.join("beta");
    make_vault(&a, "a.md", "# Alpha\n@trigger every day 08:00\n");
    make_vault(&b, "b.md", "# Beta\n@trigger every day 09:00\n");
    write_registry(&config, &state, &[&a, &b], &[(&a, 100), (&b, 200)]);

    // Default scope: every registered workspace, from any cwd.
    let output = run_global(&config, &state, &cwd, &["--json", "triggers"]);
    assert_eq!(
        output.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let json: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(json["ok"], true);
    assert_eq!(json["command"], "triggers");
    assert_eq!(json["roots"].as_array().unwrap().len(), 2);
    let triggers = json["triggers"].as_array().unwrap();
    assert_eq!(triggers.len(), 2);
    for trigger in triggers {
        assert!(trigger["root"].is_string());
    }
    let alpha = triggers.iter().find(|t| t["title"] == "Alpha").unwrap();
    assert_eq!(alpha["root"], a.display().to_string());
    let beta = triggers.iter().find(|t| t["title"] == "Beta").unwrap();
    assert_eq!(beta["root"], b.display().to_string());

    // cwd inside a vault does not narrow the default scope.
    let output = run_global(&config, &state, &a, &["--json", "triggers"]);
    let json: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(json["triggers"].as_array().unwrap().len(), 2);

    // --root scopes to one workspace and keeps the old single shape.
    let output = run_global(
        &config,
        &state,
        &cwd,
        &["--json", "--root", a.to_str().unwrap(), "triggers"],
    );
    let json: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(json["root"], a.display().to_string());
    assert_eq!(json["triggers"].as_array().unwrap().len(), 1);
    assert_eq!(json["triggers"][0]["title"], "Alpha");

    let output = run_global(&config, &state, &cwd, &["triggers"]);
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("Alpha"), "stdout: {stdout}");
    assert!(stdout.contains("Beta"), "stdout: {stdout}");
    assert!(
        stdout.contains(&a.display().to_string()),
        "stdout: {stdout}"
    );

    // History aggregates and labels each workspace; --root narrows it.
    let output = run_global(
        &config,
        &state,
        &cwd,
        &[
            "--root",
            a.to_str().unwrap(),
            "run",
            a.join("a.md").to_str().unwrap(),
        ],
    );
    assert_eq!(output.status.code(), Some(0));
    std::thread::sleep(std::time::Duration::from_millis(5));
    let output = run_global(
        &config,
        &state,
        &cwd,
        &[
            "--root",
            b.to_str().unwrap(),
            "run",
            b.join("b.md").to_str().unwrap(),
        ],
    );
    assert_eq!(output.status.code(), Some(0));
    let output = run_global(&config, &state, &cwd, &["--json", "history"]);
    let json: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(json["command"], "history");
    assert_eq!(json["entries"].as_array().unwrap().len(), 2);
    for entry in json["entries"].as_array().unwrap() {
        assert!(entry["root"].is_string());
    }
    let output = run_global(
        &config,
        &state,
        &cwd,
        &[
            "--json",
            "--root",
            b.to_str().unwrap(),
            "history",
            "--limit",
            "5",
        ],
    );
    let json: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(json["root"], b.display().to_string());
    assert_eq!(json["entries"].as_array().unwrap().len(), 1);
    assert_eq!(json["entries"][0]["note"], "b.md");
    assert!(json["entries"][0].get("root").is_none());

    // Links aggregates per workspace and keeps the single shape with --root.
    write(&a.join("link.md"), "# Link\n[[a]]\n");
    let output = run_global(&config, &state, &cwd, &["--json", "links"]);
    assert_eq!(output.status.code(), Some(0));
    let json: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(json["command"], "links");
    assert_eq!(json["roots"].as_array().unwrap().len(), 2);
    let workspaces = json["workspaces"].as_array().unwrap();
    assert_eq!(workspaces.len(), 2);
    assert!(workspaces
        .iter()
        .all(|w| w["root"].is_string() && w["notes"].is_array()));
    let output = run_global(
        &config,
        &state,
        &cwd,
        &["--json", "--root", b.to_str().unwrap(), "links"],
    );
    let json: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(json["root"], b.display().to_string());
    assert!(json["notes"].is_array());
    assert!(json["stats"].is_object());

    // Workspace listing / add / remove.
    let output = run_global(&config, &state, &cwd, &["workspace"]);
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(
        String::from_utf8_lossy(&output.stdout)
            .lines()
            .collect::<Vec<_>>(),
        vec![b.display().to_string(), a.display().to_string()]
    );
    let output = run_global(&config, &state, &cwd, &["--json", "workspace"]);
    let json: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(json["ok"], true);
    assert_eq!(json["command"], "workspace");
    let entries = json["workspaces"].as_array().unwrap();
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0]["path"], b.display().to_string());
    assert_eq!(entries[0]["last_opened_ms"], 200);
    assert_eq!(entries[0]["valid"], true);

    let c = base.join("gamma");
    fs::create_dir_all(&c).unwrap();
    let output = run_global(
        &config,
        &state,
        &cwd,
        &["workspace", "add", c.to_str().unwrap()],
    );
    assert_eq!(
        output.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(c.join(".notee").exists());
    let output = run_global(
        &config,
        &state,
        &cwd,
        &["--json", "workspace", "add", c.to_str().unwrap()],
    );
    let json: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(json["added"], false);
    let output = run_global(&config, &state, &cwd, &["--json", "workspace"]);
    let json: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(json["workspaces"].as_array().unwrap().len(), 3);
    let output = run_global(
        &config,
        &state,
        &cwd,
        &["workspace", "remove", c.to_str().unwrap()],
    );
    assert_eq!(output.status.code(), Some(0));
    let output = run_global(
        &config,
        &state,
        &cwd,
        &["--json", "workspace", "remove", c.to_str().unwrap()],
    );
    assert_eq!(output.status.code(), Some(1));
    let json: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(json["ok"], false);

    // Missing registry: commands still work and explain the empty scope.
    let empty_config = base.join("empty-config");
    let empty_state = base.join("empty-state");
    let output = run_global(&empty_config, &empty_state, &cwd, &["--json", "triggers"]);
    assert_eq!(output.status.code(), Some(0));
    let json: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(json["roots"].as_array().unwrap().len(), 0);
    assert_eq!(json["daemon"]["alive"], false);
    assert_eq!(json["daemon"]["watching"], false);
    assert!(json["daemon"]["roots"].as_array().unwrap().is_empty());
    assert!(!json["warnings"].as_array().unwrap().is_empty());
    let output = run_global(&empty_config, &empty_state, &cwd, &["--json", "history"]);
    assert_eq!(output.status.code(), Some(0));
    let json: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(json["entries"].as_array().unwrap().len(), 0);
    let output = run_global(&empty_config, &empty_state, &cwd, &["--json", "links"]);
    assert_eq!(output.status.code(), Some(0));
    let json: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(json["workspaces"].as_array().unwrap().len(), 0);
    let output = run_global(&empty_config, &empty_state, &cwd, &["workspace"]);
    assert_eq!(output.status.code(), Some(0));
    assert!(output.stdout.is_empty());
    assert!(String::from_utf8_lossy(&output.stderr).contains("workspace add"));
}

#[cfg(unix)]
#[test]
fn cli_global_daemon_once_covers_all_workspaces() {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempdir().unwrap();
    let base = fs::canonicalize(dir.path()).unwrap();
    let config = base.join("config");
    let state = base.join("state");
    let cwd = base.join("cwd");
    fs::create_dir_all(&cwd).unwrap();
    let a = base.join("a");
    let b = base.join("b");
    make_vault(&a, "a.md", "# Note A\n@trigger cron=\"* * * * *\"\n");
    make_vault(&b, "b.md", "# Note B\n@trigger cron=\"* * * * *\"\n");
    write_registry(&config, &state, &[&a, &b], &[(&b, 200), (&a, 100)]);
    let bin_dir = base.join("bin");
    fs::create_dir_all(&bin_dir).unwrap();
    let fake = bin_dir.join("notify-send");
    fs::write(&fake, "#!/bin/sh\nexit 0\n").unwrap();
    fs::set_permissions(&fake, fs::Permissions::from_mode(0o755)).unwrap();
    let path = format!(
        "{}:{}",
        bin_dir.display(),
        std::env::var("PATH").unwrap_or_default()
    );

    let output = Command::new(env!("CARGO_BIN_EXE_notee"))
        .args(["--json", "daemon", "--once"])
        .current_dir(&cwd)
        .env("PATH", &path)
        .env("XDG_CONFIG_HOME", &config)
        .env("XDG_STATE_HOME", &state)
        .env_remove("NOTEE_ROOT")
        .output()
        .unwrap();
    assert_eq!(
        output.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let json: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(json["ok"], true);
    assert_eq!(json["once"], true);
    assert_eq!(json["roots"].as_array().unwrap().len(), 2);
    let fired = json["fired"].as_array().unwrap();
    assert_eq!(fired.len(), 2);
    let roots: Vec<&str> = fired
        .iter()
        .map(|item| item["root"].as_str().unwrap())
        .collect();
    assert!(roots.contains(&a.to_str().unwrap()));
    assert!(roots.contains(&b.to_str().unwrap()));

    // Same minute again: nothing should re-fire.
    let output = Command::new(env!("CARGO_BIN_EXE_notee"))
        .args(["--json", "daemon", "--once"])
        .current_dir(&cwd)
        .env("PATH", &path)
        .env("XDG_CONFIG_HOME", &config)
        .env("XDG_STATE_HOME", &state)
        .env_remove("NOTEE_ROOT")
        .output()
        .unwrap();
    let json: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(json["fired"].as_array().unwrap().len(), 0);
}

#[test]
fn cli_surfaces_vault_parse_warnings_in_links_triggers_and_daemon() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    write(&root.join(".notee"), "");
    write(&root.join("good.md"), "# Good\n");
    write(
        &root.join("legacy.md"),
        "# Old reminder\n@notify 提醒\n@trigger cron=\"* * * * *\"\n",
    );

    let output = run_notee(root, &["--json", "links"]);
    assert_eq!(
        output.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let json: Value = serde_json::from_slice(&output.stdout).unwrap();
    let warnings = json["warnings"].as_array().unwrap();
    assert!(
        warnings
            .iter()
            .any(|w| w.as_str().unwrap().contains("legacy.md")
                && w.as_str().unwrap().contains("@notify")),
        "warnings: {warnings:?}"
    );

    let output = run_notee(root, &["links"]);
    assert_eq!(output.status.code(), Some(0));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("警告") && stderr.contains("legacy.md"),
        "stderr: {stderr}"
    );

    let output = run_notee(root, &["--json", "triggers"]);
    assert_eq!(output.status.code(), Some(0));
    let json: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(json["triggers"].as_array().unwrap().len(), 0);
    assert!(
        json["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|w| w.as_str().unwrap().contains("legacy.md")),
        "warnings: {}",
        json["warnings"]
    );

    let output = run_notee(root, &["triggers"]);
    assert_eq!(output.status.code(), Some(0));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("警告") && stderr.contains("legacy.md"),
        "stderr: {stderr}"
    );

    let output = common::daemon_once(root).arg("--json").output().unwrap();
    assert_eq!(
        output.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let json: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert!(
        json["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|w| w.as_str().unwrap().contains("legacy.md")),
        "warnings: {}",
        json["warnings"]
    );

    let output = common::daemon_once(root).output().unwrap();
    assert_eq!(output.status.code(), Some(0));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("警告") && stderr.contains("legacy.md"),
        "stderr: {stderr}"
    );
}

#[test]
fn cli_workspace_version_field_is_restored_and_future_versions_rejected() {
    let dir = tempdir().unwrap();
    let base = fs::canonicalize(dir.path()).unwrap();
    let config = base.join("config");
    let state = base.join("state");
    let cwd = base.join("cwd");
    fs::create_dir_all(&cwd).unwrap();
    let a = base.join("a");
    let b = base.join("b");
    make_vault(&a, "a.md", "# A\n");
    make_vault(&b, "b.md", "# B\n");
    let config_file = config.join("notee/config.json");
    let state_file = state.join("notee/state.json");

    // Missing version fields are accepted (compat) and saved back as version 1.
    write(&config_file, "{\"workspaces\":[]}\n");
    write(&state_file, "{\"vaults\":[]}\n");
    let output = run_global(
        &config,
        &state,
        &cwd,
        &["workspace", "add", a.to_str().unwrap()],
    );
    assert_eq!(
        output.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let saved_config: Value =
        serde_json::from_str(&fs::read_to_string(&config_file).unwrap()).unwrap();
    let saved_state: Value =
        serde_json::from_str(&fs::read_to_string(&state_file).unwrap()).unwrap();
    assert_eq!(saved_config["version"], 1);
    assert_eq!(saved_state["version"], 1);

    // Explicit version 0 is still accepted and normalized to 1 on save.
    write(&config_file, "{\"version\":0,\"workspaces\":[]}\n");
    write(&state_file, "{\"version\":0,\"vaults\":[]}\n");
    let output = run_global(
        &config,
        &state,
        &cwd,
        &["workspace", "add", b.to_str().unwrap()],
    );
    assert_eq!(output.status.code(), Some(0));
    let saved_config: Value =
        serde_json::from_str(&fs::read_to_string(&config_file).unwrap()).unwrap();
    assert_eq!(saved_config["version"], 1);
    assert_eq!(saved_config["workspaces"].as_array().unwrap().len(), 1);

    // Future config version: rejected and left untouched.
    write(
        &config_file,
        &serde_json::to_string_pretty(&serde_json::json!({
            "version": 99,
            "workspaces": [a.display().to_string()],
        }))
        .unwrap(),
    );
    write(&state_file, "{\"version\":1,\"vaults\":[]}\n");
    let output = run_global(&config, &state, &cwd, &["--json", "workspace"]);
    assert_eq!(output.status.code(), Some(1));
    let json: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(json["ok"], false);
    assert_eq!(json["error"]["kind"], "invalid");
    assert!(
        json["error"]["message"]
            .as_str()
            .unwrap()
            .contains("不支持版本 99"),
        "json: {json}"
    );
    let untouched: Value =
        serde_json::from_str(&fs::read_to_string(&config_file).unwrap()).unwrap();
    assert_eq!(untouched["version"], 99);

    // Future state version is rejected too.
    write(
        &config_file,
        &serde_json::to_string_pretty(&serde_json::json!({
            "version": 1,
            "workspaces": [a.display().to_string()],
        }))
        .unwrap(),
    );
    write(
        &state_file,
        &serde_json::to_string_pretty(&serde_json::json!({
            "version": 2,
            "vaults": [],
        }))
        .unwrap(),
    );
    let output = run_global(&config, &state, &cwd, &["--json", "workspace"]);
    assert_eq!(output.status.code(), Some(1));
    let json: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(json["error"]["kind"], "invalid");
    assert!(
        json["error"]["message"]
            .as_str()
            .unwrap()
            .contains("不支持版本 2"),
        "json: {json}"
    );
}

#[test]
fn cli_workspace_add_rejects_future_version_before_creating_marker() {
    let dir = tempdir().unwrap();
    let base = fs::canonicalize(dir.path()).unwrap();
    let config = base.join("config");
    let state = base.join("state");
    let cwd = base.join("cwd");
    fs::create_dir_all(&cwd).unwrap();
    let target = base.join("target");
    fs::create_dir_all(&target).unwrap();
    assert!(!target.join(".notee").exists());
    write(
        &config.join("notee/config.json"),
        &serde_json::to_string_pretty(&serde_json::json!({
            "version": 99,
            "workspaces": [],
        }))
        .unwrap(),
    );
    write(
        &state.join("notee/state.json"),
        "{\"version\":1,\"vaults\":[]}\n",
    );

    let output = run_global(
        &config,
        &state,
        &cwd,
        &["--json", "workspace", "add", target.to_str().unwrap()],
    );
    assert_eq!(output.status.code(), Some(1));
    let json: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(json["ok"], false);
    assert_eq!(json["error"]["kind"], "invalid");
    assert!(
        json["error"]["message"]
            .as_str()
            .unwrap()
            .contains("不支持版本 99"),
        "json: {json}"
    );
    assert!(
        !target.join(".notee").exists(),
        "version validation must happen before creating the .notee marker"
    );
}

#[test]
fn cli_rejects_extreme_timeout_without_panicking() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    write(&root.join(".notee"), "");
    let note = root.join("note.md");
    write(&note, "# Note\n@py\nprint(\"hi\")\n@end\n");

    for timeout in ["1e19", "1e300"] {
        let output = run_notee(
            root,
            &[
                "--timeout",
                timeout,
                "--json",
                "run",
                note.to_str().unwrap(),
            ],
        );
        assert_eq!(
            output.status.code(),
            Some(1),
            "timeout {timeout}: stderr: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(
            !String::from_utf8_lossy(&output.stderr).contains("panicked"),
            "timeout {timeout} panicked: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let json: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(json["ok"], false);
        assert_eq!(json["command"], "run");
        assert_eq!(json["error"]["kind"], "invalid");
        assert!(
            json["error"]["message"]
                .as_str()
                .unwrap()
                .contains("timeout"),
            "json: {json}"
        );
    }
}

#[test]
fn cli_help_lists_human_commands_and_hides_internal_interface() {
    let help = Command::new(env!("CARGO_BIN_EXE_notee"))
        .args(["--lang", "en"])
        .arg("--help")
        .output()
        .unwrap();
    assert_eq!(help.status.code(), Some(0));
    let stdout = String::from_utf8_lossy(&help.stdout);
    for command in [
        "quick",
        "remind",
        "tui",
        "run",
        "check",
        "triggers",
        "history",
        "workspace",
        "daemon",
        "lsp",
    ] {
        assert!(
            stdout.contains(command),
            "help missing `{command}`:\n{stdout}"
        );
    }
    for hidden in [
        "inspect",
        "links",
        "--json",
        "--once",
        "--cwd-file",
        "--last",
        "--stdin-note",
    ] {
        assert!(!stdout.contains(hidden), "help leaks `{hidden}`:\n{stdout}");
    }
    assert!(
        stdout.contains("without a subcommand"),
        "help missing bare-invocation hint:\n{stdout}"
    );

    let run_help = Command::new(env!("CARGO_BIN_EXE_notee"))
        .args(["run", "--help"])
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&run_help.stdout);
    assert!(
        stdout.contains("--notify"),
        "run help missing --notify:\n{stdout}"
    );
    assert!(
        !stdout.contains("--json"),
        "run help leaks --json:\n{stdout}"
    );

    let daemon_help = Command::new(env!("CARGO_BIN_EXE_notee"))
        .args(["daemon", "--help"])
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&daemon_help.stdout);
    assert!(
        !stdout.contains("--once"),
        "daemon help leaks --once:\n{stdout}"
    );
}

#[test]
fn cli_bare_invocation_requires_interactive_terminal_for_tui() {
    let config = tempfile::tempdir().unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_notee"))
        .env("XDG_CONFIG_HOME", config.path())
        .env("LC_ALL", "zh_CN.UTF-8")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("交互式终端"), "stderr: {stderr}");

    let output = Command::new(env!("CARGO_BIN_EXE_notee"))
        .args(["--json"])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    let json: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(json["ok"], false);
    assert_eq!(json["command"], "tui");
}

#[test]
fn cli_triggers_reports_daemon_heartbeat_and_last_run() {
    let dir = tempdir().unwrap();
    let base = fs::canonicalize(dir.path()).unwrap();
    let config = base.join("config");
    let state = base.join("state");
    let cwd = base.join("cwd");
    fs::create_dir_all(&cwd).unwrap();
    let root = base.join("vault");
    make_vault(
        &root,
        "reminder.md",
        "# 电路实验\n@trigger every day 08:00\n",
    );
    write_registry(&config, &state, &[&root], &[(&root, 100)]);
    let set_heartbeat = |vault: &Path, heartbeat_ms: u64, evaluated_ms: u64| {
        write(
            &vault.join(".state/daemon.json"),
            &serde_json::to_string(&serde_json::json!({
                "version": 1,
                "pid": 4242,
                "heartbeat_ms": heartbeat_ms,
                "evaluated_ms": evaluated_ms,
            }))
            .unwrap(),
        );
    };

    // No heartbeat yet -> daemon reported as down.
    let output = run_global(&config, &state, &cwd, &["--json", "triggers"]);
    assert_eq!(
        output.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let json: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(json["daemon"]["alive"], false);
    assert_eq!(json["daemon"]["heartbeat_ms"], Value::Null);
    assert_eq!(json["daemon"]["watching"], false);
    assert!(json["daemon"]["roots"].as_array().unwrap().is_empty());
    let output = run_global(&config, &state, &cwd, &["triggers"]);
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("未运行（没有心跳）"), "stdout: {stdout}");

    // Fresh heartbeat watching the registered vault.
    let now = notee_core::now_ms();
    set_heartbeat(&root, now, now);
    let output = run_global(&config, &state, &cwd, &["--json", "triggers"]);
    let json: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(json["daemon"]["alive"], true);
    assert_eq!(json["daemon"]["watching"], true);
    assert_eq!(json["daemon"]["roots"][0], root.display().to_string());

    // Run the note manually so history has a "last run" entry.
    let note = root.join("reminder.md");
    let output = run_global(
        &config,
        &state,
        &cwd,
        &[
            "--root",
            root.to_str().unwrap(),
            "run",
            note.to_str().unwrap(),
        ],
    );
    assert_eq!(
        output.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let output = run_global(&config, &state, &cwd, &["triggers"]);
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("daemon: 运行中"), "stdout: {stdout}");
    assert!(stdout.contains("上次"), "stdout: {stdout}");
    assert!(stdout.contains("成功"), "stdout: {stdout}");
    assert!(stdout.contains("（手动）"), "stdout: {stdout}");

    // Only one of two registered vaults is watched -> warning in human output.
    let other = base.join("other");
    make_vault(&other, "other.md", "# Other\n");
    write_registry(
        &config,
        &state,
        &[&root, &other],
        &[(&root, 100), (&other, 200)],
    );
    fs::remove_file(root.join(".state/daemon.json")).unwrap();
    set_heartbeat(&other, notee_core::now_ms(), notee_core::now_ms());
    let output = run_global(&config, &state, &cwd, &["--json", "triggers"]);
    let json: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(json["daemon"]["alive"], true);
    assert_eq!(json["daemon"]["watching"], false);
    assert_eq!(json["daemon"]["roots"].as_array().unwrap().len(), 1);
    assert_eq!(json["daemon"]["roots"][0], other.display().to_string());
    let output = run_global(&config, &state, &cwd, &["triggers"]);
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("没有监听"), "stdout: {stdout}");
    assert!(stdout.contains(root.to_str().unwrap()), "stdout: {stdout}");

    // Both heartbeats fresh -> fully watched.
    let now = notee_core::now_ms();
    set_heartbeat(&root, now, now);
    set_heartbeat(&other, now, now);
    let output = run_global(&config, &state, &cwd, &["--json", "triggers"]);
    let json: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(json["daemon"]["alive"], true);
    assert_eq!(json["daemon"]["watching"], true);
    assert_eq!(json["daemon"]["roots"].as_array().unwrap().len(), 2);

    // Stale heartbeats -> daemon down.
    let stale = notee_core::now_ms().saturating_sub(300_000);
    set_heartbeat(&root, stale, stale);
    set_heartbeat(&other, stale, stale);
    let output = run_global(&config, &state, &cwd, &["--json", "triggers"]);
    let json: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(json["daemon"]["alive"], false);
    assert_eq!(json["daemon"]["watching"], false);
    let output = run_global(&config, &state, &cwd, &["triggers"]);
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("未运行"), "stdout: {stdout}");
    assert!(stdout.contains("最后心跳"), "stdout: {stdout}");

    // A future heartbeat (clock rollback) is not treated as alive.
    let future = notee_core::now_ms() + 86_400_000;
    set_heartbeat(&root, future, future);
    let output = run_global(&config, &state, &cwd, &["--json", "triggers"]);
    let json: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(json["daemon"]["alive"], false);
    assert_eq!(json["daemon"]["watching"], false);
    let output = run_global(&config, &state, &cwd, &["triggers"]);
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("在未来"), "stdout: {stdout}");

    // Corrupt heartbeat is treated as missing instead of crashing.
    fs::remove_file(other.join(".state/daemon.json")).unwrap();
    write(&root.join(".state/daemon.json"), "{broken");
    let output = run_global(&config, &state, &cwd, &["--json", "triggers"]);
    assert_eq!(output.status.code(), Some(0));
    let json: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(json["daemon"]["alive"], false);
    assert_eq!(json["daemon"]["watching"], false);
    assert_eq!(json["daemon"]["heartbeat_ms"], Value::Null);
    let output = run_global(&config, &state, &cwd, &["triggers"]);
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("没有心跳"), "stdout: {stdout}");
}

#[cfg(unix)]
#[test]
fn cli_run_notify_times_out_without_failing_the_note() {
    use std::os::unix::fs::PermissionsExt;
    use std::time::{Duration, Instant};

    let dir = tempdir().unwrap();
    let root = dir.path();
    write(&root.join(".notee"), "");
    write(&root.join("hello.md"), "# Hello\n");
    let fake = root.join("notify-send");
    write(
        &fake,
        "#!/bin/sh\necho started > state\nsleep 10\necho finished > state\n",
    );
    fs::set_permissions(&fake, fs::Permissions::from_mode(0o755)).unwrap();
    let start = Instant::now();
    let output = Command::new(env!("CARGO_BIN_EXE_notee"))
        .args(["--lang", "zh-CN"])
        .current_dir(root)
        .args(["run", "hello.md", "--notify"])
        .env("PATH", format!("{}:/usr/bin:/bin", root.display()))
        .output()
        .unwrap();
    assert!(start.elapsed() < Duration::from_secs(8));
    assert!(output.status.success(), "{output:?}");
    assert!(String::from_utf8_lossy(&output.stderr).contains("桌面通知发送失败"));
    assert_eq!(fs::read_to_string(root.join("state")).unwrap(), "started\n");
}

#[cfg(unix)]
#[test]
fn cli_run_notify_uses_desktop_notification_without_consuming_triggers() {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempdir().unwrap();
    let root = dir.path();
    write(&root.join(".notee"), "");
    let note = root.join("reminder.md");
    write(&note, "# 去看一下电路实验吧\n@trigger at 17:00\n");
    let bin_dir = dir.path().join("bin");
    fs::create_dir_all(&bin_dir).unwrap();
    let standalone = without_installed_icon(&bin_dir);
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
    let output = Command::new(&standalone)
        .args(["--lang", "zh-CN"])
        .arg("--root")
        .arg(root)
        .args(["run", note.to_str().unwrap(), "--notify"])
        .env("PATH", &path)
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
    assert_eq!(
        logged.lines().collect::<Vec<_>>(),
        vec![
            "--app-name=NoteE",
            "--icon=dialog-information",
            "--",
            "去看一下电路实验吧",
            "定时提醒 · at 17:00",
        ]
    );
    // Manual test run must not create or consume trigger state.
    assert!(!root.join(".state/triggers.json").exists());
    let history = notee_core::read_history(root).unwrap();
    assert_eq!(history.len(), 1);
    assert!(history[0].trigger.is_none());

    // Pre-execution errors also notify failure with metadata read before running.
    let bad = root.join("missing-input.md");
    write(
        &bad,
        "# 缺输入\n@input who\n@trigger at 17:00\n@py\nprint(who)\n@end\n",
    );
    write(&log, "");
    let output = Command::new(env!("CARGO_BIN_EXE_notee"))
        .args(["--lang", "zh-CN"])
        .arg("--root")
        .arg(root)
        .args(["run", bad.to_str().unwrap(), "--notify"])
        .env("PATH", &path)
        .env("NOTEE_TEST_NOTIFY_LOG", &log)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    let logged = fs::read_to_string(&log).unwrap();
    assert!(logged.contains("缺输入"), "log: {logged}");
    assert!(logged.contains("运行失败："), "log: {logged}");

    // Metadata is captured before the note runs, even if the script deletes itself.
    let ephemeral = root.join("ephemeral.md");
    let path_lit = serde_json::to_string(&ephemeral.display().to_string()).unwrap();
    write(
        &ephemeral,
        &format!("# 临时笔记\n@trigger at 17:00\n@py\nimport os\nos.remove({path_lit})\n@end\n"),
    );
    write(&log, "");
    let output = Command::new(env!("CARGO_BIN_EXE_notee"))
        .args(["--lang", "zh-CN"])
        .arg("--root")
        .arg(root)
        .args(["run", ephemeral.to_str().unwrap(), "--notify"])
        .env("PATH", &path)
        .env("NOTEE_TEST_NOTIFY_LOG", &log)
        .output()
        .unwrap();
    assert!(
        output.status.code() == Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(!ephemeral.exists());
    let logged = fs::read_to_string(&log).unwrap();
    assert!(logged.contains("临时笔记"), "log: {logged}");
    assert!(logged.contains("定时提醒 · at 17:00"), "log: {logged}");

    // Missing notes and malformed --input also notify failure before running.
    let missing = root.join("missing.md");
    write(&log, "");
    let output = Command::new(env!("CARGO_BIN_EXE_notee"))
        .args(["--lang", "zh-CN"])
        .arg("--root")
        .arg(root)
        .args(["run", missing.to_str().unwrap(), "--notify"])
        .env("PATH", &path)
        .env("NOTEE_TEST_NOTIFY_LOG", &log)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    let logged = fs::read_to_string(&log).unwrap();
    assert!(logged.contains("运行失败："), "log: {logged}");
    assert!(logged.contains("missing.md"), "log: {logged}");
    write(&log, "");
    let output = Command::new(env!("CARGO_BIN_EXE_notee"))
        .args(["--lang", "zh-CN"])
        .arg("--root")
        .arg(root)
        .args([
            "run",
            note.to_str().unwrap(),
            "--notify",
            "--input",
            "broken",
        ])
        .env("PATH", &path)
        .env("NOTEE_TEST_NOTIFY_LOG", &log)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    let logged = fs::read_to_string(&log).unwrap();
    assert!(logged.contains("运行失败："), "log: {logged}");
    assert!(logged.contains("去看一下电路实验吧"), "log: {logged}");

    write(&log, "");
    write(&root.join(".notee.toml"), "[execution]\ntimeout_secs = 0");
    let output = Command::new(env!("CARGO_BIN_EXE_notee"))
        .args(["--lang", "zh-CN"])
        .arg("--root")
        .arg(root)
        .args(["run", note.to_str().unwrap(), "--notify"])
        .env("PATH", &path)
        .env("NOTEE_TEST_NOTIFY_LOG", &log)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    let logged = fs::read_to_string(&log).unwrap();
    assert!(
        logged.contains("运行失败：") && logged.contains(".notee.toml"),
        "log: {logged}"
    );
    fs::remove_file(root.join(".notee.toml")).unwrap();

    // notify-send failure is surfaced as a warning.
    fs::write(&fake, "#!/bin/sh\nexit 1\n").unwrap();
    fs::set_permissions(&fake, fs::Permissions::from_mode(0o755)).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_notee"))
        .args(["--lang", "zh-CN"])
        .arg("--root")
        .arg(root)
        .args(["run", note.to_str().unwrap(), "--notify"])
        .env("PATH", &path)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(0));
    assert!(String::from_utf8_lossy(&output.stderr).contains("桌面通知发送失败"));
}

#[cfg(unix)]
#[test]
fn cli_daemon_catches_up_missed_trigger_and_writes_heartbeat() {
    use std::os::unix::fs::PermissionsExt;
    use std::process::Stdio;
    use std::time::{Duration, Instant, SystemTime};

    let dir = tempdir().unwrap();
    let base = fs::canonicalize(dir.path()).unwrap();
    let config = base.join("config");
    let state = base.join("state");
    let cwd = base.join("cwd");
    fs::create_dir_all(&cwd).unwrap();
    let root = base.join("vault");
    fs::create_dir_all(&root).unwrap();
    write(&root.join(".notee"), "");
    let now = notee_core::now_ms();
    let missed = now.saturating_sub(2 * 60_000);
    let local = notee_core::local_time((missed / 1000) as i64);
    let time = format!("{:02}:{:02}", local.hour, local.minute);
    let note = root.join("missed.md");
    write(&note, &format!("# 错过的提醒\n@trigger at {time}\n"));
    fs::File::options()
        .write(true)
        .open(&note)
        .unwrap()
        .set_modified(SystemTime::now() - Duration::from_secs(300))
        .unwrap();
    write_registry(&config, &state, &[&root], &[(&root, 100)]);
    let beat_path = root.join(".state/daemon.json");
    let old = now.saturating_sub(5 * 60_000);
    write(
        &beat_path,
        &serde_json::to_string(&serde_json::json!({
            "version": 1,
            "pid": 1,
            "heartbeat_ms": old,
            "evaluated_ms": old,
        }))
        .unwrap(),
    );
    let bin_dir = base.join("bin");
    fs::create_dir_all(&bin_dir).unwrap();
    let fake = bin_dir.join("notify-send");
    fs::write(
        &fake,
        "#!/bin/sh\nprintf '%s\\n' \"$@\" >> \"$NOTEE_TEST_NOTIFY_LOG\"\n",
    )
    .unwrap();
    fs::set_permissions(&fake, fs::Permissions::from_mode(0o755)).unwrap();
    let log = base.join("notify.log");
    let path = format!(
        "{}:{}",
        bin_dir.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let mut child = Command::new(env!("CARGO_BIN_EXE_notee"))
        .args(["--lang", "zh-CN"])
        .args(["daemon"])
        .current_dir(&cwd)
        .env("PATH", &path)
        .env("XDG_CONFIG_HOME", &config)
        .env("XDG_STATE_HOME", &state)
        .env_remove("NOTEE_ROOT")
        .env("NOTEE_TEST_NOTIFY_LOG", &log)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let history_path = root.join(".state/history.jsonl");
    let deadline = Instant::now() + Duration::from_secs(6);
    let mut ready = false;
    while Instant::now() < deadline {
        let history_ready = history_path.exists();
        let notify_ready = fs::read_to_string(&log)
            .map(|text| text.contains("补发"))
            .unwrap_or(false);
        let beat_ready = fs::read_to_string(&beat_path)
            .ok()
            .and_then(|text| serde_json::from_str::<Value>(&text).ok())
            .and_then(|beat| beat["evaluated_ms"].as_u64())
            .is_some_and(|evaluated| evaluated >= now);
        if history_ready && notify_ready && beat_ready {
            ready = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let _ = child.kill();
    let output = child.wait_with_output().unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        ready,
        "daemon did not catch up\nstdout: {stdout}\nstderr: {stderr}"
    );
    let history = notee_core::read_history(&root).unwrap();
    assert_eq!(history.len(), 1, "stdout: {stdout}\nstderr: {stderr}");
    assert_eq!(history[0].note, "missed.md");
    let trigger = history[0].trigger.as_deref().unwrap_or_default();
    assert!(trigger.contains("（补发）"), "trigger: {trigger}");
    let logged = fs::read_to_string(&log).unwrap();
    assert!(logged.contains("补发"), "notify log: {logged}");
    let beat: Value = serde_json::from_str(&fs::read_to_string(&beat_path).unwrap()).unwrap();
    assert!(
        beat["heartbeat_ms"].as_u64().unwrap() >= now,
        "heartbeat: {beat}"
    );
    assert!(
        beat["evaluated_ms"].as_u64().unwrap() >= now,
        "heartbeat: {beat}"
    );
    assert!(beat.get("roots").is_none(), "heartbeat: {beat}");
}

#[cfg(unix)]
#[test]
fn cli_daemon_ignores_future_heartbeat_and_runs_current_minute() {
    use std::os::unix::fs::PermissionsExt;
    use std::process::Stdio;
    use std::time::{Duration, Instant};

    let dir = tempdir().unwrap();
    let base = fs::canonicalize(dir.path()).unwrap();
    let config = base.join("config");
    let state = base.join("state");
    let cwd = base.join("cwd");
    fs::create_dir_all(&cwd).unwrap();
    let root = base.join("vault");
    fs::create_dir_all(&root).unwrap();
    write(&root.join(".notee"), "");
    let now = notee_core::now_ms();
    let local = notee_core::local_time((now / 1000) as i64);
    let time = format!("{:02}:{:02}", local.hour, local.minute);
    let next_local = notee_core::local_time((now / 1000 + 60) as i64);
    let next_time = format!("{:02}:{:02}", next_local.hour, next_local.minute);
    write(
        &root.join("now.md"),
        &format!("# 当前分钟\n@trigger at {time}\n@trigger at {next_time}\n"),
    );
    write_registry(&config, &state, &[&root], &[(&root, 100)]);
    let beat_path = root.join(".state/daemon.json");
    let future = now + 86_400_000;
    write(
        &beat_path,
        &serde_json::to_string(&serde_json::json!({
            "version": 1,
            "pid": 1,
            "heartbeat_ms": future,
            "evaluated_ms": future,
        }))
        .unwrap(),
    );
    let bin_dir = base.join("bin");
    fs::create_dir_all(&bin_dir).unwrap();
    let fake = bin_dir.join("notify-send");
    fs::write(
        &fake,
        "#!/bin/sh\nprintf '%s\\n' \"$@\" >> \"$NOTEE_TEST_NOTIFY_LOG\"\n",
    )
    .unwrap();
    fs::set_permissions(&fake, fs::Permissions::from_mode(0o755)).unwrap();
    let log = base.join("notify.log");
    let path = format!(
        "{}:{}",
        bin_dir.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let mut child = Command::new(env!("CARGO_BIN_EXE_notee"))
        .args(["--lang", "zh-CN"])
        .args(["daemon"])
        .current_dir(&cwd)
        .env("PATH", &path)
        .env("XDG_CONFIG_HOME", &config)
        .env("XDG_STATE_HOME", &state)
        .env_remove("NOTEE_ROOT")
        .env("NOTEE_TEST_NOTIFY_LOG", &log)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let history_path = root.join(".state/history.jsonl");
    let deadline = Instant::now() + Duration::from_secs(6);
    let mut ready = false;
    while Instant::now() < deadline {
        let history_ready = history_path.exists();
        let beat_ready = fs::read_to_string(&beat_path)
            .ok()
            .and_then(|text| serde_json::from_str::<Value>(&text).ok())
            .and_then(|beat| beat["evaluated_ms"].as_u64())
            .is_some_and(|evaluated| evaluated > 0 && evaluated <= notee_core::now_ms());
        if history_ready && beat_ready {
            ready = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let _ = child.kill();
    let output = child.wait_with_output().unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        ready,
        "daemon did not run current minute\nstdout: {stdout}\nstderr: {stderr}"
    );
    let history = notee_core::read_history(&root).unwrap();
    assert_eq!(history.len(), 1, "stdout: {stdout}\nstderr: {stderr}");
    assert_eq!(history[0].note, "now.md");
    let trigger = history[0].trigger.as_deref().unwrap_or_default();
    assert!(
        trigger == format!("at {time}") || trigger == format!("at {next_time}"),
        "trigger: {trigger}"
    );
    assert!(!trigger.contains("补发"), "trigger: {trigger}");
    let logged = fs::read_to_string(&log).unwrap();
    assert!(!logged.contains("补发"), "notify log: {logged}");
}

#[test]
fn cli_triggers_last_run_is_per_trigger() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    write(&root.join(".notee"), "");
    write(
        &root.join("two.md"),
        "# 两个闹钟\n@trigger at 08:00\n@trigger every day 20:00\n",
    );
    write(&root.join("one.md"), "# 手动笔记\n@trigger at 09:00\n");
    write(
        &root.join("mixed.md"),
        "# 混合补发\n@trigger at 07:00\n@trigger every day 21:00\n",
    );
    let entry =
        |note: &str, title: &str, trigger: Option<&str>, status: &str, ok: bool, at: u64| {
            serde_json::json!({
                "version": 1,
                "note": note,
                "title": title,
                "trigger": trigger,
                "status": status,
                "ok": ok,
                "blocks": 0,
                "exit_code": null,
                "timed_out": false,
                "started_at_ms": at,
                "duration_ms": 1,
                "inputs": {},
                "stdout": "",
                "stderr": "",
                "output": null,
                "output_written": false,
                "error": null,
            })
            .to_string()
        };
    let lines = [
        entry("two.md", "两个闹钟", Some("at 08:00"), "ok", true, 1_000),
        entry(
            "two.md",
            "两个闹钟",
            Some("every day 20:00"),
            "error",
            false,
            2_000,
        ),
        entry("one.md", "手动笔记", None, "ok", true, 3_000),
        entry(
            "mixed.md",
            "混合补发",
            Some("at 07:00, every day 21:00（补发）"),
            "ok",
            true,
            4_000,
        ),
    ];
    write(
        &root.join(".state/history.jsonl"),
        &format!("{}\n", lines.join("\n")),
    );

    let output = run_notee(root, &["triggers"]);
    assert_eq!(
        output.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    let at_08 = stdout
        .lines()
        .find(|line| line.contains("[at 08:00]"))
        .unwrap_or_else(|| panic!("missing [at 08:00] line:\n{stdout}"));
    assert!(at_08.contains("上次") && at_08.contains("成功"), "{at_08}");
    assert!(!at_08.contains("失败"), "{at_08}");
    let every_20 = stdout
        .lines()
        .find(|line| line.contains("[every day 20:00]"))
        .unwrap_or_else(|| panic!("missing [every day 20:00] line:\n{stdout}"));
    assert!(every_20.contains("失败"), "{every_20}");
    assert!(!every_20.contains(" 成功"), "{every_20}");
    let manual = stdout
        .lines()
        .find(|line| line.contains("[at 09:00]"))
        .unwrap_or_else(|| panic!("missing [at 09:00] line:\n{stdout}"));
    assert!(
        manual.contains("（手动）") && manual.contains("成功"),
        "{manual}"
    );
    let mixed_07 = stdout
        .lines()
        .find(|line| line.contains("[at 07:00]"))
        .unwrap_or_else(|| panic!("missing [at 07:00] line:\n{stdout}"));
    assert!(
        mixed_07.contains("成功") && !mixed_07.contains("（补发）"),
        "{mixed_07}"
    );
    let mixed_21 = stdout
        .lines()
        .find(|line| line.contains("[every day 21:00]"))
        .unwrap_or_else(|| panic!("missing [every day 21:00] line:\n{stdout}"));
    assert!(
        mixed_21.contains("成功") && mixed_21.contains("（补发）"),
        "{mixed_21}"
    );
}

#[test]
fn cli_remind_add_list_cancel_without_a_vault() {
    let dir = tempdir().unwrap();
    let base = fs::canonicalize(dir.path()).unwrap();
    let config = base.join("config");
    let state = base.join("state");
    let cwd = base.join("cwd");
    fs::create_dir_all(&cwd).unwrap();

    let output = run_global(&config, &state, &cwd, &["remind"]);
    assert_eq!(
        output.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("未运行"), "stdout: {stdout}");
    assert!(stdout.contains("还没有提醒"), "stdout: {stdout}");

    let output = run_global(&config, &state, &cwd, &["remind", "17:00", "去看电路实验"]);
    assert_eq!(
        output.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("已添加提醒 #1"), "stdout: {stdout}");
    assert!(stdout.contains("17:00"), "stdout: {stdout}");
    assert!(stdout.contains("去看电路实验"), "stdout: {stdout}");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("提醒服务没在运行"), "stderr: {stderr}");

    let output = run_global(&config, &state, &cwd, &["remind", "daily", "08:00", "吃药"]);
    assert_eq!(output.status.code(), Some(0));
    assert!(String::from_utf8_lossy(&output.stdout).contains("已添加提醒 #2"));
    let output = run_global(
        &config,
        &state,
        &cwd,
        &["remind", "tomorrow", "09:30", "交作业"],
    );
    assert_eq!(output.status.code(), Some(0));
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("已添加提醒 #3"), "stdout: {stdout}");
    assert!(stdout.contains("明天 09:30"), "stdout: {stdout}");

    let output = run_global(&config, &state, &cwd, &["remind"]);
    assert_eq!(output.status.code(), Some(0));
    let stdout = String::from_utf8_lossy(&output.stdout);
    let first_line = stdout
        .lines()
        .find(|line| line.starts_with("#1  "))
        .unwrap_or_else(|| panic!("missing #1 line:\n{stdout}"));
    assert!(
        first_line.contains("17:00") && first_line.contains("去看电路实验"),
        "{first_line}"
    );
    assert!(stdout.contains("#2  每天 08:00  吃药"), "stdout: {stdout}");
    let third_line = stdout
        .lines()
        .find(|line| line.starts_with("#3  "))
        .unwrap_or_else(|| panic!("missing #3 line:\n{stdout}"));
    assert!(
        third_line.contains("09:30") && third_line.contains("交作业"),
        "{third_line}"
    );
    assert!(
        stdout.contains("取消某条：notee remind cancel <编号>"),
        "stdout: {stdout}"
    );

    let output = run_global(&config, &state, &cwd, &["--json", "remind"]);
    assert_eq!(output.status.code(), Some(0));
    let json: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(json["ok"], true);
    assert_eq!(json["command"], "remind");
    assert_eq!(json["action"], "list");
    assert_eq!(json["daemon"]["running"], false);
    assert_eq!(json["daemon"]["heartbeat_ms"], Value::Null);
    let reminders = json["reminders"].as_array().unwrap();
    assert_eq!(reminders.len(), 3);
    assert_eq!(reminders[0]["id"], 1);
    assert_eq!(reminders[0]["kind"], "once");
    assert_eq!(reminders[0]["time"], "17:00");
    assert_eq!(reminders[0]["text"], "去看电路实验");
    assert!(reminders[0]["date"].is_string());
    assert!(reminders[0]["schedule"].as_str().unwrap().contains("17:00"));
    assert_eq!(reminders[1]["kind"], "daily");
    assert_eq!(reminders[1]["date"], Value::Null);
    assert_eq!(reminders[1]["schedule"], "每天 08:00");
    assert!(reminders[2]["schedule"].as_str().unwrap().contains("09:30"));

    // Add with --json reports the new reminder.
    let output = run_global(
        &config,
        &state,
        &cwd,
        &["--json", "remind", "18:00", "买牛奶"],
    );
    assert_eq!(output.status.code(), Some(0));
    let json: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(json["action"], "add");
    assert_eq!(json["reminder"]["id"], 4);
    assert_eq!(json["reminder"]["text"], "买牛奶");

    let output = run_global(&config, &state, &cwd, &["remind", "cancel", "2"]);
    assert_eq!(
        output.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("已取消提醒 #2"), "stdout: {stdout}");
    assert!(stdout.contains("吃药"), "stdout: {stdout}");
    let output = run_global(&config, &state, &cwd, &["remind"]);
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(!stdout.contains("吃药"), "stdout: {stdout}");
    assert!(stdout.contains("#1  "), "stdout: {stdout}");
    assert!(stdout.contains("#3  "), "stdout: {stdout}");
    assert!(stdout.contains("#4  "), "stdout: {stdout}");

    // Unknown ids and bad input produce clear errors.
    let output = run_global(&config, &state, &cwd, &["remind", "cancel", "9"]);
    assert_eq!(output.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&output.stderr).contains("没有编号为 9 的提醒"));
    let output = run_global(&config, &state, &cwd, &["remind", "cancel", "abc"]);
    assert_eq!(output.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&output.stderr).contains("编号要是数字"));
    let output = run_global(&config, &state, &cwd, &["remind", "25:00", "x"]);
    assert_eq!(output.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&output.stderr).contains("24 小时制"));
    let output = run_global(&config, &state, &cwd, &["remind", "17:00"]);
    assert_eq!(output.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&output.stderr).contains("内容不能为空"));

    // Service status reflects fresh / stale / future / corrupt heartbeat files.
    let beat = state.join("notee/remind-daemon.json");
    let now = notee_core::now_ms();
    write(
        &beat,
        &serde_json::to_string(&serde_json::json!({
            "version": 1, "pid": 1, "heartbeat_ms": now
        }))
        .unwrap(),
    );
    let output = run_global(&config, &state, &cwd, &["remind"]);
    assert!(String::from_utf8_lossy(&output.stdout).contains("提醒服务：运行中"));
    write(
        &beat,
        &serde_json::to_string(&serde_json::json!({
            "version": 1, "pid": 1, "heartbeat_ms": now.saturating_sub(300_000)
        }))
        .unwrap(),
    );
    let output = run_global(&config, &state, &cwd, &["remind"]);
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("最后心跳"), "stdout: {stdout}");
    write(
        &beat,
        &serde_json::to_string(&serde_json::json!({
            "version": 1, "pid": 1, "heartbeat_ms": now + 86_400_000
        }))
        .unwrap(),
    );
    let output = run_global(&config, &state, &cwd, &["remind"]);
    assert!(String::from_utf8_lossy(&output.stdout).contains("心跳时间在未来"));
    write(&beat, "{broken");
    let output = run_global(&config, &state, &cwd, &["remind"]);
    assert!(String::from_utf8_lossy(&output.stdout).contains("未运行"));

    // `--json` is still recognized after positional values.
    let output = run_global(
        &config,
        &state,
        &cwd,
        &["remind", "19:00", "晚上跑步", "--json"],
    );
    assert_eq!(
        output.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let json: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(json["action"], "add");
    assert_eq!(json["reminder"]["text"], "晚上跑步");
    assert_eq!(json["reminder"]["time"], "19:00");

    // A corrupt reminders file fails cleanly instead of silently dropping data.
    write(&state.join("notee/reminders.json"), "{broken");
    let output = run_global(&config, &state, &cwd, &["remind"]);
    assert_eq!(output.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&output.stderr).contains("提醒文件损坏"));
}

#[cfg(unix)]
#[test]
fn cli_remind_daemon_notifies_catches_up_and_does_not_repeat() {
    use std::os::unix::fs::PermissionsExt;
    use std::process::Stdio;
    use std::time::{Duration, Instant};

    let dir = tempdir().unwrap();
    let base = fs::canonicalize(dir.path()).unwrap();
    let config = base.join("config");
    let state = base.join("state");
    let cwd = base.join("cwd");
    fs::create_dir_all(&cwd).unwrap();
    let bin_dir = base.join("bin");
    fs::create_dir_all(&bin_dir).unwrap();
    let standalone = without_installed_icon(&bin_dir);
    let fake = bin_dir.join("notify-send");
    fs::write(
        &fake,
        "#!/bin/sh\nprintf '%s\\n' \"$@\" >> \"$NOTEE_TEST_NOTIFY_LOG\"\n",
    )
    .unwrap();
    fs::set_permissions(&fake, fs::Permissions::from_mode(0o755)).unwrap();
    let log = base.join("notify.log");
    let path = format!(
        "{}:{}",
        bin_dir.display(),
        std::env::var("PATH").unwrap_or_default()
    );

    let now = notee_core::now_ms();
    let missed = now.saturating_sub(2 * 60_000);
    let local = notee_core::local_time((missed / 1000) as i64);
    let time = format!("{:02}:{:02}", local.hour, local.minute);
    let date = format!("{:04}-{:02}-{:02}", local.year, local.month, local.day);
    let reminders_path = state.join("notee/reminders.json");
    let store = serde_json::json!({
        "version": 1,
        "next_id": 3,
        "reminders": [
            {
                "id": 1,
                "text": "去看电路实验",
                "kind": "once",
                "time": time,
                "date": date,
                "created_ms": now.saturating_sub(600_000),
                "last_fired_minute": null,
            },
            {
                "id": 2,
                "text": "吃药",
                "kind": "daily",
                "time": time,
                "date": null,
                "created_ms": now.saturating_sub(86_400_000),
                "last_fired_minute": null,
            },
        ],
    });
    write(&reminders_path, &serde_json::to_string(&store).unwrap());

    let spawn_daemon = |json: bool| {
        let mut command = Command::new(&standalone);
        command.args(["--lang", "zh-CN"]);
        if json {
            command.arg("--json");
        }
        command
            .arg("daemon")
            .current_dir(&cwd)
            .env("PATH", &path)
            .env("XDG_CONFIG_HOME", &config)
            .env("XDG_STATE_HOME", &state)
            .env_remove("NOTEE_ROOT")
            .env("NOTEE_TEST_NOTIFY_LOG", &log)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap()
    };

    let deadline = Instant::now() + Duration::from_secs(6);
    let mut child = spawn_daemon(false);
    let mut ready = false;
    while Instant::now() < deadline {
        let store_now: Option<Value> = fs::read_to_string(&reminders_path)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok());
        let log_ready = fs::read_to_string(&log)
            .map(|text| text.contains("去看电路实验") && text.contains("吃药"))
            .unwrap_or(false);
        let heartbeat_ready = state.join("notee/remind-daemon.json").exists();
        if log_ready
            && heartbeat_ready
            && store_now
                .as_ref()
                .and_then(|value| value["reminders"].as_array())
                .is_some_and(|list| list.len() == 1 && list[0]["id"] == 2)
        {
            ready = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    if ready {
        // Let the daemon flush its event lines after saving the updated store.
        std::thread::sleep(Duration::from_millis(150));
    }
    let _ = child.kill();
    let output = child.wait_with_output().unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        ready,
        "daemon did not deliver reminders\nstdout: {stdout}\nstderr: {stderr}"
    );
    assert!(stdout.contains("remind #1"), "stdout: {stdout}");
    assert!(stdout.contains("remind #2"), "stdout: {stdout}");
    assert!(stdout.contains("补发 "), "stdout: {stdout}");
    assert!(stdout.contains("分钟]"), "stdout: {stdout}");

    let logged = fs::read_to_string(&log).unwrap();
    let lines: Vec<&str> = logged.lines().collect();
    assert!(
        lines.contains(&"去看电路实验") && lines.contains(&"吃药"),
        "notify log: {logged}"
    );
    assert!(
        lines.contains(&format!("补发 · 定时提醒 · 每天 {time}").as_str()),
        "notify log: {logged}"
    );
    assert!(
        lines.contains(&format!("补发 · 定时提醒 · 今天 {time}").as_str())
            || lines.contains(&format!("补发 · 定时提醒 · 昨天 {time}").as_str()),
        "notify log: {logged}"
    );
    assert!(lines.contains(&"--app-name=NoteE"));
    assert!(lines.contains(&"--icon=dialog-information"));

    let after: Value = serde_json::from_str(&fs::read_to_string(&reminders_path).unwrap()).unwrap();
    let remaining = after["reminders"].as_array().unwrap();
    assert_eq!(remaining.len(), 1);
    assert_eq!(remaining[0]["id"], 2);
    assert!(remaining[0]["last_fired_minute"].is_i64());

    // The list command sees the daemon heartbeat, remaining reminder and last run.
    let output = run_global(&config, &state, &cwd, &["remind"]);
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("提醒服务：运行中"), "stdout: {stdout}");
    assert!(stdout.contains("#2  每天"), "stdout: {stdout}");
    assert!(stdout.contains("上次 "), "stdout: {stdout}");
    assert!(!stdout.contains("去看电路实验"), "stdout: {stdout}");

    // Restarting the daemon in the same minute must not fire the daily reminder again.
    let log_before = fs::read_to_string(&log).unwrap();
    let mut child = spawn_daemon(false);
    let deadline = Instant::now() + Duration::from_secs(3);
    let mut beaten = false;
    while Instant::now() < deadline {
        let beat: Option<Value> = fs::read_to_string(state.join("notee/remind-daemon.json"))
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok());
        if beat
            .and_then(|beat| beat["heartbeat_ms"].as_u64())
            .is_some_and(|ms| ms >= now)
        {
            beaten = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    std::thread::sleep(Duration::from_millis(300));
    let _ = child.kill();
    let _ = child.wait_with_output().unwrap();
    assert!(beaten, "daemon did not write remind heartbeat");
    assert_eq!(
        fs::read_to_string(&log).unwrap(),
        log_before,
        "daily reminder fired twice in the same minute"
    );

    // JSON mode emits a structured remind event when another reminder is due.
    let mut store: Value = store;
    store["reminders"] = serde_json::json!([
        {
            "id": 3,
            "text": "交作业",
            "kind": "daily",
            "time": time,
            "date": null,
            "created_ms": now.saturating_sub(86_400_000),
            "last_fired_minute": null,
        }
    ]);
    write(&reminders_path, &serde_json::to_string(&store).unwrap());
    let mut child = spawn_daemon(true);
    let deadline = Instant::now() + Duration::from_secs(6);
    let mut event = false;
    while Instant::now() < deadline {
        let fired = fs::read_to_string(&reminders_path)
            .ok()
            .and_then(|text| serde_json::from_str::<Value>(&text).ok())
            .and_then(|store| {
                store["reminders"]
                    .as_array()
                    .and_then(|list| list.first().cloned())
            })
            .is_some_and(|entry| entry["last_fired_minute"].is_i64());
        if fired {
            event = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    if event {
        std::thread::sleep(Duration::from_millis(150));
    }
    let _ = child.kill();
    let output = child.wait_with_output().unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        event,
        "json daemon did not consume reminder\nstdout: {stdout}"
    );
    let remind_event = stdout
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .find(|value| value["event"] == "remind")
        .unwrap_or_else(|| panic!("missing remind event in JSON output:\n{stdout}"));
    assert_eq!(remind_event["id"], 3);
    assert_eq!(remind_event["text"], "交作业");
    assert_eq!(remind_event["kind"], "daily");
    let late = remind_event["late_minutes"].as_u64().unwrap();
    assert!((2..=3).contains(&late), "late_minutes: {late}");
    assert_eq!(remind_event["notified"], true);
    assert!(remind_event["schedule"].as_str().unwrap().contains(&time));
}

#[cfg(unix)]
#[test]
fn cli_remind_daemon_retries_failed_notifications_and_survives_bad_registry() {
    use std::os::unix::fs::PermissionsExt;
    use std::process::Stdio;
    use std::time::{Duration, Instant};

    let dir = tempdir().unwrap();
    let base = fs::canonicalize(dir.path()).unwrap();
    let config = base.join("config");
    let state = base.join("state");
    let cwd = base.join("cwd");
    fs::create_dir_all(&cwd).unwrap();
    // A corrupt workspace registry must not stop standalone reminders.
    write(&config.join("notee/config.json"), "{broken");
    write(&config.join("notee/settings.toml"), "[tui]\neditor = []");
    let bin_dir = base.join("bin");
    fs::create_dir_all(&bin_dir).unwrap();
    let fake = bin_dir.join("notify-send");
    let write_notify = |exit_code: i32| {
        fs::write(
            &fake,
            format!(
                "#!/bin/sh\nprintf '%s\\n' \"$@\" >> \"$NOTEE_TEST_NOTIFY_LOG\"\nexit {exit_code}\n"
            ),
        )
        .unwrap();
        fs::set_permissions(&fake, fs::Permissions::from_mode(0o755)).unwrap();
    };
    write_notify(1);
    let log = base.join("notify.log");
    let path = format!(
        "{}:{}",
        bin_dir.display(),
        std::env::var("PATH").unwrap_or_default()
    );

    let now = notee_core::now_ms();
    let missed = now.saturating_sub(2 * 60_000);
    let local = notee_core::local_time((missed / 1000) as i64);
    let time = format!("{:02}:{:02}", local.hour, local.minute);
    let date = format!("{:04}-{:02}-{:02}", local.year, local.month, local.day);
    let reminders_path = state.join("notee/reminders.json");
    let store = serde_json::json!({
        "version": 1,
        "next_id": 2,
        "reminders": [{
            "id": 1,
            "text": "去看电路实验",
            "kind": "once",
            "time": time,
            "date": date,
            "created_ms": now.saturating_sub(600_000),
            "last_fired_minute": null,
        }],
    });
    write(&reminders_path, &serde_json::to_string(&store).unwrap());

    let spawn = || {
        Command::new(env!("CARGO_BIN_EXE_notee"))
            .args(["--lang", "zh-CN"])
            .args(["--json", "daemon"])
            .current_dir(&cwd)
            .env("PATH", &path)
            .env("XDG_CONFIG_HOME", &config)
            .env("XDG_STATE_HOME", &state)
            .env_remove("NOTEE_ROOT")
            .env("NOTEE_TEST_NOTIFY_LOG", &log)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap()
    };
    let read_store = || -> Option<Value> {
        fs::read_to_string(&reminders_path)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
    };
    let event_with = |stdout: &str, notified: bool| -> bool {
        stdout
            .lines()
            .filter_map(|line| serde_json::from_str::<Value>(line).ok())
            .any(|value| value["event"] == "remind" && value["notified"] == notified)
    };

    // First tick fails to notify: the one-shot reminder must stay queued.
    let deadline = Instant::now() + Duration::from_secs(6);
    let mut child = spawn();
    let mut attempted = false;
    while Instant::now() < deadline {
        let logged = fs::read_to_string(&log).unwrap_or_default();
        let heartbeats = state.join("notee/remind-daemon.json").exists();
        if logged.contains("去看电路实验")
            && heartbeats
            && read_store().and_then(|store| store["reminders"].as_array().map(|list| list.len()))
                == Some(1)
        {
            attempted = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    if attempted {
        std::thread::sleep(Duration::from_millis(150));
    }
    let _ = child.kill();
    let output = child.wait_with_output().unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        attempted,
        "daemon did not attempt failed notification\nstdout: {stdout}\nstderr: {stderr}"
    );
    assert!(
        event_with(&stdout, false),
        "missing failed remind event:\n{stdout}"
    );
    assert!(
        stderr.contains("读取工作区登记表失败") || stdout.contains("读取工作区登记表失败"),
        "missing registry warning:\nstdout: {stdout}\nstderr: {stderr}"
    );
    assert!(stdout.contains("下一分钟重试"), "stdout: {stdout}");
    assert!(stdout.contains("\"notified\":false"), "stdout: {stdout}");
    assert!(
        read_store().and_then(|store| store["reminders"].as_array().map(|list| list.len()))
            == Some(1),
        "failed notification consumed the one-shot reminder"
    );

    // Next tick succeeds: the reminder fires and is removed. Clear the log so
    // a retry that happened right at a minute boundary in phase one cannot
    // affect this phase's count.
    write(&log, "");
    write_notify(0);
    let deadline = Instant::now() + Duration::from_secs(6);
    let mut child = spawn();
    let mut delivered = false;
    while Instant::now() < deadline {
        if read_store().and_then(|store| store["reminders"].as_array().map(|list| list.is_empty()))
            == Some(true)
        {
            delivered = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    if delivered {
        std::thread::sleep(Duration::from_millis(150));
    }
    let _ = child.kill();
    let output = child.wait_with_output().unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        delivered,
        "daemon did not deliver after notify-send recovered\nstdout: {stdout}"
    );
    assert!(
        event_with(&stdout, true),
        "missing delivered remind event:\n{stdout}"
    );
    assert!(
        !stdout.contains("\"notified\":false"),
        "unexpected failed event:\n{stdout}"
    );
    let logged = fs::read_to_string(&log).unwrap();
    assert_eq!(
        logged.matches("去看电路实验").count(),
        1,
        "notify log: {logged}"
    );
}
