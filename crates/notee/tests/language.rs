use std::{fs, path::Path, process::Command};

fn cli(home: &Path) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_notee"));
    cmd.current_dir(home)
        .env("XDG_CONFIG_HOME", home.join("cfg"))
        .env("XDG_STATE_HOME", home.join("state"))
        .env_remove("NOTEE_ROOT")
        .env("LC_ALL", "C.UTF-8");
    cmd
}

fn output(home: &Path, args: &[&str]) -> String {
    let out = cli(home).args(args).output().unwrap();
    assert!(out.status.success(), "{out:?}");
    String::from_utf8(out.stdout).unwrap()
}

#[test]
fn help_and_commands_follow_settings_and_global_overrides() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    fs::create_dir_all(home.join("cfg/notee")).unwrap();
    let settings = home.join("cfg/notee/settings.toml");
    fs::write(&settings, "language = 'zh-CN'").unwrap();
    assert!(output(home, &["help", "remind"]).contains("取消提醒"));
    assert!(output(home, &["--lang=en", "--help"]).contains("without a subcommand"));
    assert!(output(home, &["search", "--lang", "auto", "--help"]).contains("Full-text search"));
    assert!(output(home, &["--root", ".", "history"]).contains("暂无执行历史"));
    assert!(output(home, &["--root", ".", "history", "--lang", "en"]).contains("No run history"));
    let zh = output(home, &["--root", ".", "doctor"]);
    assert!(zh.contains("配置  ") && zh.contains("笔记库  "), "{zh}");
    let json = output(home, &["--root", ".", "doctor", "--json"]);
    assert!(json.contains(r#""name":"vault""#));
    fs::write(&settings, "language = 'en'").unwrap();
    assert!(output(home, &["--root", ".", "search", "missing"]).contains("No matching notes"));
    assert!(output(home, &["--root", ".", "triggers"]).contains("no heartbeat"));
    assert!(output(home, &["--root", ".", "doctor"]).contains("Errors: 0"));
    let bad = cli(home)
        .args(["remind", "26:00", "test"])
        .output()
        .unwrap();
    assert_eq!(bad.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&bad.stderr).contains("Invalid time"));
}

#[test]
fn reminder_display_changes_without_rewriting_data_or_json() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let added = output(home, &["remind", "每天", "08:00", "中文原文"]);
    assert!(added.contains("Daily 08:00 中文原文"), "{added}");
    assert!(output(home, &["remind", "--lang", "zh-CN"]).contains("每天 08:00  中文原文"));
    let en = output(home, &["remind", "--json", "--lang", "en"]);
    let zh = output(home, &["remind", "--json", "--lang", "zh-CN"]);
    assert_eq!(en, zh);
    assert!(en.contains("每天 08:00"));
}

#[cfg(unix)]
#[test]
fn english_notifications_preserve_user_text() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let send = home.join("notify-send");
    fs::write(&send, "#!/bin/sh\nprintf '%s\\n' \"$@\" > log\n").unwrap();
    fs::set_permissions(&send, fs::Permissions::from_mode(0o755)).unwrap();
    fs::write(home.join("a.md"), "# 原文\n@trigger at 17:00\n").unwrap();
    let out = cli(home)
        .env("PATH", format!("{}:/usr/bin:/bin", home.display()))
        .args([
            "--root", ".", "run", "a.md", "--notify", "--lang", "en", "--json",
        ])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    assert!(fs::read_to_string(home.join("log"))
        .unwrap()
        .contains("原文\nReminder · at 17:00"));
}

#[test]
fn links_distinguishes_unfiled_notes_from_named_collections() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    fs::write(home.join("a.md"), "# Unfiled").unwrap();
    for (file, name) in [("b.md", "[Inbox]"), ("c.md", "[[Inbox]]")] {
        fs::write(
            home.join(file),
            format!("@property collection=\"{name}\"\n# Named"),
        )
        .unwrap();
    }
    let links = output(home, &["--root", ".", "links", "--lang", "en"]);
    for name in ["[Inbox]", "[[Inbox]]", "[[[Inbox]]]"] {
        assert!(links.contains(&format!("  {name}  Notes 1")), "{links}");
    }
}

#[test]
fn strict_commands_localize_only_the_first_parse_error() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let note = home.join("中文.md");
    let source = "# 🙂\r\n@trigger at 25:99\r\n@unknown\r\n";
    fs::write(&note, source).unwrap();
    for command in ["check", "inspect", "run"] {
        for (lang, reason) in [
            ("en", "invalid time `25:99` (expected HH:MM)"),
            ("zh-CN", "无效时间 `25:99`（格式应为 HH:MM）"),
        ] {
            let mut cmd = cli(home);
            cmd.args(["--root", ".", "--lang", lang, command, "中文.md"]);
            let message = format!("{}:2: {reason}", note.canonicalize().unwrap().display());
            let plain = cmd.output().unwrap();
            assert_eq!(plain.status.code(), Some(1));
            assert!(
                String::from_utf8_lossy(&plain.stderr).contains(&message),
                "{plain:?}"
            );
            let json = cmd.arg("--json").output().unwrap();
            assert_eq!(json.status.code(), Some(1));
            assert_eq!(
                serde_json::from_slice::<serde_json::Value>(&json.stdout).unwrap(),
                serde_json::json!({"command":command,"ok":false,"error":{"kind":"parse","message":message}})
            );
        }
    }
    assert_eq!(fs::read_to_string(note).unwrap(), source);
}

#[test]
fn low_level_errors_keep_their_kind_and_context_in_both_languages() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    fs::write(home.join("input.md"), "@input who\n").unwrap();
    fs::write(home.join("run.md"), "@py\nprint(1)\n@end\n").unwrap();
    fs::write(home.join("bytes.md"), [0xff]).unwrap();
    fs::write(
        home.join("self.md"),
        "@output self.md\n@py\nprint(1)\n@end\n",
    )
    .unwrap();
    let cases: &[(&[&str], &str, &str, &str)] = &[
        (
            &["check", "丢失.md"],
            "note",
            "丢失.md: 无法打开笔记",
            "丢失.md: cannot open note",
        ),
        (&["inspect", "bytes.md"], "io", "读写错误", "io error"),
        (
            &["run", "input.md"],
            "input",
            "缺少必填输入：who",
            "missing required input: who",
        ),
        (
            &["run", "input.md", "--input", "bad"],
            "input",
            "--input 应为 KEY=VALUE",
            "--input expects KEY=VALUE",
        ),
        (
            &["run", "self.md"],
            "invalid",
            "不能覆盖笔记本身",
            "must not overwrite the note itself",
        ),
        (
            &["check", "run.md", "--python", "./no-python"],
            "python_not_found",
            "找不到 Python 解释器 `./no-python`",
            "Python interpreter `./no-python` not found",
        ),
        (
            &["search", "--regex", "["],
            "invalid",
            "正则表达式 `[` 无效",
            "invalid regex `[`",
        ),
        (
            &["run", "run.md", "--timeout", "0"],
            "invalid",
            "必须是正数",
            "must be a positive number",
        ),
    ];
    for &(args, kind, zh, en) in cases {
        for (lang, expected) in [("zh-CN", zh), ("en", en)] {
            let out = cli(home)
                .args(["--lang", lang, "--root", ".", "--json"])
                .args(args)
                .output()
                .unwrap();
            assert_eq!(out.status.code(), Some(1), "{args:?}: {out:?}");
            let value: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
            assert_eq!(value["error"]["kind"], kind, "{args:?}: {value}");
            assert!(
                value["error"]["message"]
                    .as_str()
                    .unwrap()
                    .contains(expected),
                "{args:?}: {value}"
            );
        }
    }
}

#[test]
fn trigger_warnings_localize_nested_diagnostics_and_keep_status() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    fs::write(home.join("bad.md"), "# Header\n@unknown\n").unwrap();
    fs::write(home.join("task.md"), "@input who\n@trigger at 09:00\n").unwrap();
    for (lang, warning, message) in [
        (
            "en",
            "bad.md, skipped (line 2: unknown directive",
            "Missing @input defaults: who",
        ),
        (
            "zh-CN",
            "bad.md（第 2 行：未知指令",
            "缺少带默认值的 @input: who",
        ),
    ] {
        let json = output(home, &["--lang", lang, "--root", ".", "triggers", "--json"]);
        let value: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert!(
            value["warnings"][0].as_str().unwrap().contains(warning),
            "{json}"
        );
        assert_eq!(value["triggers"][0]["status"], "disabled");
        assert_eq!(value["triggers"][0]["message"], message);
    }
}

#[test]
fn runtime_errors_translate_the_summary_and_preserve_python_stderr() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    fs::write(
        home.join("run.md"),
        "@py\nraise RuntimeError('原文')\n@end\n",
    )
    .unwrap();
    for (lang, summary) in [
        ("zh-CN", "Python 退出，状态码为 1"),
        ("en", "Python exited with status 1"),
    ] {
        let out = cli(home)
            .args(["--lang", lang, "--json", "run", "run.md"])
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(1));
        let value: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(value["error"], summary);
        assert_eq!(value["exit_code"], 1);
        assert!(value["stderr"]
            .as_str()
            .unwrap()
            .contains("RuntimeError: 原文"));
    }
}

#[test]
fn history_and_triggers_localize_labels_without_rewriting_records() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(
        root.join("task.md"),
        "@trigger at 07:00\n@py\nraise SystemExit(7)\n@end\n",
    )
    .unwrap();
    let failed = cli(root)
        .args(["--root", ".", "--lang=en", "run", "task.md"])
        .output()
        .unwrap();
    assert!(!failed.status.success());
    let path = root.join(".state/history.jsonl");
    let original = fs::read(&path).unwrap();
    let mut record: serde_json::Value = serde_json::from_slice(&original).unwrap();
    assert_eq!(record["status"], "error");
    let error = record["error"].as_str().unwrap().to_owned();
    for (lang, armed, last) in [
        ("zh-CN", "已启用", "失败（手动）"),
        ("en", "armed", "error (manual)"),
    ] {
        let list = output(root, &["--root", ".", "--lang", lang, "triggers"]);
        assert!(list.contains(armed) && list.contains(last), "{list}");
        let json = output(root, &["--root", ".", "--lang", lang, "triggers", "--json"]);
        let value: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(value["triggers"][0]["status"], "armed");
    }
    assert_eq!(fs::read(&path).unwrap(), original);

    for (status, label) in [
        ("error", "失败"),
        ("timeout", "超时"),
        ("ok", "成功"),
        ("future", "future"),
    ] {
        record["status"] = status.into();
        let stored = format!("{record}\n");
        fs::write(&path, &stored).unwrap();
        for (lang, expected) in [("zh-CN", label), ("en", status)] {
            let line = output(root, &["--root", ".", "--lang", lang, "history"]);
            assert!(
                line.contains(&format!("  {expected}  ")) && line.contains(&error),
                "{line}"
            );
            let json = output(root, &["--root", ".", "--lang", lang, "history", "--json"]);
            let value: serde_json::Value = serde_json::from_str(&json).unwrap();
            assert_eq!(value["entries"][0], record);
        }
        assert_eq!(fs::read_to_string(&path).unwrap(), stored);
    }
}
