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

fn run_atnote(root: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_atnote"))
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

    let output = run_atnote(
        root,
        &[
            "--json",
            "run",
            note.to_str().unwrap(),
            "--input",
            "who=atnote",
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
    assert_eq!(json["stdout"], "hello atnote\n");
    assert_eq!(json["exit_code"], 0);
    assert_eq!(json["blocks"], 1);
    assert_eq!(json["inputs"]["who"], "atnote");
    assert!(json["state_path"]
        .as_str()
        .unwrap()
        .ends_with(".state/note.md.json"));

    let output = run_atnote(root, &["check", note.to_str().unwrap()]);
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

    let output = run_atnote(root, &["check", note.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("SyntaxError"), "stderr: {stderr}");
    assert!(stderr.contains("atnote: python compile check failed"));

    let output = run_atnote(root, &["--json", "check", note.to_str().unwrap()]);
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

    let output = run_atnote(root, &["run", note.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(String::from_utf8_lossy(&output.stdout), "out\n");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("RuntimeError: nope"));
    assert!(stderr.contains("atnote: python exited with status 1"));

    let output = run_atnote(root, &["--json", "run", note.to_str().unwrap()]);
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

    let output = run_atnote(root, &["--json", "run", note.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(1));
    let json: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(json["ok"], false);
    assert_eq!(json["error"]["kind"], "input");
    assert!(json["error"]["message"].as_str().unwrap().contains("who"));
}
