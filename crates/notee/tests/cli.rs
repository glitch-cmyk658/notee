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

fn run_global(config: &Path, state: &Path, cwd: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_notee"))
        .args(args)
        .current_dir(cwd)
        .env("XDG_CONFIG_HOME", config)
        .env("XDG_STATE_HOME", state)
        .env_remove("NOTEE_ROOT")
        .output()
        .unwrap()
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
fn cli_commands_run_outside_vault_with_all_and_last_scopes() {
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

    // --last picks the most recently used workspace and keeps single shape.
    let output = run_global(&config, &state, &cwd, &["--json", "triggers", "--last"]);
    assert_eq!(output.status.code(), Some(0));
    let json: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(json["root"], b.display().to_string());
    let triggers = json["triggers"].as_array().unwrap();
    assert_eq!(triggers.len(), 1);
    assert_eq!(triggers[0]["title"], "Beta");
    assert!(triggers[0].get("root").is_none());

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

    let output = run_global(
        &config,
        &state,
        &cwd,
        &[
            "--json",
            "--root",
            a.to_str().unwrap(),
            "triggers",
            "--last",
        ],
    );
    assert_eq!(output.status.code(), Some(1));
    let error: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(error["ok"], false);
    assert!(error["error"]["message"]
        .as_str()
        .unwrap()
        .contains("--root"));

    let output = run_global(&config, &state, &cwd, &["triggers"]);
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("Alpha"), "stdout: {stdout}");
    assert!(stdout.contains("Beta"), "stdout: {stdout}");
    assert!(
        stdout.contains(&a.display().to_string()),
        "stdout: {stdout}"
    );

    // History aggregates and labels each workspace; --last / --root narrow it.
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
        &["--json", "history", "--last", "--limit", "5"],
    );
    let json: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(json["root"], b.display().to_string());
    assert_eq!(json["entries"].as_array().unwrap().len(), 1);
    assert_eq!(json["entries"][0]["note"], "b.md");
    assert!(json["entries"][0].get("root").is_none());

    // Links aggregates per workspace and keeps the single shape with --last.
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
    let output = run_global(&config, &state, &cwd, &["--json", "links", "--last"]);
    let json: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(json["root"], b.display().to_string());
    assert!(json["notes"].is_array());
    assert!(json["stats"].is_object());

    // Workspace listing / last / add / remove.
    let output = run_global(&config, &state, &cwd, &["workspace"]);
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(
        String::from_utf8_lossy(&output.stdout)
            .lines()
            .collect::<Vec<_>>(),
        vec![b.display().to_string(), a.display().to_string()]
    );
    let output = run_global(&config, &state, &cwd, &["workspace", "--last"]);
    assert_eq!(
        String::from_utf8_lossy(&output.stdout).trim(),
        b.display().to_string()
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
    let output = run_global(&empty_config, &empty_state, &cwd, &["workspace", "--last"]);
    assert_eq!(output.status.code(), Some(1));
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

    let output = run_notee(root, &["--json", "daemon", "--once"]);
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

    let output = run_notee(root, &["daemon", "--once"]);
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
            .contains("version 99"),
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
            .contains("version 2"),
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
            .contains("version 99"),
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
