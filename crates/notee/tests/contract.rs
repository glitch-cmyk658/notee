//! Stable JSON contracts consumed by editors and scripts.
//!
//! These tests pin exact top-level and nested key sets for every `--json`
//! command, including both execution-result and pre-execution error shapes.

mod common;

use std::fs;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Output, Stdio};

use serde_json::{json, Map, Value};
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

fn run_notee_with_stdin(root: &Path, args: &[&str], stdin: &str) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_notee"))
        .arg("--root")
        .arg(root)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(stdin.as_bytes())
        .unwrap();
    child.wait_with_output().unwrap()
}

fn parse_json(output: &Output) -> Value {
    let stdout = String::from_utf8_lossy(&output.stdout);
    let mut lines = stdout.lines();
    let first = lines.next().unwrap_or("");
    assert!(
        lines.next().is_none(),
        "--json must emit a single line, got:\n{stdout}"
    );
    serde_json::from_str(first).unwrap_or_else(|error| {
        panic!(
            "invalid JSON ({error}): {first}\nstderr: {}",
            String::from_utf8_lossy(&output.stderr)
        )
    })
}

fn assert_keys(value: &Value, expected: &[&str], context: &str) -> Map<String, Value> {
    let object = value
        .as_object()
        .unwrap_or_else(|| panic!("{context}: expected object, got {value}"));
    let mut actual: Vec<&str> = object.keys().map(String::as_str).collect();
    let mut expected_sorted = expected.to_vec();
    actual.sort_unstable();
    expected_sorted.sort_unstable();
    assert_eq!(actual, expected_sorted, "{context}: key set changed");
    object.clone()
}

fn assert_array_keys(value: &Value, expected: &[&str], context: &str) {
    let array = value
        .as_array()
        .unwrap_or_else(|| panic!("{context}: expected array, got {value}"));
    for (idx, item) in array.iter().enumerate() {
        assert_keys(item, expected, &format!("{context}[{idx}]"));
    }
}

const LINK_NOTE_KEYS: &[&str] = &[
    "path",
    "rel_path",
    "stem",
    "title",
    "collection",
    "properties",
    "headings",
    "preview",
    "links",
    "backlinks",
];
const LINK_KEYS: &[&str] = &[
    "line",
    "start_col",
    "end_col",
    "raw",
    "target",
    "anchor",
    "display",
    "label",
    "status",
    "target_path",
    "matches",
    "heading",
    "heading_line",
    "heading_missing",
];
const HEADING_KEYS: &[&str] = &["line", "text"];
const BACKLINK_KEYS: &[&str] = &["source", "line", "text"];
const STATS_KEYS: &[&str] = &[
    "root",
    "notes",
    "links",
    "resolved",
    "broken",
    "ambiguous",
    "missing_heading",
    "orphans",
    "collections",
    "broken_links",
];
const COLLECTION_KEYS: &[&str] = &[
    "name",
    "notes",
    "links",
    "broken",
    "ambiguous",
    "missing_heading",
];
const BROKEN_LINK_KEYS: &[&str] = &["source", "line", "label", "target", "anchor"];
const ERROR_KEYS: &[&str] = &["kind", "message"];
const RUN_RESULT_KEYS: &[&str] = &[
    "ok",
    "command",
    "note",
    "blocks",
    "stdout",
    "stderr",
    "exit_code",
    "duration_ms",
    "state_path",
    "output_path",
    "output_written",
    "inputs",
    "error",
];
const HISTORY_ENTRY_KEYS: &[&str] = &[
    "version",
    "note",
    "title",
    "trigger",
    "status",
    "ok",
    "blocks",
    "exit_code",
    "timed_out",
    "started_at_ms",
    "duration_ms",
    "inputs",
    "stdout",
    "stderr",
    "output",
    "output_written",
    "error",
];
const TRIGGER_KEYS: &[&str] = &[
    "note",
    "title",
    "trigger",
    "status",
    "next_run_ms",
    "next_run",
    "message",
];
const FIRED_KEYS: &[&str] = &[
    "note",
    "title",
    "trigger",
    "ok",
    "status",
    "exit_code",
    "duration_ms",
    "late_minutes",
    "error",
];

#[test]
fn contract_links_index_overlay_and_errors() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    write(&root.join(".notee"), "");
    let a = root.join("a.md");
    write(
        &a,
        "@property collection=\"学习\" status=\"doing\"\n# Alpha\n## Heading\n[[b]] [[missing]]\n",
    );
    write(&root.join("b.md"), "# Beta\n## B Heading\nbody\n");

    let output = run_notee(root, &["--json", "links"]);
    assert_eq!(
        output.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let json = parse_json(&output);
    let object = assert_keys(
        &json,
        &[
            "ok", "command", "root", "notes", "lookup", "stats", "warnings",
        ],
        "links",
    );
    assert_eq!(object["ok"], true);
    assert_eq!(object["command"], "links");
    assert!(object["root"].is_string());
    assert!(object["warnings"].is_array());

    let notes = object["notes"].as_array().unwrap();
    assert_eq!(notes.len(), 2);
    assert_array_keys(&object["notes"], LINK_NOTE_KEYS, "links.notes");
    for note in notes {
        let note_obj = note.as_object().unwrap();
        assert!(note_obj["path"].is_string());
        assert!(note_obj["rel_path"].is_string());
        assert!(note_obj["stem"].is_string());
        assert!(note_obj["title"].is_string());
        assert!(note_obj["collection"].is_string() || note_obj["collection"].is_null());
        assert!(note_obj["properties"].is_object());
        assert!(note_obj["preview"].is_array());
        for item in note_obj["preview"].as_array().unwrap() {
            assert!(item.is_string());
        }
        for heading in note_obj["headings"].as_array().unwrap() {
            let heading_obj = assert_keys(heading, HEADING_KEYS, "links.notes[].headings[]");
            assert!(heading_obj["line"].is_u64());
            assert!(heading_obj["text"].is_string());
        }
        for link in note_obj["links"].as_array().unwrap() {
            let link_obj = assert_keys(link, LINK_KEYS, "links.notes[].links[]");
            assert!(link_obj["line"].is_u64());
            assert!(link_obj["start_col"].is_u64());
            assert!(link_obj["end_col"].is_u64());
            assert!(link_obj["raw"].is_string());
            assert!(link_obj["target"].is_string());
            assert!(link_obj["label"].is_string());
            assert!(
                matches!(
                    link_obj["status"].as_str(),
                    Some("ok" | "broken" | "ambiguous")
                ),
                "unexpected status: {}",
                link_obj["status"]
            );
            assert!(link_obj["heading_missing"].is_boolean());
            assert!(link_obj["matches"].is_array());
        }
        for backlink in note_obj["backlinks"].as_array().unwrap() {
            let backlink_obj = assert_keys(backlink, BACKLINK_KEYS, "links.notes[].backlinks[]");
            assert!(backlink_obj["source"].is_string());
            assert!(backlink_obj["line"].is_u64());
            assert!(backlink_obj["text"].is_string());
        }
    }

    let lookup = assert_keys(&object["lookup"], &["stems", "titles"], "links.lookup");
    for map_key in ["stems", "titles"] {
        let map = lookup[map_key].as_object().unwrap();
        for (_key, paths) in map {
            let paths = paths.as_array().unwrap();
            assert!(!paths.is_empty());
            for path in paths {
                assert!(path.is_string());
            }
        }
    }

    let stats_obj = assert_keys(&object["stats"], STATS_KEYS, "links.stats");
    for key in [
        "root",
        "notes",
        "links",
        "resolved",
        "broken",
        "ambiguous",
        "missing_heading",
        "orphans",
    ] {
        assert!(!stats_obj[key].is_null(), "stats.{key} must not be null");
    }
    assert_array_keys(
        &object["stats"]["collections"],
        COLLECTION_KEYS,
        "links.stats.collections",
    );
    assert_array_keys(
        &object["stats"]["broken_links"],
        BROKEN_LINK_KEYS,
        "links.stats.broken_links",
    );
    let broken = &object["stats"]["broken_links"][0];
    assert_eq!(broken["line"], 4);
    assert_eq!(broken["label"], "missing");

    // Overlay path: stdin note overrides title/links in memory only.
    let overlay = run_notee_with_stdin(
        root,
        &["--json", "links", "--stdin-note", a.to_str().unwrap()],
        "# Live Title\n[[b]]\n",
    );
    assert_eq!(overlay.status.code(), Some(0));
    let overlay_json = parse_json(&overlay);
    assert_keys(
        &overlay_json,
        &[
            "ok", "command", "root", "notes", "lookup", "stats", "warnings",
        ],
        "links overlay",
    );
    let live = overlay_json["notes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|note| note["rel_path"] == "a.md")
        .unwrap();
    assert_eq!(live["title"], "Live Title");
    assert_eq!(live["collection"], Value::Null);
    assert_eq!(live["properties"], json!({}));
    assert_eq!(live["links"].as_array().unwrap().len(), 1);
    assert_eq!(live["links"][0]["target"], "b");
    assert_eq!(live["links"][0]["status"], "ok");
    assert!(fs::read_to_string(&a)
        .unwrap()
        .starts_with("@property collection=\"学习\""));

    // Disk index is unaffected after the overlay request.
    let disk = parse_json(&run_notee(root, &["--json", "links"]));
    let disk_a = disk["notes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|note| note["rel_path"] == "a.md")
        .unwrap();
    assert_eq!(disk_a["title"], "Alpha");
    assert_eq!(disk_a["links"].as_array().unwrap().len(), 2);

    // Root-relative --stdin-note paths also resolve.
    let relative_overlay = run_notee_with_stdin(
        root,
        &["--json", "links", "--stdin-note", "a.md"],
        "# Relative\n",
    );
    assert_eq!(relative_overlay.status.code(), Some(0));
    let relative_json = parse_json(&relative_overlay);
    let relative_a = relative_json["notes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|note| note["rel_path"] == "a.md")
        .unwrap();
    assert_eq!(relative_a["title"], "Relative");

    // Direct-command error shape (e.g. bad root) is stable too.
    let bad_root = root.join("no-such-dir");
    let error_output = Command::new(env!("CARGO_BIN_EXE_notee"))
        .arg("--root")
        .arg(&bad_root)
        .args(["--json", "links"])
        .output()
        .unwrap();
    assert_eq!(error_output.status.code(), Some(1));
    let error_json = parse_json(&error_output);
    let error_obj = assert_keys(&error_json, &["ok", "command", "error"], "links error");
    assert_eq!(error_obj["ok"], false);
    assert_eq!(error_obj["command"], "links");
    assert_keys(&error_obj["error"], ERROR_KEYS, "links error.error");
    assert!(error_obj["error"]["kind"].is_string());
    assert!(error_obj["error"]["message"].is_string());
}

const INSPECT_KEYS: &[&str] = &[
    "ok",
    "command",
    "note",
    "title",
    "blocks",
    "collection",
    "tags",
    "properties",
    "inputs",
    "queries",
    "triggers",
    "output",
];

#[test]
fn contract_inspect_run_check_and_error_shapes() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    write(&root.join(".notee"), "");
    let note = root.join("note.md");
    write(
        &note,
        "# Contract\n@property collection=\"测试\" tag=\"t\" status=\"doing\"\n@input who\n@input date=\"2026-12-23\"\n@query work = collection=\"测试\" status=\"doing\" sort=title\n@trigger every day 08:00\n@output out/report.md\n@py\nprint(f\"hello {who}\")\n@end\n",
    );

    let output = run_notee(root, &["--json", "inspect", note.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(0));
    let inspect = parse_json(&output);
    let inspect_obj = assert_keys(&inspect, INSPECT_KEYS, "inspect");
    assert_eq!(inspect_obj["ok"], true);
    assert_eq!(inspect_obj["command"], "inspect");
    assert!(inspect_obj["collection"].is_string());
    assert!(inspect_obj["tags"].is_array());
    assert_eq!(inspect_obj["properties"], json!({"status": "doing"}));
    assert_array_keys(
        &inspect_obj["inputs"],
        &["name", "required", "default", "line"],
        "inspect.inputs",
    );
    assert_array_keys(
        &inspect_obj["queries"],
        &["var", "collections", "tags", "properties", "sort", "line"],
        "inspect.queries",
    );
    assert_array_keys(
        &inspect_obj["queries"][0]["properties"],
        &["key", "op", "values"],
        "inspect.queries[].properties",
    );
    assert_eq!(inspect_obj["queries"][0]["properties"][0]["key"], "status");
    assert_eq!(inspect_obj["queries"][0]["properties"][0]["op"], "=");
    assert_eq!(
        inspect_obj["queries"][0]["properties"][0]["values"],
        json!(["doing"])
    );
    assert!(inspect_obj["triggers"].is_array());
    assert!(inspect_obj["output"].is_string());

    let output = run_notee(
        root,
        &[
            "--json",
            "run",
            note.to_str().unwrap(),
            "--input",
            "who=world",
        ],
    );
    assert_eq!(output.status.code(), Some(0));
    let run = parse_json(&output);
    let run_obj = assert_keys(&run, RUN_RESULT_KEYS, "run");
    assert_eq!(run_obj["ok"], true);
    assert_eq!(run_obj["command"], "run");
    assert_eq!(run_obj["stdout"], "hello world\n");
    assert_eq!(run_obj["exit_code"], 0);
    assert!(run_obj["duration_ms"].is_u64());
    assert!(run_obj["state_path"].is_string());
    assert!(run_obj["output_path"]
        .as_str()
        .unwrap()
        .ends_with("out/report.md"));
    assert_eq!(run_obj["output_written"], true);
    assert_eq!(run_obj["inputs"]["who"], "world");
    assert_eq!(run_obj["inputs"]["date"], "2026-12-23");
    assert!(run_obj["error"].is_null());

    let output = run_notee(root, &["--json", "check", note.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(0));
    let check = parse_json(&output);
    let check_obj = assert_keys(&check, RUN_RESULT_KEYS, "check");
    assert_eq!(check_obj["ok"], true);
    assert_eq!(check_obj["command"], "check");
    assert!(check_obj["state_path"].is_null());
    assert!(check_obj["inputs"].is_null());

    // Execution-stage failure: same result keys, `error` is a string.
    let bad = root.join("bad.md");
    write(&bad, "# Bad\n@py\nprint(\n@end\n");
    let output = run_notee(root, &["--json", "run", bad.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(1));
    let failed = parse_json(&output);
    let failed_obj = assert_keys(&failed, RUN_RESULT_KEYS, "run failure");
    assert_eq!(failed_obj["ok"], false);
    assert_eq!(failed_obj["command"], "run");
    assert!(failed_obj["error"].is_string());
    assert_eq!(failed_obj["exit_code"], 1);

    let output = run_notee(root, &["--json", "check", bad.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(1));
    let failed_check = parse_json(&output);
    let failed_check_obj = assert_keys(&failed_check, RUN_RESULT_KEYS, "check failure");
    assert_eq!(failed_check_obj["ok"], false);
    assert!(failed_check_obj["error"].is_string());
    assert!(failed_check_obj["stderr"]
        .as_str()
        .unwrap()
        .contains("SyntaxError"));

    // Pre-execution errors: `ok`/`command`/object-shaped `error`.
    let missing_input = root.join("missing.md");
    write(
        &missing_input,
        "@input required\n@py\nprint(required)\n@end\n",
    );
    let output = run_notee(root, &["--json", "run", missing_input.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(1));
    let missing = parse_json(&output);
    let missing_obj = assert_keys(&missing, &["ok", "command", "error"], "run missing input");
    assert_eq!(missing_obj["ok"], false);
    assert_eq!(missing_obj["command"], "run");
    assert_keys(&missing_obj["error"], ERROR_KEYS, "run missing input error");
    assert_eq!(missing_obj["error"]["kind"], "input");

    let parse_bad = root.join("parse-bad.md");
    write(&parse_bad, "# Parse bad\n@unknown directive\n");
    let output = run_notee(root, &["--json", "inspect", parse_bad.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(1));
    let parse_error = parse_json(&output);
    let parse_obj = assert_keys(
        &parse_error,
        &["ok", "command", "error"],
        "inspect parse error",
    );
    assert_eq!(parse_obj["ok"], false);
    assert_eq!(parse_obj["command"], "inspect");
    assert_keys(&parse_obj["error"], ERROR_KEYS, "inspect parse error.error");
    assert_eq!(parse_obj["error"]["kind"], "parse");
}

#[test]
fn contract_history_triggers_and_daemon() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    write(&root.join(".notee"), "");
    write(
        &root.join("minutely.md"),
        "# Minutely\n@input who=\"world\"\n@trigger cron=\"* * * * *\"\n@py\nprint(f\"hi {who}\")\n@end\n",
    );

    let output = run_notee(root, &["--json", "triggers"]);
    assert_eq!(output.status.code(), Some(0));
    let triggers = parse_json(&output);
    let triggers_obj = assert_keys(
        &triggers,
        &["ok", "command", "root", "daemon", "triggers", "warnings"],
        "triggers",
    );
    assert_eq!(triggers_obj["ok"], true);
    assert_eq!(triggers_obj["command"], "triggers");
    assert_array_keys(&triggers_obj["triggers"], TRIGGER_KEYS, "triggers.triggers");
    assert_keys(
        &triggers_obj["daemon"],
        &["alive", "heartbeat_ms", "roots", "watching"],
        "triggers.daemon",
    );
    for warning in triggers_obj["warnings"].as_array().unwrap() {
        assert!(warning.is_string());
    }

    let output = common::daemon_once(root).arg("--json").output().unwrap();
    assert_eq!(output.status.code(), Some(0));
    let daemon = parse_json(&output);
    let daemon_obj = assert_keys(
        &daemon,
        &["ok", "command", "once", "root", "fired", "warnings"],
        "daemon --once",
    );
    assert_eq!(daemon_obj["ok"], true);
    assert_eq!(daemon_obj["command"], "daemon");
    assert_eq!(daemon_obj["once"], true);
    assert_array_keys(&daemon_obj["fired"], FIRED_KEYS, "daemon.fired");
    assert_eq!(daemon_obj["fired"].as_array().unwrap().len(), 1);
    assert_eq!(daemon_obj["fired"][0]["status"], "ok");

    let output = run_notee(root, &["--json", "history", "--limit", "5"]);
    assert_eq!(output.status.code(), Some(0));
    let history = parse_json(&output);
    let history_obj = assert_keys(&history, &["ok", "command", "root", "entries"], "history");
    assert_eq!(history_obj["ok"], true);
    assert_eq!(history_obj["command"], "history");
    assert_array_keys(
        &history_obj["entries"],
        HISTORY_ENTRY_KEYS,
        "history.entries",
    );
    assert_eq!(history_obj["entries"].as_array().unwrap().len(), 1);
    assert_eq!(history_obj["entries"][0]["trigger"], "cron=\"* * * * *\"");

    // Same direct-command error shape for history/triggers.
    for command in ["history", "triggers"] {
        let bad_root = root.join("missing-root");
        let error_output = Command::new(env!("CARGO_BIN_EXE_notee"))
            .arg("--root")
            .arg(&bad_root)
            .args(["--json", command])
            .output()
            .unwrap();
        assert_eq!(error_output.status.code(), Some(1), "{command}");
        let error_json = parse_json(&error_output);
        let error_obj = assert_keys(
            &error_json,
            &["ok", "command", "error"],
            &format!("{command} error"),
        );
        assert_eq!(error_obj["ok"], false);
        assert_eq!(error_obj["command"], command);
        assert_keys(
            &error_obj["error"],
            ERROR_KEYS,
            &format!("{command} error.error"),
        );
    }
}

#[cfg(unix)]
#[test]
fn contract_global_multi_workspace_shapes() {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempdir().unwrap();
    let base = fs::canonicalize(dir.path()).unwrap();
    let config = base.join("config");
    let state = base.join("state");
    let a = base.join("a");
    let b = base.join("b");
    write(&a.join(".notee"), "");
    write(&a.join("tick.md"), "# Tick\n@trigger cron=\"* * * * *\"\n");
    write(&b.join(".notee"), "");
    write(&b.join("note.md"), "# Note\nbody\n");
    write(
        &config.join("notee/config.json"),
        &serde_json::to_string(&serde_json::json!({"workspaces": [a, b]})).unwrap(),
    );
    write(
        &state.join("notee/state.json"),
        &serde_json::to_string(&serde_json::json!({"vaults": [
            {"path": a, "last_opened_ms": 100},
            {"path": b, "last_opened_ms": 200},
        ]}))
        .unwrap(),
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
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_notee"))
            .args(args)
            .current_dir(&base)
            .env("PATH", &path)
            .env("XDG_CONFIG_HOME", &config)
            .env("XDG_STATE_HOME", &state)
            .env_remove("NOTEE_ROOT")
            .output()
            .unwrap()
    };

    let workspace = parse_json(&run(&["--json", "workspace"]));
    let workspace_obj = assert_keys(&workspace, &["ok", "command", "workspaces"], "workspace");
    assert_array_keys(
        &workspace_obj["workspaces"],
        &[
            "path",
            "last_opened_ms",
            "notes",
            "collections",
            "last_collection",
            "valid",
        ],
        "workspace.workspaces",
    );
    assert_eq!(
        workspace_obj["workspaces"][0]["path"],
        b.display().to_string()
    );

    let triggers = parse_json(&run(&["--json", "triggers"]));
    let triggers_obj = assert_keys(
        &triggers,
        &["ok", "command", "roots", "daemon", "triggers", "warnings"],
        "triggers multi",
    );
    let mut trigger_keys = TRIGGER_KEYS.to_vec();
    trigger_keys.push("root");
    assert_array_keys(
        &triggers_obj["triggers"],
        &trigger_keys,
        "triggers multi.items",
    );

    assert_keys(
        &triggers_obj["daemon"],
        &["alive", "heartbeat_ms", "roots", "watching"],
        "triggers multi.daemon",
    );

    let daemon = parse_json(&run(&["--json", "daemon", "--once"]));
    let daemon_obj = assert_keys(
        &daemon,
        &["ok", "command", "once", "roots", "fired", "warnings"],
        "daemon multi",
    );
    let mut fired_keys = FIRED_KEYS.to_vec();
    fired_keys.push("root");
    assert_array_keys(&daemon_obj["fired"], &fired_keys, "daemon multi.fired");
    assert_eq!(daemon_obj["fired"].as_array().unwrap().len(), 1);

    let history = parse_json(&run(&["--json", "history"]));
    let history_obj = assert_keys(
        &history,
        &["ok", "command", "roots", "entries", "warnings"],
        "history multi",
    );
    let mut entry_keys = HISTORY_ENTRY_KEYS.to_vec();
    entry_keys.push("root");
    assert_array_keys(
        &history_obj["entries"],
        &entry_keys,
        "history multi.entries",
    );
    assert_eq!(history_obj["entries"].as_array().unwrap().len(), 1);

    let links = parse_json(&run(&["--json", "links"]));
    let links_obj = assert_keys(
        &links,
        &["ok", "command", "roots", "workspaces", "warnings"],
        "links multi",
    );
    assert_array_keys(
        &links_obj["workspaces"],
        &["root", "notes", "lookup", "stats", "warnings"],
        "links multi.workspaces",
    );
    for workspace in links_obj["workspaces"].as_array().unwrap() {
        assert_keys(&workspace["stats"], STATS_KEYS, "links multi.stats");
        assert!(workspace["warnings"].is_array());
    }
}

#[test]
fn contract_remind_shapes() {
    let dir = tempdir().unwrap();
    let base = dir.path();
    let config = base.join("config");
    let state = base.join("state");
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_notee"))
            .args(args)
            .current_dir(base)
            .env("XDG_CONFIG_HOME", &config)
            .env("XDG_STATE_HOME", &state)
            .env_remove("NOTEE_ROOT")
            .output()
            .unwrap()
    };
    let reminder_keys = &[
        "id",
        "text",
        "kind",
        "time",
        "date",
        "schedule",
        "created_ms",
        "last_fired_minute",
    ];
    let daemon_keys = &["running", "heartbeat_ms"];

    let add = parse_json(&run(&["--json", "remind", "daily", "08:00", "吃药"]));
    let add_obj = assert_keys(
        &add,
        &["ok", "command", "action", "reminder", "daemon"],
        "remind add",
    );
    assert_eq!(add_obj["ok"], true);
    assert_eq!(add_obj["command"], "remind");
    assert_eq!(add_obj["action"], "add");
    assert_keys(&add_obj["reminder"], reminder_keys, "remind add.reminder");
    assert_keys(&add_obj["daemon"], daemon_keys, "remind add.daemon");

    let list = parse_json(&run(&["--json", "remind"]));
    let list_obj = assert_keys(
        &list,
        &["ok", "command", "action", "daemon", "reminders"],
        "remind list",
    );
    assert_eq!(list_obj["action"], "list");
    assert_keys(&list_obj["daemon"], daemon_keys, "remind list.daemon");
    assert_array_keys(
        &list_obj["reminders"],
        reminder_keys,
        "remind list.reminders",
    );

    let cancel = parse_json(&run(&["--json", "remind", "cancel", "1"]));
    let cancel_obj = assert_keys(
        &cancel,
        &["ok", "command", "action", "id", "reminder"],
        "remind cancel",
    );
    assert_eq!(cancel_obj["action"], "cancel");
    assert_eq!(cancel_obj["id"], 1);
    assert_keys(
        &cancel_obj["reminder"],
        reminder_keys,
        "remind cancel.reminder",
    );

    let error = parse_json(&run(&["--json", "remind", "cancel", "99"]));
    let error_obj = assert_keys(&error, &["ok", "command", "error"], "remind error");
    assert_eq!(error_obj["ok"], false);
    assert_eq!(error_obj["command"], "remind");
    assert_keys(&error_obj["error"], ERROR_KEYS, "remind error.error");
}

const SEARCH_RESULT_KEYS: &[&str] = &[
    "path",
    "rel_path",
    "title",
    "collection",
    "tags",
    "properties",
    "matches",
];
const SEARCH_MATCH_KEYS: &[&str] = &["line", "text"];

#[test]
fn contract_search_json_shapes() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    write(&root.join(".notee"), "");
    write(
        &root.join("a.md"),
        "# Alpha\n@property collection=\"工作\" tag=\"t\" status=\"doing\"\n项目计划正文\n",
    );
    write(&root.join("b.md"), "# Beta\n项目\n");

    let output = run_notee(root, &["--json", "search", "项目"]);
    assert_eq!(
        output.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let json = parse_json(&output);
    let object = assert_keys(
        &json,
        &[
            "ok", "command", "root", "query", "regex", "results", "warnings",
        ],
        "search",
    );
    assert_eq!(object["ok"], true);
    assert_eq!(object["command"], "search");
    assert_eq!(object["query"], "项目");
    assert_eq!(object["regex"], false);
    assert!(object["root"].is_string());
    assert!(object["warnings"].is_array());
    assert_eq!(object["results"].as_array().unwrap().len(), 2);
    assert_array_keys(&object["results"], SEARCH_RESULT_KEYS, "search.results");
    for result in object["results"].as_array().unwrap() {
        let result_obj = result.as_object().unwrap();
        assert!(result_obj["path"].is_string());
        assert!(result_obj["rel_path"].is_string());
        assert!(result_obj["title"].is_string());
        assert!(result_obj["collection"].is_string() || result_obj["collection"].is_null());
        assert!(result_obj["tags"].is_array());
        assert!(result_obj["properties"].is_object());
        assert_array_keys(
            &result_obj["matches"],
            SEARCH_MATCH_KEYS,
            "search.results[].matches",
        );
    }
    let alpha = object["results"]
        .as_array()
        .unwrap()
        .iter()
        .find(|result| result["rel_path"] == "a.md")
        .unwrap();
    assert_eq!(alpha["properties"], json!({"status": "doing"}));
    assert_eq!(alpha["matches"][0]["line"], 3);
    assert_eq!(alpha["matches"][0]["text"], "项目计划正文");

    let error = parse_json(&run_notee(root, &["--json", "search", "(", "--regex"]));
    let error_obj = assert_keys(&error, &["ok", "command", "error"], "search regex error");
    assert_eq!(error_obj["ok"], false);
    assert_eq!(error_obj["command"], "search");
    assert_keys(&error_obj["error"], ERROR_KEYS, "search regex error.error");
    assert_eq!(error_obj["error"]["kind"], "invalid");
}

fn doctor(home: &Path) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_notee"));
    c.args(["doctor", "--json", "--lang", "zh-CN"])
        .env_remove("NOTEE_ROOT")
        .env("XDG_CONFIG_HOME", home.join("cfg"))
        .env("XDG_STATE_HOME", home.join("state"))
        .env("NOTEE_PY_LSP", "")
        .env("PATH", "");
    c
}

#[test]
fn doctor_warnings_are_read_only_and_nonfatal() {
    let temp = tempdir().unwrap();
    let root = temp.path().join("中文 vault");
    write(&root.join(".notee"), "");
    write(&root.join("task.md"),"# Task\n@input who\n@trigger every day 08:00\n[[missing]] [[task#absent]] [[dup]]\n@py\nraise RuntimeError()\n@end\n");
    write(&root.join("a/dup.md"), "# A");
    write(&root.join("b/dup.md"), "# B");
    write(&root.join("bad.md"), "@input bad-name\n");
    let mut cmd = doctor(temp.path());
    cmd.arg("--root").arg(&root);
    let out = cmd.output().unwrap();
    let d = parse_json(&out);
    assert!(out.status.success(), "{d}");
    assert_keys(
        &d,
        &["command", "ok", "checks", "errors", "warnings"],
        "doctor",
    );
    assert_array_keys(
        &d["checks"],
        &["root", "name", "level", "message"],
        "checks",
    );
    assert_eq!(d["ok"], true);
    assert_eq!(d["errors"], 0);
    let checks = d["checks"].as_array().unwrap();
    let warnings: Vec<_> = checks.iter().filter(|c| c["level"] == "warning").collect();
    assert_eq!(d["warnings"], warnings.len());
    for name in ["trigger", "daemon", "note", "python", "notify-send"] {
        assert!(warnings.iter().any(|c| c["name"] == name), "{d}");
    }
    assert_eq!(
        warnings.iter().filter(|c| c["name"] == "link").count(),
        3,
        "{d}"
    );
    assert!(!root.join(".state").exists());
    let cache = root.join(".state/vault-index.json");
    write(&cache, "broken");
    write(
        &root.join(".state/daemon.json"),
        r#"{"heartbeat_ms":18446744073709551615}"#,
    );
    let d = parse_json(&cmd.output().unwrap());
    assert!(d.to_string().contains("未来"));
    assert!(d["checks"]
        .as_array()
        .unwrap()
        .iter()
        .any(|c| c["name"] == "cache" && c["level"] == "warning"));
    assert_eq!(fs::read_to_string(cache).unwrap(), "broken");
    assert!(!root.join(".state/daemon.lock").exists());
}

#[test]
fn doctor_reports_errors_and_continues_across_workspaces() {
    let home = tempdir().unwrap();
    let a = home.path().join("a");
    let b = home.path().join("b");
    write(&a.join(".notee.toml"), "[execution]\ntimeout_secs = -1");
    write(&b.join("note.md"), "# B");
    let cfg = home.path().join("cfg/notee/config.json");
    write(&cfg, &json!({"workspaces":[a,b]}).to_string());
    let mut cmd = doctor(home.path());
    let out = cmd.output().unwrap();
    let d = parse_json(&out);
    assert_eq!(out.status.code(), Some(1), "{d}");
    assert_eq!(d["errors"], 1);
    assert_eq!(d["ok"], false);
    assert!(d["checks"]
        .as_array()
        .unwrap()
        .iter()
        .any(|c| c["name"] == "vault" && c["root"] == json!(b)));
    assert!(!b.join(".notee").exists());
    write(&cfg, r#"{"version":100}"#);
    let out = cmd.output().unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(parse_json(&out)["errors"], 1);
    assert!(cmd.env("NOTEE_ROOT", &b).output().unwrap().status.success());
    write(&home.path().join("cfg/notee/settings.toml"), "invalid");
    assert_eq!(cmd.output().unwrap().status.code(), Some(1));
    assert!(!home.path().join("state").exists());
}

#[cfg(unix)]
#[test]
fn doctor_json_handles_non_utf8_root() {
    use std::{ffi::OsStr, os::unix::ffi::OsStrExt};
    let home = tempdir().unwrap();
    let root = home.path().join(OsStr::from_bytes(b"vault-\xff"));
    write(&root.join(".notee"), "");
    let out = doctor(home.path())
        .arg("--root")
        .arg(&root)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let d = parse_json(&out);
    assert!(d["checks"]
        .as_array()
        .unwrap()
        .iter()
        .any(|c| c["root"] == root.to_string_lossy().as_ref()));
}

#[cfg(unix)]
#[test]
fn doctor_rejects_special_property_files() {
    use std::os::unix::fs::symlink;
    let home = tempdir().unwrap();
    symlink("/dev/null", home.path().join(".notee-properties.json")).unwrap();
    let out = doctor(home.path())
        .arg("--root")
        .arg(home.path())
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(parse_json(&out).to_string().contains("不是普通文件"));
}

#[test]
fn contract_preview_is_separate_from_run_and_read_only() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let note = root.join("report.md");
    let path = note.to_str().unwrap();
    write(
        &note,
        "@output out/result.txt\n@py\nprint('report')\n@end\n",
    );
    let preview = |args: &[&str]| {
        let mut cmd = vec!["preview", path, "--json"];
        cmd.extend(args);
        let result = run_notee(root, &cmd);
        assert!(result.status.success(), "{result:?}");
        let data = parse_json(&result);
        assert_keys(&data, &["ok", "command", "note", "preview"], "preview");
        assert_eq!(data["command"], "preview");
        assert_eq!(data["ok"], true);
        let p = &data["preview"];
        assert_keys(
            p,
            &[
                "has_queries",
                "last_attempt",
                "last_success",
                "message",
                "status",
            ],
            "preview data",
        );
        p.clone()
    };
    assert_eq!(preview(&[])["status"], "missing");
    assert!(!root.join(".state").exists());
    assert!(!root.join("out").exists());
    assert!(run_notee(root, &["run", path]).status.success());
    fs::remove_dir_all(root.join("out")).unwrap();
    let cached = preview(&["--cached"]);
    assert_eq!(cached["status"], "unverified");
    assert_keys(
        &cached["last_success"],
        &["origin", "started_at_ms", "stdout", "truncated"],
        "preview success",
    );
    assert_keys(
        &cached["last_attempt"],
        &["origin", "started_at_ms", "status", "error", "truncated"],
        "preview attempt",
    );
    assert_eq!(cached["last_success"]["stdout"], "report\n");
    assert_eq!(cached["last_attempt"]["status"], "ok");
    assert_eq!(preview(&[])["status"], "matched");
    assert!(!root.join("out").exists());
    assert_eq!(
        fs::read_to_string(root.join(".state/history.jsonl"))
            .unwrap()
            .lines()
            .count(),
        1
    );
    let err = run_notee(root, &["preview", path, "--input", "bad", "--json"]);
    assert!(!err.status.success());
    let data = parse_json(&err);
    assert_eq!(data["command"], "preview");
    assert_keys(&data["error"], ERROR_KEYS, "preview error");
}

#[test]
fn dependency_queries_have_their_own_forward_and_reverse_contracts() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let path = root.join("report.md");
    let source = root.join("source.md");
    write(
        &path,
        "@depends data = [[source]]\n@py\nprint(data['title'])\n@end\n",
    );
    write(&source, "# Data");
    let query = |file: &Path, flags: &[&str]| {
        let mut args = vec!["deps", file.to_str().unwrap(), "--json"];
        args.extend(flags);
        parse_json(&run_notee(root, &args))
    };
    let forward = query(&path, &[]);
    assert_keys(
        &forward,
        &["ok", "command", "note", "review_id", "dependencies"],
        "deps",
    );
    assert_keys(
        &forward["dependencies"][0],
        &[
            "line",
            "var",
            "target",
            "path",
            "previous",
            "needs_confirmation",
        ],
        "binding",
    );
    let reverse = query(&source, &["--reverse"]);
    assert_keys(
        &reverse,
        &["ok", "command", "note", "consumers"],
        "deps --reverse",
    );
    assert_keys(
        &reverse["consumers"][0],
        &["line", "var", "target", "source"],
        "consumer",
    );
    fs::remove_file(&source).unwrap();
    let error = query(&path, &[]);
    assert_keys(&error, &["ok", "command", "error"], "deps error");
    assert_keys(&error["error"], ERROR_KEYS, "dependency error");
    assert_eq!(error["error"]["kind"], "dependency");
    assert!(!root.join(".state").exists());
}
