mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{Duration, Instant, UNIX_EPOCH};

use serde_json::Value;
use tempfile::tempdir;

fn cli(root: &Path) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_notee"));
    cmd.current_dir(root)
        .env("LC_ALL", "C")
        .env("XDG_CONFIG_HOME", root.join(".config"))
        .args(["--root", "."]);
    cmd
}

fn run(root: &Path, args: &[&str]) -> Output {
    let result = cli(root).args(args).output().unwrap();
    assert!(result.status.success(), "{result:?}");
    result
}

fn preview(root: &Path, args: &[&str]) -> Value {
    let mut cmd = vec!["--json", "preview", "report.md"];
    cmd.extend(args);
    let data: Value = serde_json::from_slice(&run(root, &cmd).stdout).unwrap();
    data["preview"].clone()
}

fn cache(root: &Path) -> PathBuf {
    fs::read_dir(root.join(".state/rendered/v1"))
        .unwrap()
        .map(|item| item.unwrap().path())
        .find(|p| p.extension().unwrap() == "cache")
        .unwrap()
}

#[test]
fn verifies_merged_inputs_source_python_and_root_without_recording_private_inputs() {
    let dir = tempdir().unwrap();
    let root = dir.path().join("vault");
    fs::create_dir(&root).unwrap();
    let note = root.join("report.md");
    let source = "@input value=\"default\"\n@py\nprint(len(value))\n@end\n";
    fs::write(&note, source).unwrap();
    run(
        &root,
        &["run", "report.md", "--input", "value=private-value"],
    );
    let raw = fs::read_to_string(cache(&root)).unwrap();
    assert!(!raw.contains("private-value") && !raw.contains("default"));
    assert_eq!(preview(&root, &[])["status"], "stale");
    let args = ["--input", "value=private-value"];
    assert_eq!(preview(&root, &args)["status"], "matched");
    run(&root, &["run", "report.md"]);
    assert_eq!(
        preview(&root, &["--input", "value=default"])["status"],
        "matched"
    );
    assert_eq!(
        preview(&root, &["--python", "not-installed"])["status"],
        "stale"
    );
    fs::write(&note, source.replace("=\"default\"", "")).unwrap();
    assert_eq!(preview(&root, &[])["status"], "stale");
    run(&root, &["run", "report.md", "--input", "value=other"]);
    assert_eq!(preview(&root, &[])["status"], "unverified");
    let moved = dir.path().join("moved");
    fs::rename(&root, &moved).unwrap();
    let result = preview(&moved, &["--input", "value=other"]);
    assert_eq!(result["status"], "stale");
    assert!(result["message"].as_str().unwrap().contains("Path"));
}

#[test]
fn queries_compare_actual_order_members_and_text_and_never_repair_the_index() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let note = root.join("report.md");
    let member = "@property tag=\"x\"\nprivate body\n";
    let touch = |name: &str, seconds| {
        fs::File::open(root.join(name))
            .unwrap()
            .set_modified(UNIX_EPOCH + Duration::from_secs(seconds))
            .unwrap();
    };
    for name in ["a.md", "b.md"] {
        fs::write(root.join(name), member).unwrap();
    }
    let source = "@query rows = tag=\"x\"\n@py\nprint(len(rows))\n@end\n";
    fs::write(&note, source).unwrap();
    touch("a.md", 10);
    touch("b.md", 20);
    run(root, &["run", "report.md"]);
    assert!(!fs::read_to_string(cache(root))
        .unwrap()
        .contains("private body"));
    touch("a.md", 30);
    let result = preview(root, &[]);
    assert_eq!(result["status"], "stale");
    assert!(result["message"].as_str().unwrap().contains("@query rows"));
    fs::write(&note, source.replace("tag=\"x\"", "tag=\"x\" sort=path")).unwrap();
    run(root, &["run", "report.md"]);
    touch("a.md", 10);
    let index = root.join(".state/vault-index.json");
    fs::write(&index, "broken").unwrap();
    assert_eq!(preview(root, &[])["status"], "matched");
    fs::write(root.join("c.md"), member).unwrap();
    assert_eq!(preview(root, &[])["status"], "stale");
    fs::remove_file(root.join("c.md")).unwrap();
    assert_eq!(preview(root, &[])["status"], "matched");
    fs::write(root.join("a.md"), member.replace("body", "edit")).unwrap();
    assert_eq!(preview(root, &[])["status"], "stale");
    fs::write(root.join("a.md"), "@py\n").unwrap();
    assert_eq!(preview(root, &[])["status"], "unverified");
    fs::remove_file(root.join("a.md")).unwrap();
    assert_eq!(preview(root, &[])["status"], "stale");
    assert_eq!(fs::read_to_string(index).unwrap(), "broken");
}

#[test]
fn failures_keep_last_success_and_reading_has_no_side_effects() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let note = root.join("report.md");
    fs::write(
        &note,
        r#"@input mode="ok"
@py
from pathlib import Path
with Path("runs").open("a") as f:
    f.write(".")
if mode == "slow":
    import time
    time.sleep(10)
if mode == "fail":
    raise ValueError("坏" * 8000)
print("\x1b[2J" + "中" * 8000)
@end
"#,
    )
    .unwrap();
    run(root, &["run", "report.md"]);
    let success = preview(root, &[])["last_success"].clone();
    assert_eq!(success["truncated"], true);
    let text = success["stdout"].as_str().unwrap();
    assert!(text.len() <= 16384 && text.ends_with('中'));
    let human =
        String::from_utf8(run(root, &["--lang", "zh-CN", "preview", "report.md"]).stdout).unwrap();
    assert!(human.contains("预览已截断") && !human.contains('\x1b'));
    for (mode, status) in [("fail", "error"), ("slow", "timeout")] {
        let mut cmd = cli(root);
        if mode == "slow" {
            cmd.args(["--timeout", "0.5"]);
        }
        let out = cmd
            .args(["run", "report.md", "--input", &format!("mode={mode}")])
            .output()
            .unwrap();
        assert!(!out.status.success());
        let checked = preview(root, &[]);
        assert_eq!(checked["last_success"], success);
        assert_eq!(checked["status"], "matched");
        assert_eq!(checked["last_attempt"]["status"], status);
        if mode == "fail" {
            assert_eq!(checked["last_attempt"]["truncated"], true);
        }
    }
    assert_eq!(fs::read_to_string(root.join("runs")).unwrap(), "...");
    let path = cache(root);
    let mut bad: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    bad["version"] = 999.into();
    for bytes in [bad.to_string(), "broken".into(), "x".repeat(600_000)] {
        fs::write(&path, &bytes).unwrap();
        assert_eq!(preview(root, &[])["status"], "unavailable");
        assert_eq!(fs::read_to_string(&path).unwrap(), bytes);
    }
    assert_eq!(fs::read_to_string(root.join("runs")).unwrap(), "...");
}

#[test]
fn concurrent_runs_capture_pre_execution_inputs_and_latest_start_wins() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let note = root.join("report.md");
    fs::write(
        &note,
        r#"@input value="new"
@query rows = tag="x"
@py
from pathlib import Path
import time
if value == "old":
    Path("waiting").touch()
    while not Path("release").exists():
        time.sleep(0.01)
print(value, len(rows))
@end
"#,
    )
    .unwrap();
    let slow = || {
        cli(root)
            .args(["--timeout", "8", "run", "report.md", "--input", "value=old"])
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap()
    };
    let wait = || {
        let start = Instant::now();
        while !root.join("waiting").exists() {
            assert!(start.elapsed() < Duration::from_secs(4));
            std::thread::sleep(Duration::from_millis(10));
        }
    };
    let mut old = slow();
    wait();
    assert_eq!(preview(root, &[])["last_attempt"]["status"], "started");
    fs::write(root.join("item.md"), "@property tag=\"x\"").unwrap();
    fs::write(root.join("release"), "").unwrap();
    assert!(old.wait().unwrap().success());
    let checked = preview(root, &["--input", "value=old"]);
    assert_eq!(checked["last_success"]["stdout"], "old 0\n");
    assert_eq!(checked["status"], "stale");
    for path in ["release", "waiting"] {
        fs::remove_file(root.join(path)).unwrap();
    }
    let mut old = slow();
    wait();
    run(root, &["run", "report.md"]);
    fs::write(root.join("release"), "").unwrap();
    assert!(old.wait().unwrap().success());
    let checked = preview(root, &[]);
    assert_eq!(checked["last_success"]["stdout"], "new 1\n");
    assert_eq!(checked["status"], "matched");
}

#[test]
fn scheduled_python_records_preview_but_reminders_and_preflight_errors_do_not() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let note = root.join("report.md");
    fs::write(&note, "@input x\n@py\nprint(x)\n@end\n").unwrap();
    assert!(!cli(root)
        .args(["run", "report.md"])
        .output()
        .unwrap()
        .status
        .success());
    assert!(!root.join(".state/rendered").exists());
    fs::write(
        &note,
        "@trigger cron=\"* * * * *\"\n@py\nprint('scheduled')\n@end\n",
    )
    .unwrap();
    fs::write(
        root.join("reminder.md"),
        "@trigger cron=\"* * * * *\"\n# hi\n",
    )
    .unwrap();
    let result = common::daemon_once(root).output().unwrap();
    assert!(result.status.success(), "{result:?}");
    assert_eq!(preview(root, &[])["last_success"]["origin"], "scheduled");
    assert_eq!(
        fs::read_dir(root.join(".state/rendered/v1"))
            .unwrap()
            .count(),
        2
    );
}

#[cfg(unix)]
#[test]
fn unsafe_preview_directory_is_nonfatal_and_never_written_through() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let outside = tempdir().unwrap();
    fs::create_dir(root.join(".state")).unwrap();
    std::os::unix::fs::symlink(outside.path(), root.join(".state/rendered")).unwrap();
    fs::write(root.join("report.md"), "@py\nprint('ok')\n@end\n").unwrap();
    let out = run(root, &["run", "report.md"]);
    assert_eq!(out.stdout, b"ok\n");
    assert!(String::from_utf8(out.stderr).unwrap().contains("warning"));
    assert_eq!(preview(root, &[])["status"], "unavailable");
    assert_eq!(fs::read_dir(outside.path()).unwrap().count(), 0);
}

#[test]
fn preview_lock_contention_cannot_stall_or_duplicate_the_run() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    fs::write(root.join("report.md"), "@py\nprint(42)\n@end\n").unwrap();
    run(root, &["run", "report.md"]);
    let path = cache(root);
    let previous = fs::read(&path).unwrap();
    let lock = fs::File::open(path.with_extension("lock")).unwrap();
    lock.lock().unwrap();
    let child = cli(root)
        .args(["run", "report.md"])
        .stderr(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let release = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(500));
        drop(lock);
    });
    let out = child.wait_with_output().unwrap();
    release.join().unwrap();
    assert!(out.status.success());
    assert_eq!(out.stdout, b"42\n");
    assert!(String::from_utf8(out.stderr).unwrap().contains("busy"));
    assert_eq!(fs::read(path).unwrap(), previous);
    assert_eq!(
        fs::read_to_string(root.join(".state/history.jsonl"))
            .unwrap()
            .lines()
            .count(),
        2
    );
}

#[test]
fn failed_export_preserves_success_even_for_a_note_named_like_the_cache_folder() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    fs::create_dir(root.join("rendered")).unwrap();
    let source = "@output result.txt\n@py\nprint('good')\n@end\n";
    let note = root.join("rendered/report.md");
    fs::write(&note, source).unwrap();
    run(root, &["run", "rendered/report.md"]);
    fs::remove_file(root.join("rendered/result.txt")).unwrap();
    fs::create_dir(root.join("rendered/result.txt")).unwrap();
    fs::write(&note, source.replace("good", "bad")).unwrap();
    let failed = cli(root)
        .args(["run", "rendered/report.md"])
        .output()
        .unwrap();
    assert!(!failed.status.success());
    assert!(root.join(".state/rendered/report.md.json").is_file());
    let out = run(root, &["--json", "preview", "rendered/report.md"]);
    let result: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(result["preview"]["last_attempt"]["status"], "error");
    assert_eq!(result["preview"]["last_success"]["stdout"], "good\n");
}
