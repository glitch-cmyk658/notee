use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::time::{Duration, Instant};

use notee_core::{
    check_note, directive_lines, list_triggers, local_time, next_run_ms, now_ms, parse_note,
    parse_note_errors, parse_note_lenient, parse_wikilink, read_history, resolve_root, run_due,
    run_due_since, run_note, CheckOptions, LinkIndex, NoteeError, PropertyOp, QueryFilter,
    ResolutionStatus, RunOptions, RunStatus, ScheduleOptions, SortOrder, Trigger, Vault,
};
use tempfile::tempdir;

fn write(path: &Path, content: &str) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(path, content).unwrap();
}

fn check_opts(timeout_secs: f64) -> CheckOptions {
    CheckOptions {
        python: "python3".to_string(),
        timeout: Duration::from_secs_f64(timeout_secs),
    }
}

fn run_opts(root: &Path, timeout_secs: f64, inputs: &[(&str, &str)]) -> RunOptions {
    RunOptions {
        root: root.to_path_buf(),
        python: "python3".to_string(),
        timeout: Duration::from_secs_f64(timeout_secs),
        inputs: inputs
            .iter()
            .map(|(key, value)| (key.to_string(), value.to_string()))
            .collect::<BTreeMap<_, _>>(),
        trigger: None,
    }
}

#[test]
fn parser_extracts_blocks_metadata_and_title() {
    let src = r#"# 周报

正文 [[链接]]。

@py
print("hi")
@end

@property collection="工作" tag="代办","其他"
@property tag="其他","重要"
@query todos = collection="工作" tag="代办","其他" sort=title
@input date
@input owner="steven"
@trigger at 21:30
@trigger every day 08:05
@trigger cron="30 21 * * *"
@output out/report.md
"#;
    let doc = parse_note(src).unwrap();
    assert_eq!(doc.title.as_deref(), Some("周报"));
    assert_eq!(doc.blocks.len(), 1);
    assert_eq!(doc.blocks[0].start_line, 6);
    assert_eq!(doc.blocks[0].end_line, 7);
    assert_eq!(doc.blocks[0].code, "print(\"hi\")");
    assert_eq!(doc.property.collection.as_deref(), Some("工作"));
    assert_eq!(doc.property.tags, vec!["代办", "其他", "重要"]);
    assert_eq!(doc.queries.len(), 1);
    assert_eq!(doc.queries[0].var, "todos");
    assert_eq!(doc.queries[0].filter.collections, vec!["工作"]);
    assert_eq!(doc.queries[0].filter.tags, vec!["代办", "其他"]);
    assert_eq!(doc.queries[0].filter.sort, SortOrder::TitleAsc);
    assert_eq!(doc.inputs.len(), 2);
    assert_eq!(doc.inputs[0].name, "date");
    assert_eq!(doc.inputs[0].default, None);
    assert_eq!(doc.inputs[1].name, "owner");
    assert_eq!(doc.inputs[1].default.as_deref(), Some("steven"));
    assert_eq!(
        doc.triggers,
        vec![
            Trigger::At("21:30".to_string()),
            Trigger::EveryDay("08:05".to_string()),
            Trigger::Cron("30 21 * * *".to_string()),
        ]
    );
    assert_eq!(doc.output.as_deref(), Some("out/report.md"));
}

#[test]
fn parser_rejects_removed_notify_directive() {
    let err = parse_note("@notify 文案\n").unwrap_err();
    assert_eq!(err.line, 1);
    assert!(err.message.contains("unknown directive `@notify`"));
}

#[test]
fn parser_allows_spaces_after_list_commas() {
    let doc = parse_note("@property collection=\"计划\" tag=\"期末\", \"提醒\"\n").unwrap();
    assert_eq!(doc.property.collection.as_deref(), Some("计划"));
    assert_eq!(doc.property.tags, vec!["期末", "提醒"]);
}

#[test]
fn parser_ignores_markdown_fences_and_escaped_at() {
    let src = "标题\n\n```text\n@py\nprint(\"not code\")\n@end\n```\n\n~~~\n@property collection=\"不是元数据\"\n~~~\n\n\\@py\n\n@py\nprint(\"real\")\n@end\n";
    let doc = parse_note(src).unwrap();
    assert_eq!(doc.blocks.len(), 1);
    assert_eq!(doc.blocks[0].code, "print(\"real\")");
    assert_eq!(doc.property.collection, None);
    assert_eq!(doc.title.as_deref(), Some("标题"));
}

#[test]
fn parser_rejects_bad_directives_with_line_numbers() {
    let err = parse_note("hello\n@unknown thing\n").unwrap_err();
    assert_eq!(err.line, 2);
    assert!(err.message.contains("unknown directive"));

    let err = parse_note("@py\nprint(1)\n").unwrap_err();
    assert_eq!(err.line, 1);
    assert!(err.message.contains("unclosed"));

    let err = parse_note("x\n@end\n").unwrap_err();
    assert_eq!(err.line, 2);
    assert!(err.message.contains("unexpected"));

    let err = parse_note("@query = collection=\"工作\"\n").unwrap_err();
    assert!(err.message.contains("invalid query variable"));

    let err = parse_note("@output /tmp/result.md\n").unwrap_err();
    assert!(err.message.contains("relative"));

    let err = parse_note("@trigger cron=\"99 99 * * *\"\n").unwrap_err();
    assert!(err.message.contains("out of bounds"));

    let err = parse_note("@py id=load\nx = 1\n@end\n").unwrap_err();
    assert!(err.message.contains("takes no arguments"));
}

#[test]
fn parser_rejects_keywords_reserved_names_and_input_query_conflicts() {
    let err = parse_note("@input class\n").unwrap_err();
    assert_eq!(err.line, 1);
    assert!(err.message.contains("Python keyword"), "{}", err.message);

    let err = parse_note("@query def = collection=\"a\"\n").unwrap_err();
    assert!(err.message.contains("Python keyword"), "{}", err.message);

    let err = parse_note("@input __name__\n").unwrap_err();
    assert!(err.message.contains("reserved"), "{}", err.message);

    let err = parse_note("@query __file__ = collection=\"a\"\n").unwrap_err();
    assert!(err.message.contains("reserved"), "{}", err.message);

    let err = parse_note("@input __note__\n").unwrap_err();
    assert!(err.message.contains("reserved"), "{}", err.message);

    let err = parse_note("@input x\n@query x = collection=\"a\"\n").unwrap_err();
    assert_eq!(err.line, 2);
    assert!(
        err.message.contains("`@query x` conflicts with `@input x`"),
        "{}",
        err.message
    );

    let err = parse_note("@query x = collection=\"a\"\n@input x\n").unwrap_err();
    assert_eq!(err.line, 2);
    assert!(
        err.message.contains("`@input x` conflicts with `@query x`"),
        "{}",
        err.message
    );
}

#[test]
fn parser_collects_every_error_for_lsp_without_changing_strict_or_lenient() {
    let source = "# Title\n@unknown thing\n@property collection=\"a\"\n@trigger cron=\"99 99 * * *\"\n@input bad-name\n";
    let errors = parse_note_errors(source);
    let lines: Vec<usize> = errors.iter().map(|error| error.line).collect();
    assert_eq!(lines, vec![2, 4, 5], "{errors:?}");
    assert!(errors[0].message.contains("unknown directive"));
    assert!(errors[1].message.contains("out of bounds"));
    assert!(errors[2].message.contains("invalid input name"));

    // Strict parsing still reports the first error; lenient parsing still
    // recovers what it can.
    let strict = parse_note(source).unwrap_err();
    assert_eq!(strict.line, 2);
    let lenient = parse_note_lenient(source);
    assert_eq!(lenient.property.collection.as_deref(), Some("a"));
    assert_eq!(lenient.title.as_deref(), Some("Title"));

    let unclosed = parse_note_errors("x\n@py\nprint(1)\n");
    assert_eq!(unclosed.len(), 1);
    assert_eq!(unclosed[0].line, 2);
    assert!(unclosed[0].message.contains("unclosed"));

    let lines = directive_lines(
        "@property collection=\"a\"\n```md\n@unknown in fence\n```\n@py\n@property in py\n@end\n@property collection=\"b\"\n",
    );
    assert_eq!(
        lines,
        vec![true, false, false, false, true, false, true, true]
    );
}

#[test]
fn parser_accepts_quoted_values_with_spaces() {
    let doc = parse_note(
        "@property collection=\"工作 项目\" tag=\"a,b\"\n@trigger cron \"0 8 * * 1-5\"\n@input greeting=\"hello world\"\n",
    )
    .unwrap();
    assert_eq!(doc.property.collection.as_deref(), Some("工作 项目"));
    assert_eq!(doc.property.tags, vec!["a,b"]);
    assert_eq!(doc.triggers, vec![Trigger::Cron("0 8 * * 1-5".to_string())]);
    assert_eq!(doc.inputs[0].default.as_deref(), Some("hello world"));
}

#[test]
fn parser_unescapes_quoted_values() {
    let doc = parse_note(
        "@property collection=\"学习 \\\"数学\\\" \\\\ 合集\" tag=\"a\\tb\",\"c\\nd\"\n",
    )
    .unwrap();
    assert_eq!(
        doc.property.collection.as_deref(),
        Some("学习 \"数学\" \\ 合集")
    );
    assert_eq!(doc.property.tags, vec!["a\tb", "c\nd"]);
}

#[test]
fn run_simple_note_writes_state() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let note = root.join("simple.md");
    write(&note, "# Simple\n@py\nprint(\"hello\")\n@end\n");
    let report = run_note(&note, &run_opts(root, 10.0, &[])).unwrap();
    assert!(report.ok);
    assert_eq!(report.status, RunStatus::Ok);
    assert_eq!(report.exit_code, Some(0));
    assert_eq!(report.stdout, "hello\n");
    assert_eq!(report.stderr, "");
    assert_eq!(report.blocks, 1);
    assert_eq!(report.state_path, root.join(".state/simple.md.json"));
    assert!(report.state_path.is_file());

    let state: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&report.state_path).unwrap()).unwrap();
    assert_eq!(state["status"], "ok");
    assert_eq!(state["stdout"], "hello\n");
    assert_eq!(state["blocks"], 1);
    assert_eq!(state["exit_code"], 0);
}

#[test]
fn multiple_blocks_share_context_and_keep_source_line_numbers() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let note = root.join("multi.md");
    write(
        &note,
        "# Multi\n@py\nvalue = 40\n@end\nbetween\n@py\nprint(value + 2)\n@end\n",
    );
    let report = run_note(&note, &run_opts(root, 10.0, &[])).unwrap();
    assert!(report.ok);
    assert_eq!(report.stdout, "42\n");

    let bad = root.join("boom.md");
    write(
        &bad,
        "# Boom\n@py\ndef explode():\n    raise ValueError(\"boom\")\nexplode()\n@end\n",
    );
    let report = run_note(&bad, &run_opts(root, 10.0, &[])).unwrap();
    assert!(!report.ok);
    assert_eq!(report.status, RunStatus::Error);
    assert!(report.stderr.contains("boom.md"));
    assert!(
        report.stderr.contains("line 4"),
        "stderr was: {}",
        report.stderr
    );
    assert!(report.stderr.contains("ValueError: boom"));
}

#[test]
fn inputs_use_defaults_overrides_and_error_on_missing_or_unknown() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let note = root.join("inputs.md");
    write(
        &note,
        "@input date=\"2026-12-23\"\n@input who\n@py\nprint(f\"{date} {who}\")\n@end\n",
    );
    let report = run_note(&note, &run_opts(root, 10.0, &[("who", "Sam")])).unwrap();
    assert!(report.ok);
    assert_eq!(report.stdout, "2026-12-23 Sam\n");
    assert_eq!(
        report.inputs.get("date").map(String::as_str),
        Some("2026-12-23")
    );

    let report = run_note(
        &note,
        &run_opts(root, 10.0, &[("who", "Sam"), ("date", "2026-01-01")]),
    )
    .unwrap();
    assert!(report.ok);
    assert_eq!(report.stdout, "2026-01-01 Sam\n");

    let err = run_note(&note, &run_opts(root, 10.0, &[])).unwrap_err();
    match err {
        NoteeError::Input(message) => {
            assert!(message.contains("missing required input(s): who"));
        }
        other => panic!("unexpected error: {other:#?}"),
    }

    let err = run_note(
        &note,
        &run_opts(root, 10.0, &[("who", "Sam"), ("nope", "x")]),
    )
    .unwrap_err();
    match err {
        NoteeError::Input(message) => assert!(message.contains("unknown input(s): nope")),
        other => panic!("unexpected error: {other:#?}"),
    }
}

#[test]
fn query_filters_notes_and_injects_expected_fields() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    write(&root.join(".notee"), "");
    write(
        &root.join("current.md"),
        r#"# Current
@property collection="工作" tag="代办"
@query work = collection="工作" tag="代办","其他" sort=title
@py
print("|".join(n["title"] for n in work))
print(",".join(sorted(work[0].keys())))
assert all(n["collection"] == "工作" for n in work)
assert all(isinstance(n["tags"], list) for n in work)
assert all(n["path"].endswith(".md") for n in work)
@end
"#,
    );
    write(
        &root.join("a.md"),
        "# Alpha work\n@property collection=\"工作\" tag=\"代办\"\n",
    );
    write(
        &root.join("b.md"),
        "# Beta work\n@property collection=\"工作\" tag=\"其他\"\n",
    );
    write(
        &root.join("sub/e.md"),
        "# Gamma work\n@property collection=\"工作\" tag=\"代办\",\"其他\"\n",
    );
    write(
        &root.join("c.md"),
        "# Delta study\n@property collection=\"学习\" tag=\"代办\"\n",
    );
    write(&root.join("d.md"), "# Epsilon bare\n");
    write(
        &root.join(".hidden.md"),
        "# Hidden\n@property collection=\"工作\" tag=\"代办\"\n",
    );
    write(
        &root.join(".state/old.md"),
        "# State\n@property collection=\"工作\" tag=\"代办\"\n",
    );
    write(
        &root.join("node_modules/n.md"),
        "# Node\n@property collection=\"工作\" tag=\"代办\"\n",
    );

    let report = run_note(&root.join("current.md"), &run_opts(root, 10.0, &[])).unwrap();
    assert!(report.ok, "stderr: {}", report.stderr);
    let lines: Vec<&str> = report.stdout.lines().collect();
    assert_eq!(lines[0], "Alpha work|Beta work|Gamma work");
    assert_eq!(lines[1], "collection,path,properties,tags,text,title");
}

#[test]
fn parser_accepts_custom_properties_and_query_conditions() {
    let doc = parse_note(
        "# Custom\n@property collection=\"工作\" status=\"doing\" due=\"2026-12-31\" due=\"2027-01-01\" count=10\n@query q = result!=\"done\" priority>=\"P2\" due<\"2027-01-01\" sort=-priority\n",
    )
    .unwrap();
    assert_eq!(doc.property.collection.as_deref(), Some("工作"));
    assert_eq!(
        doc.property.properties.get("status").map(String::as_str),
        Some("doing")
    );
    // Repeated custom keys: the later value wins (like collection).
    assert_eq!(
        doc.property.properties.get("due").map(String::as_str),
        Some("2027-01-01")
    );
    assert_eq!(
        doc.property.properties.get("count").map(String::as_str),
        Some("10")
    );
    let filter = &doc.queries[0].filter;
    assert_eq!(filter.properties.len(), 3);
    assert_eq!(filter.properties[0].key, "result");
    assert_eq!(filter.properties[0].op, PropertyOp::Ne);
    assert_eq!(filter.properties[0].values, vec!["done"]);
    assert_eq!(filter.properties[1].key, "priority");
    assert_eq!(filter.properties[1].op, PropertyOp::Ge);
    assert_eq!(filter.properties[2].key, "due");
    assert_eq!(filter.properties[2].op, PropertyOp::Lt);
    assert_eq!(filter.sort, SortOrder::PropertyDesc("priority".to_string()));

    let multi = parse_note("# T\n@query q = status=\"todo\",\"doing\" sort=priority\n").unwrap();
    assert_eq!(
        multi.queries[0].filter.properties[0].values,
        vec!["todo", "doing"]
    );
    assert_eq!(
        multi.queries[0].filter.sort,
        SortOrder::PropertyAsc("priority".to_string())
    );

    assert!(parse_note("# T\n@property 1bad=\"x\"\n").is_err());
    assert!(parse_note("# T\n@property sort=\"x\"\n")
        .unwrap_err()
        .message
        .contains("reserved"));
    assert!(parse_note("# T\n@query q = collection!=\"a\"\n").is_err());
    assert!(parse_note("# T\n@query q = tag>=\"a\"\n").is_err());
    assert!(parse_note("# T\n@query q = sort=bad!key\n").is_err());
    assert!(parse_note("# T\n@query q = status\n").is_err());
    assert!(parse_note("# T\n@query q = status=\"a\" status=\"b\"\n")
        .unwrap_err()
        .message
        .contains("duplicate"));
}

#[test]
fn query_filters_and_sorts_custom_properties() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    write(&root.join(".notee"), "");
    write(
        &root.join(".notee-properties.json"),
        r#"{"version": 1, "orders": {"priority": ["P3", "P2", "P1"], "status": ["todo", "doing", "done"]}}"#,
    );
    write(
        &root.join("a.md"),
        "# A\n@property priority=\"P1\" status=\"doing\" count=\"10\" due=\"2027-01-02\"\n",
    );
    write(
        &root.join("b.md"),
        "# B\n@property priority=\"P2\" status=\"todo\" count=\"2\" due=\"2026-12-31\"\n",
    );
    write(
        &root.join("c.md"),
        "# C\n@property priority=\"P3\" status=\"done\" count=\"5\"\n",
    );
    write(&root.join("d.md"), "# D\n");

    let vault = Vault::load(root).unwrap();
    let titles = |query: &str| -> Vec<String> {
        let filter = parse_note(&format!("# q\n{query}\n")).unwrap().queries[0]
            .filter
            .clone();
        vault
            .query(&filter, None)
            .into_iter()
            .map(|note| note.title)
            .collect()
    };

    assert_eq!(
        titles("@query q = priority>=\"P2\" sort=-priority"),
        vec!["A", "B"]
    );
    assert_eq!(
        titles("@query q = status<=\"doing\" sort=title"),
        vec!["A", "B"]
    );
    assert_eq!(
        titles("@query q = status!=\"done\" sort=title"),
        vec!["A", "B"]
    );
    assert_eq!(
        titles("@query q = status=\"todo\",\"done\" sort=title"),
        vec!["B", "C"]
    );
    // Undeclared ordering: numbers compare numerically, dates as ISO strings.
    assert_eq!(titles("@query q = count>2 sort=-count"), vec!["A", "C"]);
    assert_eq!(titles("@query q = due<\"2027-01-01\""), vec!["B"]);
    // Custom sort uses the declared order; notes missing the property sort last.
    assert_eq!(titles("@query q = sort=priority"), vec!["C", "B", "A", "D"]);
    assert_eq!(
        titles("@query q = sort=-priority"),
        vec!["A", "B", "C", "D"]
    );
    assert_eq!(titles("@query q = priority=\"P1\""), vec!["A"]);

    // Missing properties never match a property condition, including `!=`.
    assert!(!titles("@query q = status!=\"done\"").contains(&"D".to_string()));

    let results = vault.query(&QueryFilter::default(), None);
    let a = results.iter().find(|note| note.title == "A").unwrap();
    assert_eq!(a.properties.get("priority").map(String::as_str), Some("P1"));
    assert_eq!(
        a.properties.get("status").map(String::as_str),
        Some("doing")
    );
}

#[test]
fn malformed_property_config_fails_vault_load() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    write(&root.join(".notee"), "");
    write(&root.join(".notee-properties.json"), "{broken");
    assert!(matches!(
        Vault::load(root),
        Err(NoteeError::Invalid(message)) if message.contains("损坏")
    ));
}

#[test]
fn run_query_injects_custom_properties() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    write(&root.join(".notee"), "");
    write(
        &root.join(".notee-properties.json"),
        r#"{"version": 1, "orders": {"priority": ["P3", "P2", "P1"]}}"#,
    );
    write(
        &root.join("a.md"),
        "# Alpha\n@property priority=\"P1\" status=\"doing\"\n",
    );
    write(
        &root.join("b.md"),
        "# Beta\n@property priority=\"P2\" status=\"todo\"\n",
    );
    write(
        &root.join("current.md"),
        "# Current\n@query work = priority>=\"P2\" sort=-priority\n@py\nprint(work[0][\"title\"], work[0][\"properties\"][\"priority\"], work[0][\"properties\"][\"status\"])\n@end\n",
    );
    let report = run_note(&root.join("current.md"), &run_opts(root, 10.0, &[])).unwrap();
    assert!(report.ok, "stderr: {}", report.stderr);
    assert_eq!(report.stdout.trim(), "Alpha P1 doing");
}

#[test]
fn run_injects_current_note_metadata() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    write(&root.join(".notee"), "");
    let note = root.join("current.md");
    write(
        &note,
        "# Current\n@property collection=\"工作\" tag=\"a\",\"b\" priority=\"P1\"\n@py\nprint(__note__[\"title\"], __note__[\"collection\"], \",\".join(__note__[\"tags\"]), __note__[\"properties\"][\"priority\"], __note__[\"path\"])\n@end\n",
    );
    let report = run_note(&note, &run_opts(root, 10.0, &[])).unwrap();
    assert!(report.ok, "stderr: {}", report.stderr);
    let expected = format!(
        "Current 工作 a,b P1 {}",
        fs::canonicalize(&note).unwrap().display()
    );
    assert_eq!(report.stdout.trim(), expected);
}

#[test]
fn vault_cache_reuses_unchanged_notes_and_refreshes_changed_ones() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    write(&root.join(".notee"), "");
    let note = root.join("a.md");
    write(&note, "# Alpha\n@property collection=\"工作\" tag=\"t\"\n");
    let cache_path = root
        .join(".state")
        .join(notee_core::vault::INDEX_CACHE_FILE);

    let vault = Vault::load(root).unwrap();
    assert_eq!(vault.notes().len(), 1);
    assert_eq!(vault.notes()[0].title, "Alpha");
    assert!(cache_path.is_file());

    // Poison a cached entry while keeping its size/mtime stamp. A cache hit
    // reuses the cached title instead of re-parsing the Markdown.
    let mut cache: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&cache_path).unwrap()).unwrap();
    cache["notes"][0]["title"] = serde_json::Value::String("From cache".to_string());
    fs::write(&cache_path, serde_json::to_string(&cache).unwrap()).unwrap();
    let cached = Vault::load(root).unwrap();
    assert_eq!(cached.notes()[0].title, "From cache");
    assert_eq!(
        cached.notes()[0].text,
        "# Alpha\n@property collection=\"工作\" tag=\"t\"\n"
    );
    let results = cached.query(&QueryFilter::default(), None);
    assert_eq!(results.len(), 1);
    assert_eq!(results[0].title, "From cache");

    // Editing the file invalidates the entry and refreshes the cache.
    write(&note, "# Beta\n@property collection=\"学习\"\n");
    let refreshed = Vault::load(root).unwrap();
    assert_eq!(refreshed.notes()[0].title, "Beta");
    assert_eq!(refreshed.notes()[0].collection.as_deref(), Some("学习"));

    // A corrupt cache is ignored and rebuilt from Markdown.
    fs::write(&cache_path, "{broken").unwrap();
    let rebuilt = Vault::load(root).unwrap();
    assert_eq!(rebuilt.notes()[0].title, "Beta");
    let repaired: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&cache_path).unwrap()).unwrap();
    assert_eq!(repaired["version"], 3);

    // A scan with a cache hit, a changed invalid note, and a new note must
    // evict the obsolete entry while retaining the other records and stamps.
    write(&root.join("b.md"), "# B\n");
    Vault::load(root).unwrap();
    write(&note, "@bad directive\n");
    write(&root.join("c.md"), "# C\n");
    let mixed = Vault::load(root).unwrap();
    assert_eq!(mixed.warnings().len(), 1);
    let cached: serde_json::Value =
        serde_json::from_slice(&fs::read(&cache_path).unwrap()).unwrap();
    let entries = cached["notes"].as_array().unwrap();
    assert_eq!(entries.len(), 2);
    for (entry, name) in entries.iter().zip(["b.md", "c.md"]) {
        assert_eq!(entry["rel_path"], name);
        assert!(entry.get("abs_path").is_none());
        assert!(entry.get("mtime_ms").is_none());
        assert!(entry["mtime_ns"].is_u64());
        fs::remove_file(root.join(name)).unwrap();
    }

    // Deleted files disappear and stale entries are pruned.
    fs::remove_file(&note).unwrap();
    assert!(Vault::load(root).unwrap().notes().is_empty());
    let after_delete: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&cache_path).unwrap()).unwrap();
    assert!(after_delete["notes"].as_array().unwrap().is_empty());
}

#[cfg(unix)]
#[test]
fn vault_cache_invalidates_same_size_edit_with_restored_mtime() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    write(&root.join(".notee"), "");
    let note = root.join("a.md");
    write(&note, "# Alpha\n");
    let before = Vault::load(root).unwrap();
    assert_eq!(before.notes()[0].title, "Alpha");
    let original_mtime = fs::metadata(&note).unwrap().modified().unwrap();

    // Same byte length and the mtime restored: only ctime changes.
    std::thread::sleep(Duration::from_millis(20));
    write(&note, "# Bravo\n");
    fs::File::options()
        .write(true)
        .open(&note)
        .unwrap()
        .set_modified(original_mtime)
        .unwrap();

    let after = Vault::load(root).unwrap();
    assert_eq!(after.notes()[0].title, "Bravo");
}

#[test]
fn history_write_failure_does_not_fail_a_completed_run() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    write(&root.join(".notee"), "");
    let note = root.join("note.md");
    write(&note, "# Note\n@py\nprint(\"ok\")\n@end\n");
    // A directory at the history path makes the derived log unwritable while
    // the state file can still be written.
    fs::create_dir_all(root.join(".state/history.jsonl")).unwrap();
    let report = run_note(&note, &run_opts(root, 10.0, &[])).unwrap();
    assert!(report.ok);
    assert_eq!(report.stdout, "ok\n");
    assert!(report.state_path.is_file());
}

#[test]
fn check_does_not_execute_and_run_compiles_all_blocks_before_exec() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let note = root.join("bad.md");
    write(
        &note,
        "@py\nfrom pathlib import Path\nPath(\"marker.txt\").write_text(\"ran\")\n@end\n@py\nprint(\n@end\n",
    );
    let marker = root.join("marker.txt");

    let check = check_note(&note, &check_opts(10.0)).unwrap();
    assert!(!check.ok);
    assert_eq!(check.blocks, 2);
    assert!(
        check.stderr.contains("SyntaxError"),
        "stderr: {}",
        check.stderr
    );
    assert!(!marker.exists(), "check must not execute code");

    let report = run_note(&note, &run_opts(root, 10.0, &[])).unwrap();
    assert!(!report.ok);
    assert!(report.stderr.contains("SyntaxError"));
    assert!(
        !marker.exists(),
        "a syntax error in block 2 must stop block 1 from running"
    );
    let state: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&report.state_path).unwrap()).unwrap();
    assert_eq!(state["status"], "error");
}

#[test]
fn output_is_written_atomically_only_on_success() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let note = root.join("out.md");
    write(
        &note,
        "# Out\n@output out/result.md\n@py\nprint(\"v1\")\n@end\n",
    );
    let report = run_note(&note, &run_opts(root, 10.0, &[])).unwrap();
    assert!(report.ok);
    assert!(report.output_written);
    let target = root.join("out/result.md");
    assert_eq!(report.output_path.as_deref(), Some(target.as_path()));
    assert_eq!(fs::read_to_string(&target).unwrap(), "v1\n");

    write(
        &note,
        "# Out\n@output out/result.md\n@py\nprint(\"v2\")\nraise RuntimeError(\"fail\")\n@end\n",
    );
    let report = run_note(&note, &run_opts(root, 10.0, &[])).unwrap();
    assert!(!report.ok);
    assert!(!report.output_written);
    assert_eq!(fs::read_to_string(&target).unwrap(), "v1\n");
    let state: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&report.state_path).unwrap()).unwrap();
    assert_eq!(state["output_written"], false);
    assert_eq!(state["status"], "error");
}

#[cfg(unix)]
#[test]
fn output_rejects_symlinked_directory_escaping_the_vault() {
    use std::os::unix::fs::symlink;

    let dir = tempdir().unwrap();
    let root = dir.path().join("vault");
    fs::create_dir_all(&root).unwrap();
    let outside = dir.path().join("outside");
    fs::create_dir_all(&outside).unwrap();
    let note = root.join("out.md");
    write(
        &note,
        "# Out\n@output out/result.md\n@py\nprint(\"escaped\")\n@end\n",
    );
    symlink(&outside, root.join("out")).unwrap();
    let err = run_note(&note, &run_opts(&root, 10.0, &[])).unwrap_err();
    assert!(err.to_string().contains("outside the vault root"), "{err}");
    assert!(!outside.join("result.md").exists());

    // A symlink that stays inside the vault is followed normally.
    let inside = root.join("real");
    fs::create_dir_all(&inside).unwrap();
    fs::remove_file(root.join("out")).unwrap();
    symlink(&inside, root.join("out")).unwrap();
    let report = run_note(&note, &run_opts(&root, 10.0, &[])).unwrap();
    assert!(report.ok);
    assert_eq!(
        fs::read_to_string(inside.join("result.md")).unwrap(),
        "escaped\n"
    );
}

#[test]
fn timeout_kills_the_process_and_records_state() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let note = root.join("slow.md");
    write(
        &note,
        "@py\nimport time\ntime.sleep(5)\nprint(\"late\")\n@end\n",
    );
    let started = Instant::now();
    let report = run_note(&note, &run_opts(root, 0.15, &[])).unwrap();
    let elapsed = started.elapsed();
    assert!(!report.ok);
    assert_eq!(report.status, RunStatus::Timeout);
    assert!(report.error.as_deref().unwrap_or("").contains("timed out"));
    assert!(elapsed < Duration::from_secs(3), "timeout took {elapsed:?}");
    let state: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&report.state_path).unwrap()).unwrap();
    assert_eq!(state["status"], "timeout");
    assert_eq!(state["timed_out"], true);
}

#[test]
fn run_does_not_hang_when_a_descendant_keeps_output_open() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let note = root.join("background.md");
    write(
        &note,
        "@py\nimport subprocess, sys\nsubprocess.Popen([sys.executable, \"-c\", \"import time; time.sleep(3)\"])\nprint(\"main done\")\n@end\n",
    );
    let started = Instant::now();
    let report = run_note(&note, &run_opts(root, 10.0, &[])).unwrap();
    let elapsed = started.elapsed();
    assert!(
        elapsed < Duration::from_millis(1500),
        "run waited for the background child: {elapsed:?}"
    );
    assert!(report.ok, "stderr: {}", report.stderr);
    assert_eq!(report.stdout, "main done\n");
}

#[test]
fn timeout_is_not_blocked_by_a_descendant_that_keeps_output_open() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let note = root.join("escaped-background.md");
    write(
        &note,
        "@py\nimport subprocess, sys, time\nsubprocess.Popen([sys.executable, \"-c\", \"import time; time.sleep(3)\"], start_new_session=True)\ntime.sleep(5)\n@end\n",
    );
    let started = Instant::now();
    let report = run_note(&note, &run_opts(root, 0.2, &[])).unwrap();
    let elapsed = started.elapsed();
    assert_eq!(report.status, RunStatus::Timeout);
    assert!(
        elapsed < Duration::from_millis(1500),
        "timeout waited for an escaped descendant holding stdout: {elapsed:?}"
    );
}

#[test]
fn resolve_root_uses_marker_or_explicit_root() {
    let dir = tempdir().unwrap();
    let vault = dir.path().join("vault");
    write(&vault.join(".notee"), "");
    let note = vault.join("sub/note.md");
    write(&note, "hello\n");
    let (root, note_abs) = resolve_root(&note, None).unwrap();
    assert_eq!(root, fs::canonicalize(&vault).unwrap());
    assert_eq!(note_abs, fs::canonicalize(&note).unwrap());

    let other = dir.path().join("other");
    fs::create_dir_all(&other).unwrap();
    let err = resolve_root(&note, Some(&other)).unwrap_err();
    match err {
        NoteeError::Note { message, .. } => assert!(message.contains("outside vault root")),
        other => panic!("unexpected error: {other:#?}"),
    }
    let (root, _) = resolve_root(&note, Some(&vault)).unwrap();
    assert_eq!(root, fs::canonicalize(&vault).unwrap());
}

#[test]
fn links_resolve_scheme_a_and_collect_backlinks() {
    let dir = tempdir().unwrap();
    let root = dir.path().join("vault");
    write(&root.join(".notee"), "");
    write(
        &root.join("a.md"),
        "# A\n[[b]] [[B#Missing]] [[Same Title]] [[#Local]]\n## Local\n",
    );
    write(&root.join("b.md"), "# B\n## Real\n[[A]]\n");
    write(&root.join("sub/dup1.md"), "# Same Title\n");
    write(&root.join("dup2.md"), "# Same Title\n");

    let vault = Vault::load(&root).unwrap();
    let a = vault
        .notes()
        .iter()
        .find(|n| n.rel_path.ends_with("a.md"))
        .unwrap();
    let b = vault
        .notes()
        .iter()
        .find(|n| n.rel_path.ends_with("b.md"))
        .unwrap();

    let by_stem = vault.resolve_link(&a.abs_path, &parse_wikilink("b"));
    assert_eq!(by_stem.status, ResolutionStatus::Ok);
    assert_eq!(by_stem.target.as_deref(), Some(b.abs_path.as_path()));
    assert!(!by_stem.heading_missing);

    let missing_heading = vault.resolve_link(&a.abs_path, &parse_wikilink("B#Missing"));
    assert_eq!(missing_heading.status, ResolutionStatus::Ok);
    assert!(missing_heading.heading_missing);
    assert_eq!(missing_heading.heading_line, None);

    let local_heading = vault.resolve_link(&a.abs_path, &parse_wikilink("#Local"));
    assert_eq!(local_heading.status, ResolutionStatus::Ok);
    assert_eq!(local_heading.target.as_deref(), Some(a.abs_path.as_path()));
    assert_eq!(local_heading.heading_line, Some(3));

    let ambiguous = vault.resolve_link(&a.abs_path, &parse_wikilink("Same Title"));
    assert_eq!(ambiguous.status, ResolutionStatus::Ambiguous);
    assert_eq!(ambiguous.matches.len(), 2);

    let broken = vault.resolve_link(&a.abs_path, &parse_wikilink("no-such-note"));
    assert_eq!(broken.status, ResolutionStatus::Broken);

    let backlinks = vault.backlinks(&b.abs_path);
    assert_eq!(backlinks.len(), 2);
    assert_eq!(backlinks[0].source, a.abs_path);
    assert_eq!(backlinks[0].line, 2);
    assert_eq!(backlinks[1].source, a.abs_path);
    assert_eq!(backlinks[1].line, 2);
    assert!(backlinks[0].text.contains("[[b]]"));
}

fn schedule_opts() -> ScheduleOptions {
    ScheduleOptions {
        python: "python3".to_string(),
        timeout: Duration::from_secs(10),
    }
}

#[test]
fn daemon_runs_due_note_once_per_minute_and_records_history() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    write(&root.join(".notee"), "");
    let note = root.join("minutely.md");
    write(
        &note,
        "# Minutely\n@input who=\"world\"\n@trigger cron=\"* * * * *\"\n@py\nprint(f\"tick {who}\")\n@end\n",
    );
    let opts = schedule_opts();
    let now = now_ms();

    let report = run_due(root, now, &opts).unwrap();
    assert_eq!(report.fired.len(), 1, "warnings: {:?}", report.warnings);
    let run = &report.fired[0];
    assert_eq!(run.note, "minutely.md");
    assert_eq!(run.trigger, "cron=\"* * * * *\"");
    assert_eq!(run.title, "Minutely");
    let run_report = run.report.as_ref().unwrap();
    assert!(run_report.ok, "stderr: {}", run_report.stderr);
    assert_eq!(run_report.stdout, "tick world\n");

    let state: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&run_report.state_path).unwrap()).unwrap();
    assert_eq!(state["trigger"], "cron=\"* * * * *\"");
    assert!(root.join(".state/triggers.json").is_file());

    let history = read_history(root).unwrap();
    assert_eq!(history.len(), 1);
    assert_eq!(history[0].note, "minutely.md");
    assert_eq!(history[0].trigger.as_deref(), Some("cron=\"* * * * *\""));
    assert_eq!(history[0].status, "ok");
    assert_eq!(history[0].stdout, "tick world\n");

    // Same minute: the daemon must not run the same trigger twice.
    let again = run_due(root, now, &opts).unwrap();
    assert!(again.fired.is_empty());
    assert_eq!(read_history(root).unwrap().len(), 1);

    // Next minute: fires again.
    let later = run_due(root, now + 60_000, &opts).unwrap();
    assert_eq!(later.fired.len(), 1);
    assert_eq!(read_history(root).unwrap().len(), 2);
}

#[test]
fn run_due_since_catches_up_missed_trigger_once() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    write(&root.join(".notee"), "");
    let now = now_ms();
    let missed = now.saturating_sub(2 * 60_000);
    let local = local_time((missed / 1000) as i64);
    let time = format!("{:02}:{:02}", local.hour, local.minute);
    write(
        &root.join("late.md"),
        &format!("# Late\n@trigger every day {time}\n@py\nprint(\"late\")\n@end\n"),
    );

    let report =
        run_due_since(root, now.saturating_sub(5 * 60_000), now, &schedule_opts()).unwrap();
    assert_eq!(report.fired.len(), 1, "warnings: {:?}", report.warnings);
    assert!(
        report.fired[0].late_minutes >= 1,
        "late_minutes: {}",
        report.fired[0].late_minutes
    );
    assert_eq!(report.fired[0].report.as_ref().unwrap().stdout, "late\n");
    let history = read_history(root).unwrap();
    assert_eq!(history.len(), 1);
    assert!(history[0]
        .trigger
        .as_deref()
        .unwrap_or("")
        .contains("（补发）"));

    // Replaying the same window or moving to the next minute must not re-fire.
    let again = run_due_since(root, now.saturating_sub(5 * 60_000), now, &schedule_opts()).unwrap();
    assert!(again.fired.is_empty());
    let next = run_due_since(root, now, now + 60_000, &schedule_opts()).unwrap();
    assert!(next.fired.is_empty(), "warnings: {:?}", next.warnings);
    assert_eq!(read_history(root).unwrap().len(), 1);
}

#[test]
fn run_due_since_fires_once_for_long_gap_and_respects_catchup_window() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    write(&root.join(".notee"), "");
    write(
        &root.join("minutely.md"),
        "# Minutely\n@trigger cron=\"* * * * *\"\n",
    );
    let now = now_ms();
    let report =
        run_due_since(root, now.saturating_sub(30 * 60_000), now, &schedule_opts()).unwrap();
    assert_eq!(report.fired.len(), 1);
    assert_eq!(report.fired[0].late_minutes, 0);
    assert_eq!(read_history(root).unwrap().len(), 1);

    // An occurrence older than the 24h catch-up window is ignored.
    let other = tempdir().unwrap();
    let root2 = other.path();
    write(&root2.join(".notee"), "");
    let target = now.saturating_sub(3 * 86_400_000);
    let local = local_time((target / 1000) as i64);
    let cron = format!(
        "{} {} {} {} *",
        local.minute, local.hour, local.day, local.month
    );
    write(
        &root2.join("old.md"),
        &format!("# Old\n@trigger cron=\"{cron}\"\n"),
    );
    let report =
        run_due_since(root2, target.saturating_sub(60_000), now, &schedule_opts()).unwrap();
    assert!(report.fired.is_empty(), "fired: {}", report.fired.len());
    assert!(read_history(root2).unwrap().is_empty());
}

#[test]
fn run_due_since_does_not_re_evaluate_previous_minute() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    write(&root.join(".notee"), "");
    let now = now_ms();
    let prev_tick = now.saturating_sub(60_000);
    let prev_minute_ms = (prev_tick / 60_000) * 60_000;
    let local = local_time((prev_minute_ms / 1000) as i64);
    let time = format!("{:02}:{:02}", local.hour, local.minute);
    write(
        &root.join("just-created.md"),
        &format!("# Created now\n@trigger at {time}\n"),
    );
    // A normal next-minute tick must only consider the current minute; a note
    // with an `at` time that already passed this minute waits until tomorrow.
    let report = run_due_since(root, prev_tick, now, &schedule_opts()).unwrap();
    assert!(report.fired.is_empty(), "fired: {}", report.fired.len());
    assert!(read_history(root).unwrap().is_empty());
}

#[test]
fn run_due_since_catches_up_at_only_when_note_predates_occurrence() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    write(&root.join(".notee"), "");
    let now = now_ms();
    let missed = now.saturating_sub(2 * 60_000);
    let local = local_time(((missed / 60_000) * 60_000 / 1000) as i64);
    let time = format!("{:02}:{:02}", local.hour, local.minute);
    let note = root.join("one-shot.md");
    write(&note, &format!("# One shot\n@trigger at {time}\n"));

    // Created after the scheduled minute: must wait for the next occurrence.
    let report =
        run_due_since(root, now.saturating_sub(5 * 60_000), now, &schedule_opts()).unwrap();
    assert!(report.fired.is_empty(), "fired: {}", report.fired.len());

    // A note that existed before the missed minute is caught up once.
    fs::File::options()
        .write(true)
        .open(&note)
        .unwrap()
        .set_modified(std::time::SystemTime::now() - Duration::from_secs(300))
        .unwrap();
    let report =
        run_due_since(root, now.saturating_sub(5 * 60_000), now, &schedule_opts()).unwrap();
    assert_eq!(report.fired.len(), 1, "warnings: {:?}", report.warnings);
    assert!(report.fired[0].late_minutes >= 1);
    let again = run_due_since(root, now.saturating_sub(5 * 60_000), now, &schedule_opts()).unwrap();
    assert!(again.fired.is_empty());
}

#[test]
fn run_due_fires_when_state_minute_is_in_the_future() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    write(&root.join(".notee"), "");
    let now = now_ms();
    let local = local_time((now / 1000) as i64);
    let time = format!("{:02}:{:02}", local.hour, local.minute);
    write(
        &root.join("daily.md"),
        &format!("# Daily\n@trigger every day {time}\n"),
    );
    let future = (now / 60_000) as i64 + 1440;
    write(
        &root.join(".state/triggers.json"),
        &format!(
            "{{\"entries\":{{\"daily.md\":{{\"every day {time}\":{{\"last_fired_minute\":{future},\"fingerprint\":null}}}}}}}}\n"
        ),
    );
    let report = run_due(root, now, &schedule_opts()).unwrap();
    assert_eq!(report.fired.len(), 1, "warnings: {:?}", report.warnings);
}

#[test]
fn run_due_since_picks_latest_missed_cron_occurrence() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    write(&root.join(".notee"), "");
    let now = now_ms();
    let target = now.saturating_sub(150 * 60_000);
    let local = local_time((target / 1000) as i64);
    write(
        &root.join("hourly.md"),
        &format!("# Hourly\n@trigger cron=\"{} * * * *\"\n", local.minute),
    );
    // Six matching minutes fell inside the window; only the latest runs once.
    let report = run_due_since(
        root,
        now.saturating_sub(6 * 60 * 60_000),
        now,
        &schedule_opts(),
    )
    .unwrap();
    assert_eq!(report.fired.len(), 1, "warnings: {:?}", report.warnings);
    let late = report.fired[0].late_minutes;
    assert!((1..=59).contains(&late), "late_minutes: {late}");
    assert_eq!(read_history(root).unwrap().len(), 1);
}

#[test]
fn triggered_notes_must_have_default_inputs() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    write(&root.join(".notee"), "");
    write(
        &root.join("needs-input.md"),
        "# Needs input\n@input who\n@trigger cron=\"* * * * *\"\n@py\nprint(who)\n@end\n",
    );
    let now = now_ms();
    let report = run_due(root, now, &schedule_opts()).unwrap();
    assert!(report.fired.is_empty());
    assert!(
        report.warnings.iter().any(|w| w.contains("who")),
        "warnings: {:?}",
        report.warnings
    );
    assert!(read_history(root).unwrap().is_empty());
    assert!(!root.join(".state/triggers.json").exists());

    let list = list_triggers(root, now).unwrap();
    assert_eq!(list.triggers.len(), 1);
    assert_eq!(list.triggers[0].status, "disabled");
    assert!(list.triggers[0].next_run.is_none());
    assert!(list.triggers[0]
        .message
        .as_deref()
        .unwrap_or("")
        .contains("who"));
}

#[test]
fn at_trigger_fires_once_and_rearms_when_content_changes() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    write(&root.join(".notee"), "");
    let now = now_ms();
    let local = local_time((now / 1000) as i64);
    let time = format!("{:02}:{:02}", local.hour, local.minute);
    let note = root.join("one-shot.md");
    write(
        &note,
        &format!("# One shot\n@trigger at {time}\n@py\nprint(\"ping\")\n@end\n"),
    );

    let report = run_due(root, now, &schedule_opts()).unwrap();
    assert_eq!(report.fired.len(), 1, "warnings: {:?}", report.warnings);
    assert_eq!(report.fired[0].report.as_ref().unwrap().stdout, "ping\n");

    let next = next_run_ms(&Trigger::At(time.clone()), now).unwrap();
    assert!(next > now);
    // Same content at the next occurrence: consumed one-shot does not fire again.
    let second = run_due(root, next, &schedule_opts()).unwrap();
    assert!(second.fired.is_empty());
    let list = list_triggers(root, next).unwrap();
    assert_eq!(list.triggers[0].status, "fired");
    assert!(list.triggers[0].next_run.is_none());

    // Editing the note re-arms it for the next occurrence.
    write(
        &note,
        &format!("# One shot\n@trigger at {time}\n@py\nprint(\"pong\")\n@end\n"),
    );
    let rearmed = list_triggers(root, next).unwrap();
    assert_eq!(rearmed.triggers[0].status, "armed");
    assert!(rearmed.triggers[0].next_run_ms.is_some());
    let third = run_due(root, next, &schedule_opts()).unwrap();
    assert_eq!(third.fired.len(), 1);
    assert_eq!(third.fired[0].report.as_ref().unwrap().stdout, "pong\n");
    assert_eq!(read_history(root).unwrap().len(), 2);
}

#[test]
fn list_triggers_reports_armed_and_never_statuses() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    write(&root.join(".notee"), "");
    write(
        &root.join("daily.md"),
        "# Daily\n@trigger every day 08:00\n@py\nprint(1)\n@end\n",
    );
    write(
        &root.join("impossible.md"),
        "# Impossible\n@trigger cron=\"0 0 31 2 *\"\n@py\nprint(2)\n@end\n",
    );
    // Keep the ordering assertions independent of the wall-clock time: pick a
    // local hour after 08:00 so today's 08:00 has passed and tomorrow's 00:00
    // is always sooner than tomorrow's 08:00.
    let mut now = now_ms();
    for _ in 0..24 {
        if (9..=22).contains(&local_time((now / 1000) as i64).hour) {
            break;
        }
        now += 60 * 60 * 1000;
    }
    let list = list_triggers(root, now).unwrap();
    assert_eq!(list.triggers.len(), 2);
    let daily = list
        .triggers
        .iter()
        .find(|info| info.note == "daily.md")
        .unwrap();
    assert_eq!(daily.status, "armed");
    assert!(daily.next_run_ms.is_some());
    assert!(daily.next_run.as_deref().unwrap_or("").ends_with("08:00"));
    let impossible = list
        .triggers
        .iter()
        .find(|info| info.note == "impossible.md")
        .unwrap();
    assert_eq!(impossible.status, "never");
    assert!(impossible.next_run_ms.is_none());
    // Armed triggers sort by next run, non-armed ones go last.
    assert_eq!(list.triggers[0].note, "daily.md");
    assert_eq!(list.triggers[1].note, "impossible.md");

    write(
        &root.join("earlier.md"),
        "# Earlier\n@trigger every day 00:00\n@py\nprint(3)\n@end\n",
    );
    let list = list_triggers(root, now).unwrap();
    assert_eq!(list.triggers[0].note, "earlier.md");
    assert_eq!(list.triggers[2].note, "impossible.md");
}

#[test]
fn history_records_manual_and_failed_runs_but_not_pre_exec_errors() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let note = root.join("manual.md");
    write(&note, "# Manual\n@py\nprint(\"ok\")\n@end\n");
    let report = run_note(&note, &run_opts(root, 10.0, &[])).unwrap();
    assert!(report.ok);
    let state: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&report.state_path).unwrap()).unwrap();
    assert!(state["trigger"].is_null());

    let failing = root.join("failing.md");
    write(
        &failing,
        "# Failing\n@py\nprint(\"out\")\nraise RuntimeError(\"boom\")\n@end\n",
    );
    let report = run_note(&failing, &run_opts(root, 10.0, &[])).unwrap();
    assert!(!report.ok);

    let missing = root.join("missing.md");
    write(&missing, "@input who\n@py\nprint(who)\n@end\n");
    assert!(run_note(&missing, &run_opts(root, 10.0, &[])).is_err());

    let history = read_history(root).unwrap();
    assert_eq!(history.len(), 2);
    assert_eq!(history[0].note, "manual.md");
    assert_eq!(history[0].title, "Manual");
    assert!(history[0].trigger.is_none());
    assert_eq!(history[0].status, "ok");
    assert_eq!(history[1].note, "failing.md");
    assert_eq!(history[1].status, "error");
    assert!(history[1].error.is_some());
    assert_eq!(history[1].stdout, "out\n");
}

#[test]
fn lenient_parser_recovers_metadata_while_editing() {
    let doc = parse_note_lenient(
        "# Draft\n@property collection=\"学习\"\n@unknown directive\n@py\nprint(\"unclosed\")\n",
    );
    assert_eq!(doc.title.as_deref(), Some("Draft"));
    assert_eq!(doc.property.collection.as_deref(), Some("学习"));
    assert!(parse_note("# Draft\n@unknown directive\n").is_err());
}

#[test]
fn link_index_exposes_resolution_stats_backlinks_and_editor_overlays() {
    let dir = tempdir().unwrap();
    let root = dir.path().join("vault");
    write(&root.join(".notee"), "");
    let alpha = root.join("alpha.md");
    write(
        &alpha,
        "@property collection=\"学习\"\n# Alpha\n## Alpha Heading\nlink [[Beta]] [[missing]] [[#Alpha Heading]] [[Same Title]] [[Beta#Nope]]\npreview line\n",
    );
    let beta = root.join("beta.md");
    write(&beta, "# Beta Note\n## Beta Heading\nbeta body [[Alpha]]\n");
    write(&root.join("delta.md"), "# Delta\nsee [[Beta]]\n");
    write(&root.join("dup1.md"), "# Same Title\n");
    write(&root.join("dup2.md"), "# Same Title\n");
    // Invalid notes are skipped by the strict Vault loader, matching @query/TUI,
    // but the failure is reported through warnings instead of disappearing silently.
    write(&root.join("broken.md"), "# Broken\n@unknown directive\n");

    let index = LinkIndex::build(&root).unwrap();
    assert_eq!(index.notes.len(), 5);
    assert_eq!(index.stats.notes, 5);
    assert_eq!(index.stats.links, 7);
    assert_eq!(index.stats.resolved, 5);
    assert_eq!(index.stats.broken, 1);
    assert_eq!(index.stats.ambiguous, 1);
    assert_eq!(index.stats.missing_heading, 1);
    assert_eq!(index.stats.orphans, 3);
    assert_eq!(index.stats.broken_links.len(), 1);
    assert_eq!(index.stats.broken_links[0].line, 4);
    assert_eq!(index.stats.broken_links[0].label, "missing");
    assert_eq!(index.warnings.len(), 1, "warnings: {:?}", index.warnings);
    assert!(index.warnings[0].contains("broken.md"));
    assert!(index.warnings[0].contains("unknown directive"));

    let alpha_note = index
        .notes
        .iter()
        .find(|note| note.rel_path == "alpha.md")
        .unwrap();
    assert_eq!(alpha_note.title, "Alpha");
    assert_eq!(alpha_note.collection.as_deref(), Some("学习"));
    assert_eq!(alpha_note.stem, "alpha");
    assert_eq!(
        alpha_note
            .headings
            .iter()
            .map(|heading| (heading.line, heading.text.as_str()))
            .collect::<Vec<_>>(),
        vec![(2, "Alpha"), (3, "Alpha Heading")]
    );
    assert_eq!(
        alpha_note.preview,
        vec![
            "Alpha Heading",
            "link [[Beta]] [[missing]] [[#Alpha Heading]] [[Same Title]]…"
        ]
    );
    assert_eq!(alpha_note.links.len(), 5);

    let beta_link = &alpha_note.links[0];
    assert_eq!(beta_link.line, 4);
    assert_eq!(beta_link.start_col, 5);
    assert_eq!(beta_link.end_col, 13);
    assert_eq!(beta_link.target, "Beta");
    assert_eq!(beta_link.status, ResolutionStatus::Ok);
    assert_eq!(
        beta_link.target_path.as_deref(),
        Some(beta.display().to_string().as_str())
    );

    assert_eq!(alpha_note.links[1].status, ResolutionStatus::Broken);
    let local = &alpha_note.links[2];
    assert_eq!(local.target, "");
    assert_eq!(local.anchor.as_deref(), Some("Alpha Heading"));
    assert_eq!(local.status, ResolutionStatus::Ok);
    assert_eq!(local.heading_line, Some(3));
    assert_eq!(
        local.target_path.as_deref(),
        Some(alpha.display().to_string().as_str())
    );

    let ambiguous = &alpha_note.links[3];
    assert_eq!(ambiguous.status, ResolutionStatus::Ambiguous);
    assert_eq!(ambiguous.matches.len(), 2);
    let missing_heading = &alpha_note.links[4];
    assert_eq!(missing_heading.status, ResolutionStatus::Ok);
    assert!(missing_heading.heading_missing);
    assert_eq!(missing_heading.heading.as_deref(), Some("Nope"));

    let beta_note = index
        .notes
        .iter()
        .find(|note| note.rel_path == "beta.md")
        .unwrap();
    assert_eq!(
        beta_note
            .backlinks
            .iter()
            .map(|link| (link.source.as_str(), link.line))
            .collect::<Vec<_>>(),
        vec![
            (alpha.canonicalize().unwrap().to_string_lossy().as_ref(), 4),
            (alpha.canonicalize().unwrap().to_string_lossy().as_ref(), 4),
            (
                root.join("delta.md")
                    .canonicalize()
                    .unwrap()
                    .to_string_lossy()
                    .as_ref(),
                2
            ),
        ]
    );
    assert_eq!(
        beta_note
            .backlinks
            .iter()
            .map(|link| (link.line, link.text.as_str()))
            .collect::<Vec<_>>(),
        vec![
            (
                4,
                "link [[Beta]] [[missing]] [[#Alpha Heading]] [[Same Title]] [[Beta#Nope]]"
            ),
            (
                4,
                "link [[Beta]] [[missing]] [[#Alpha Heading]] [[Same Title]] [[Beta#Nope]]"
            ),
            (2, "see [[Beta]]"),
        ]
    );

    assert_eq!(
        index.lookup.stems.get("beta"),
        Some(&vec![beta.canonicalize().unwrap().display().to_string()])
    );
    assert_eq!(
        index.lookup.titles.get("beta note"),
        Some(&vec![beta.canonicalize().unwrap().display().to_string()])
    );
    assert_eq!(index.lookup.titles.get("same title").unwrap().len(), 2);
    assert_eq!(index.stats.collections[0].name, "学习");
    assert_eq!(index.stats.collections[0].notes, 1);
    assert_eq!(index.stats.collections[0].links, 5);
    assert_eq!(index.stats.collections[1].name, "");
    assert_eq!(index.stats.collections[1].notes, 4);

    let alpha_disk = fs::read_to_string(&alpha).unwrap();
    let overlay = LinkIndex::build_with_overlay(
        &root,
        &alpha,
        "# Alpha Edited\n@property collection=\"工作\"\n## New Heading\n[[Beta]]\n",
    )
    .unwrap();
    let edited = overlay
        .notes
        .iter()
        .find(|note| note.rel_path == "alpha.md")
        .unwrap();
    assert_eq!(edited.title, "Alpha Edited");
    assert_eq!(edited.collection.as_deref(), Some("工作"));
    assert_eq!(edited.headings.last().unwrap().text, "New Heading");
    assert_eq!(edited.links.len(), 1);
    assert_eq!(edited.links[0].status, ResolutionStatus::Ok);
    // Overlay is in-memory only: disk and cached index remain untouched.
    assert_eq!(fs::read_to_string(&alpha).unwrap(), alpha_disk);
    let disk_again = LinkIndex::build(&root).unwrap();
    let original = disk_again
        .notes
        .iter()
        .find(|note| note.rel_path == "alpha.md")
        .unwrap();
    assert_eq!(original.title, "Alpha");
    assert_eq!(original.links.len(), 5);

    // A draft path that does not exist on disk can still be indexed as an overlay.
    let draft = root.join("draft.md");
    let draft_index = LinkIndex::build_with_overlay(&root, &draft, "# Draft\n[[Beta]]\n").unwrap();
    let draft_note = draft_index
        .notes
        .iter()
        .find(|note| note.rel_path == "draft.md")
        .unwrap();
    assert_eq!(draft_note.title, "Draft");
    assert_eq!(draft_note.links[0].status, ResolutionStatus::Ok);
    assert!(!draft.exists());

    let outside = dir.path().join("outside.md");
    write(&outside, "# Outside\n");
    assert!(matches!(
        LinkIndex::build_with_overlay(&root, &outside, "# Nope\n"),
        Err(NoteeError::Note { .. })
    ));

    // Multiple overlays (language server with several unsaved buffers) are
    // applied together and still never touch disk.
    let overlays = vec![
        (alpha.clone(), "# Alpha Multi\n[[Beta]]\n".to_string()),
        (
            beta.clone(),
            "@property tag=\"期末\"\n# Beta Multi\n".to_string(),
        ),
    ];
    let multi = LinkIndex::build_with_overlays(&root, &overlays).unwrap();
    let alpha_multi = multi
        .notes
        .iter()
        .find(|note| note.rel_path == "alpha.md")
        .unwrap();
    let beta_multi = multi
        .notes
        .iter()
        .find(|note| note.rel_path == "beta.md")
        .unwrap();
    assert_eq!(alpha_multi.title, "Alpha Multi");
    assert_eq!(alpha_multi.links[0].status, ResolutionStatus::Ok);
    assert_eq!(beta_multi.title, "Beta Multi");
    assert_eq!(beta_multi.tags, vec!["期末"]);
    assert_eq!(fs::read_to_string(&alpha).unwrap(), alpha_disk);
}

#[test]
fn vault_reports_parse_failures_and_legacy_notify_notes() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    write(&root.join(".notee"), "");
    write(&root.join("good.md"), "# Good\n");
    write(
        &root.join("legacy.md"),
        "# Old reminder\n@notify 提醒\n@trigger cron=\"* * * * *\"\n",
    );
    write(&root.join("broken.md"), "# Broken\n@unknown directive\n");

    let vault = Vault::load(root).unwrap();
    assert_eq!(vault.notes().len(), 1);
    assert_eq!(
        vault.warnings().len(),
        2,
        "warnings: {:?}",
        vault.warnings()
    );
    assert!(vault
        .warnings()
        .iter()
        .any(|w| w.contains("legacy.md") && w.contains("@notify")));
    assert!(vault
        .warnings()
        .iter()
        .any(|w| w.contains("broken.md") && w.contains("unknown directive")));

    let index = LinkIndex::build(root).unwrap();
    assert_eq!(index.notes.len(), 1);
    assert_eq!(index.warnings.len(), 2, "warnings: {:?}", index.warnings);
}

#[test]
fn triggers_daemon_surface_vault_parse_warnings() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    write(&root.join(".notee"), "");
    write(
        &root.join("legacy.md"),
        "# Old reminder\n@notify 提醒\n@trigger cron=\"* * * * *\"\n",
    );

    let list = list_triggers(root, now_ms()).unwrap();
    assert!(list.triggers.is_empty());
    assert!(
        list.warnings
            .iter()
            .any(|w| w.contains("legacy.md") && w.contains("@notify")),
        "warnings: {:?}",
        list.warnings
    );

    let report = run_due(root, now_ms(), &schedule_opts()).unwrap();
    assert!(report.fired.is_empty());
    assert!(
        report
            .warnings
            .iter()
            .any(|w| w.contains("legacy.md") && w.contains("@notify")),
        "warnings: {:?}",
        report.warnings
    );
}

#[test]
fn link_index_ignores_links_and_headings_in_code_blocks() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    write(&root.join(".notee"), "");
    write(
        &root.join("note.md"),
        "\
# Title
[[ok]]
```rust
[[ghost]]
# Fake Heading
```
@py
# Fake Py Heading
[[ghost-py]]
@end
    [[indented-ghost]]
    # Indented Heading
[[after]]
# Real
",
    );

    let index = LinkIndex::build(root).unwrap();
    let note = &index.notes[0];
    assert_eq!(
        note.headings
            .iter()
            .map(|h| h.text.as_str())
            .collect::<Vec<_>>(),
        vec!["Title", "Real"]
    );
    assert_eq!(
        note.links
            .iter()
            .map(|l| l.target.as_str())
            .collect::<Vec<_>>(),
        vec!["ok", "after"]
    );
    assert_eq!(index.stats.links, 2);
    assert_eq!(note.preview, vec!["[[ok]]", "[[after]]"]);
}

#[test]
fn parser_and_index_agree_on_indented_code_titles_and_bom_anchors() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    write(&root.join(".notee"), "");
    write(
        &root.join("indented.md"),
        "    ```md\n    # Not Title\n# Real Title\n正文\n",
    );
    let doc = parse_note("    ```md\n    # Not Title\n# Real Title\n").unwrap();
    assert_eq!(doc.title.as_deref(), Some("Real Title"));
    let vault = Vault::load(root).unwrap();
    let indented = vault
        .notes()
        .iter()
        .find(|note| note.rel_path.ends_with("indented.md"))
        .unwrap();
    assert_eq!(indented.title, "Real Title");

    write(
        &root.join("bom.md"),
        "\u{feff}# BOM 标题\n正文\n[[#BOM 标题]]\n```text\n[[ghost]]\n# Fake\n```\n",
    );
    let index = LinkIndex::build(root).unwrap();
    let bom = index
        .notes
        .iter()
        .find(|note| note.rel_path == "bom.md")
        .unwrap();
    assert_eq!(bom.title, "BOM 标题");
    assert_eq!(
        bom.headings
            .iter()
            .map(|h| (h.line, h.text.as_str()))
            .collect::<Vec<_>>(),
        vec![(1, "BOM 标题")]
    );
    assert_eq!(bom.links.len(), 1);
    assert_eq!(bom.links[0].status, ResolutionStatus::Ok);
    assert_eq!(bom.links[0].heading_line, Some(1));
}

#[test]
fn extreme_timeout_returns_invalid_instead_of_panicking() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let note = root.join("note.md");
    write(&note, "# Note\n@py\nprint(\"hi\")\n@end\n");
    let mut opts = run_opts(root, 10.0, &[]);
    opts.timeout = Duration::MAX;
    let err = run_note(&note, &opts).unwrap_err();
    match err {
        NoteeError::Invalid(message) => {
            assert!(message.contains("timeout"), "message: {message}");
        }
        other => panic!("unexpected error: {other:#?}"),
    }
    assert!(!root.join(".state/note.md.json").exists());
}

#[test]
fn explicit_execution_language_stays_with_the_error() {
    use notee_core::{exec::check_note_in, language::Language};

    let dir = tempdir().unwrap();
    let note = dir.path().join("笔记.md");
    let mut opts = check_opts(1.0);
    opts.python = dir.path().join("missing-python").display().to_string();
    for (bytes, kind, zh, en) in [
        (&[0xff][..], "io", "读写错误", "io error"),
        (
            &b"@py\npass\n@end\n"[..],
            "python_not_found",
            "找不到 Python 解释器",
            "python interpreter",
        ),
    ] {
        fs::write(&note, bytes).unwrap();
        let chinese = check_note_in(&note, &opts, Language::Chinese).unwrap_err();
        let english = check_note_in(&note, &opts, Language::English).unwrap_err();
        assert_eq!(chinese.kind(), kind);
        assert_eq!(english.kind(), kind);
        assert!(chinese.to_string().contains(zh));
        assert!(english.to_string().contains(en));
        assert!(std::error::Error::source(&chinese).is_some());
        assert!(std::error::Error::source(&english).is_some());
    }
}

#[test]
fn scheduled_run_skips_note_replaced_after_scan() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    write(
        &root.join("a.md"),
        r##"# First
@trigger cron="* * * * *"
@py
from pathlib import Path
Path("b.md").write_text("# Manual only\n@py\nprint(42)\n@end\n")
@end
"##,
    );
    write(
        &root.join("b.md"),
        "# Second\n@trigger cron=\"* * * * *\"\n",
    );
    let report = run_due(root, now_ms(), &schedule_opts()).unwrap();
    assert_eq!(report.fired.len(), 2);
    assert!(report.fired[0].report.as_ref().unwrap().ok);
    assert!(report.fired[1].error.is_some());
    assert!(!root.join(".state/b.md.json").exists());
    assert_eq!(read_history(root).unwrap().len(), 1);
    assert!(list_triggers(root, now_ms())
        .unwrap()
        .triggers
        .iter()
        .all(|t| t.note != "b.md"));
}

#[cfg(unix)]
#[test]
fn output_preserves_source_through_directory_alias() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let note = root.join("note.md");
    std::os::unix::fs::symlink(root, root.join("alias")).unwrap();
    let source = "# Source\n@output alias/note.md\n";
    write(&note, source);
    let result = run_note(&note, &run_opts(root, 10.0, &[]));
    assert_eq!(fs::read_to_string(&note).unwrap(), source);
    assert!(result.unwrap_err().to_string().contains("overwrite"));
}

#[cfg(unix)]
#[test]
fn output_rechecks_parent_after_execution_and_records_failure() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let note = root.join("note.md");
    let source = "# Source\n@output out/note.md\n@py\nimport os\nos.symlink('.', 'out')\n@end\n";
    write(&note, source);
    let result = run_note(&note, &run_opts(root, 10.0, &[])).unwrap();
    assert_eq!(fs::read_to_string(&note).unwrap(), source);
    assert_eq!(result.status, RunStatus::Error);
    assert!(!result.output_written);
    assert_eq!(read_history(root).unwrap()[0].status, "error");
}
