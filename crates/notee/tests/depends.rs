use std::{fs, path::Path, process::Command};

use serde_json::{json, Value};
use tempfile::tempdir;

fn cli(root: &Path, args: &[&str], success: bool) -> Value {
    let output = Command::new(env!("CARGO_BIN_EXE_notee"))
        .current_dir(root)
        .env("XDG_CONFIG_HOME", root.join(".config"))
        .env("LC_ALL", "C")
        .args(["--json", "--root", "."])
        .args(args)
        .output()
        .unwrap();
    let value: Value =
        serde_json::from_slice(&output.stdout).unwrap_or_else(|_| panic!("{args:?} {output:?}"));
    assert_eq!(output.status.success(), success, "{args:?} {value}");
    assert_eq!(value["ok"], success, "{args:?} {value}");
    value
}

fn preview(root: &Path) -> Value {
    cli(root, &["preview", "report.md"], true)["preview"].clone()
}

fn report(root: &Path, link: &str, code: &str) {
    fs::write(
        root.join("report.md"),
        format!("# Report\n@depends data = [[{link}]]\n@py\n{code}\n@end\n"),
    )
    .unwrap();
}

#[test]
fn explicit_sources_and_queries_share_data_but_never_run_upstream_code() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    fs::create_dir(root.join("raw")).unwrap();
    let upstream = "# Sample data\n@property tag=cost cost=12 collection=stats\n@depends back = [[report]]\n@py\nopen('bad','w')\n@end\n";
    fs::write(root.join("raw/a 1.md"), upstream).unwrap();
    fs::write(root.join("B.md"), "# Candidate\n@property cost=20").unwrap();
    fs::write(
        root.join("plain.md"),
        "[[report]] [[Sample data]]\n@property reactive=link",
    )
    .unwrap();
    let source = r#"# Report
@depends a = [[sample DATA|first]]
@depends b = [[b]]
@input unit="ms"
@query costs = tag=cost
See [[plain]].
@py
assert costs == [a]
assert set(a) == {"title", "properties", "text", "path", "tags", "collection"}
assert a["title"] == "Sample data" and "open('bad'" in a["text"]
assert a["path"].endswith("/raw/a 1.md") and a["collection"] == "stats"
print(int(b["properties"]["cost"]) - int(a["properties"]["cost"]), unit)
@end
"#;
    fs::write(root.join("report.md"), source).unwrap();
    let deps = cli(root, &["deps", "report.md"], true);
    assert_eq!(
        deps["dependencies"][0],
        json!({"line":2,"var":"a","target":"sample DATA","path":"raw/a 1.md","previous":null,"needs_confirmation":true})
    );
    let users = cli(root, &["deps", "raw/a 1.md", "--reverse"], true);
    assert_eq!(
        users["consumers"],
        json!([{"line":2,"var":"a","target":"sample DATA","source":"report.md"}])
    );
    let err = cli(root, &["run", "report.md"], false);
    let msg = err["error"]["message"].as_str().unwrap();
    assert!(msg.contains("a=raw/a 1.md") && msg.contains("b=B.md"));
    cli(root, &["run", "report.md", "--bind", "b=B.md"], false);
    cli(root, &["check", "report.md"], true);
    assert!(!root.join(".state").exists());
    let run = cli(
        root,
        &[
            "run",
            "report.md",
            "--bind",
            "b=B.md",
            "--bind",
            "a=raw/a 1.md",
        ],
        true,
    );
    assert_eq!(run["stdout"], "8 ms\n");
    assert_eq!(run["inputs"], json!({"unit":"ms"}));
    assert!(!root.join("raw/bad").exists());
    assert_eq!(
        cli(root, &["deps", "report.md"], true)["dependencies"][0]["needs_confirmation"],
        false
    );
    fs::write(root.join("plain.md"), "changed").unwrap();
    assert_eq!(preview(root)["status"], "matched");
    fs::write(root.join("B.md"), "# Candidate\n@property cost=25").unwrap();
    let stale = preview(root);
    assert_eq!(stale["status"], "stale");
    assert!(stale["message"].as_str().unwrap().contains("B.md"));
    assert_eq!(cli(root, &["run", "report.md"], true)["stdout"], "13 ms\n");
    assert_eq!(cli(root, &["links"], true)["stats"]["links"], 4);
}

#[test]
fn stem_precedence_and_ambiguity_never_silently_rebind() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    fs::write(root.join("old.md"), "# Data\n").unwrap();
    report(root, "Data", "print(data['title'])");
    let run = ["run", "report.md"];
    cli(root, &["run", "report.md", "--bind", "data=old.md"], true);
    report(root, "Data|label", "print(data['title'])");
    cli(root, &run, true);
    report(root, "old", "print(data['title'])");
    cli(root, &run, false);
    report(root, "Data|label", "print(data['title'])");
    fs::write(root.join("Data.md"), "# Replacement\n").unwrap();
    let p = preview(root);
    assert_eq!(p["status"], "unavailable");
    assert_eq!(p["last_success"]["stdout"], "Data\n");
    let msg = cli(root, &run, false)["error"]["message"].to_string();
    assert!(msg.contains("old.md") && msg.contains("Data.md"));
    let deps = cli(root, &["deps", "report.md"], true);
    let binding = &deps["dependencies"][0];
    assert_eq!(
        binding["previous"],
        json!({"target":"Data","path":"old.md"})
    );
    assert_eq!(binding["needs_confirmation"], true);
    cli(root, &["run", "report.md", "--bind", "data=old.md"], false);
    fs::create_dir(root.join("sub")).unwrap();
    fs::write(root.join("sub/data.md"), "# Another").unwrap();
    let bind = ["run", "report.md", "--bind", "data=Data.md"];
    let error = cli(root, &bind, false);
    for s in ["Ambiguous", "Data.md", "sub/data.md", "report.md:2"] {
        assert!(error["error"]["message"].as_str().unwrap().contains(s));
    }
    cli(root, &["check", "report.md"], false);
    for file in ["sub/data.md", "Data.md", "old.md"] {
        fs::remove_file(root.join(file)).unwrap();
    }
    let err = cli(root, &["--lang", "zh-CN", "run", "report.md"], false);
    assert!(err["error"]["message"]
        .as_str()
        .unwrap()
        .contains("找不到目标"));
    fs::write(root.join("Data.md"), "# Replacement").unwrap();
    report(root, "Data", "raise RuntimeError()");
    cli(root, &bind, false);
    report(root, "Data", "print(data['title'])");
    cli(root, &run, false);
    assert_eq!(preview(root)["last_success"]["stdout"], "Data\n");
    cli(root, &bind, true);
    cli(root, &run, true);
    fs::remove_dir_all(root.join(".state/rendered")).unwrap();
    cli(root, &run, false);
}

#[test]
fn invalid_bindings_and_incomplete_scans_have_no_side_effects() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    fs::write(root.join("item.md"), "# Data\n").unwrap();
    let code = "open('bad','w')";
    report(root, "item", code);
    for bind in [
        "unknown=item.md",
        "data=./item.md",
        "data=../item.md",
        "data=",
        "data",
    ] {
        cli(root, &["run", "report.md", "--bind", bind], false);
    }
    cli(
        root,
        &[
            "run",
            "report.md",
            "--bind",
            "data=item.md",
            "--bind",
            "data=item.md",
        ],
        false,
    );
    let deps = cli(root, &["deps", "report.md"], true);
    report(root, "item", "open('bad','a')");
    cli(
        root,
        &[
            "run",
            "report.md",
            "--review-id",
            deps["review_id"].as_str().unwrap(),
            "--bind",
            "data=item.md",
        ],
        false,
    );
    fs::write(root.join("other.md"), "@invalid").unwrap();
    let bad = cli(root, &["run", "report.md", "--bind", "data=item.md"], false);
    assert!(bad["error"]["message"]
        .as_str()
        .unwrap()
        .contains("Incomplete vault scan"));
    fs::remove_file(root.join("other.md")).unwrap();
    report(root, "report", code);
    cli(
        root,
        &["run", "report.md", "--bind", "data=report.md"],
        false,
    );
    fs::write(
        root.join("report.md"),
        "@depends a = [[item]]\n@depends b = [[Data]]\n@py\nopen('bad','w')\n@end",
    )
    .unwrap();
    cli(
        root,
        &[
            "run",
            "report.md",
            "--bind",
            "a=item.md",
            "--bind",
            "b=item.md",
        ],
        false,
    );
    assert!(!root.join("bad").exists());
    assert!(!root.join(".state").exists());
}

#[cfg(unix)]
#[test]
fn output_cannot_replace_bound_source_even_after_parent_is_swapped() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    fs::create_dir(root.join("data")).unwrap();
    let input = root.join("data/item.md");
    fs::write(&input, "# Original").unwrap();
    let args = ["run", "report.md", "--bind", "data=data/item.md"];
    let note = root.join("report.md");
    fs::write(
        &note,
        "@depends data = [[item]]\n@output data/item.md\n@py\nopen('bad','w')\n@end",
    )
    .unwrap();
    cli(root, &args, false);
    assert!(!root.join("bad").exists());
    fs::write(&note,"@depends data = [[item]]\n@output alias/item.md\n@py\nimport os\nos.symlink('data','alias')\nprint('bad')\n@end").unwrap();
    let run = cli(root, &args, false);
    assert_eq!(run["output_written"], false);
    assert!(run["error"].as_str().unwrap().contains("@depends"));
    assert_eq!(fs::read_to_string(&input).unwrap(), "# Original");
    assert!(preview(root)["last_success"].is_null());
}

#[test]
fn records_the_injected_body_even_when_the_file_changes_during_execution() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    fs::write(root.join("data.md"), "# Secret body").unwrap();
    report(root,"data","from pathlib import Path\nPath('data.md').write_text('# New body')\nprint(len(data['text']))");
    let run = cli(root, &["run", "report.md", "--bind", "data=data.md"], true);
    assert_eq!(run["stdout"], "13\n");
    assert_eq!(preview(root)["status"], "stale");
    let cache = fs::read_dir(root.join(".state/rendered/v1"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .find(|p| p.extension().unwrap() == "cache")
        .unwrap();
    assert!(!fs::read_to_string(&cache).unwrap().contains("Secret body"));
    fs::write(&cache, "broken").unwrap();
    cli(root, &["run", "report.md"], false);
    let deps = cli(root, &["deps", "report.md"], true);
    assert_eq!(deps["dependencies"][0]["needs_confirmation"], true);
    assert_eq!(fs::read_to_string(cache).unwrap(), "broken");
}

#[cfg(unix)]
#[test]
fn excludes_symlinks_hidden_targets_and_non_utf8_bindings() {
    use std::os::unix::{ffi::OsStrExt, fs::symlink};
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    fs::write(root.join(".private.md"), "# Hidden").unwrap();
    symlink(".private.md", root.join("link.md")).unwrap();
    fs::write(
        root.join(std::ffi::OsStr::from_bytes(b"\xff.md")),
        "# Invalid",
    )
    .unwrap();
    for target in ["Hidden", "link", "Invalid"] {
        report(root, target, "print(data)");
        let error = cli(root, &["deps", "report.md"], false);
        assert_eq!(error["error"]["kind"], "dependency");
    }
    assert!(!root.join(".state").exists());
}
