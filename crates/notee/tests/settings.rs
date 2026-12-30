use std::fs;
use std::process::Command;

#[test]
fn global_timeout_cli_override_and_invalid_settings_recovery() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let config = root.join("xdg/notee/settings.toml");
    fs::create_dir_all(config.parent().unwrap()).unwrap();
    fs::write(
        root.join("note.md"),
        "@py\nimport time\ntime.sleep(0.15)\nprint('ok')\n@end\n",
    )
    .unwrap();
    let cli = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_notee"))
            .env("HOME", root)
            .env("XDG_CONFIG_HOME", root.join("xdg"))
            .current_dir(root)
            .args(args)
            .output()
            .unwrap()
    };
    fs::write(&config, "[execution]\ntimeout_secs = 0.01").unwrap();
    let out = cli(&["run", "note.md", "--json"]);
    assert!(!out.status.success());
    assert!(
        String::from_utf8_lossy(&out.stdout).contains("timed out"),
        "{out:?}"
    );
    assert!(cli(&["run", "note.md", "--timeout", "5"]).status.success());
    for bad in [
        "[",
        "typo = 1",
        "[daemon]\nnotifications = \"sometimes\"",
        "[lsp]\npython = 1",
        "[tui]\neditor = []",
        "[execution]\ntimeout_secs = nan",
    ] {
        fs::write(&config, bad).unwrap();
        let out = cli(&["check", "note.md", "--json"]);
        assert!(!out.status.success(), "{bad}");
        let json: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(json["error"]["kind"], "invalid");
        assert!(json["error"]["message"]
            .as_str()
            .unwrap()
            .contains("settings.toml"));
        assert_eq!(fs::read_to_string(&config).unwrap(), bad);
    }
    fs::write(&config, "[execution]\ntimeout_secs = 5").unwrap();
    assert!(cli(&["check", "note.md"]).status.success());
}

#[test]
fn workspace_settings_follow_note_and_daemon_isolates_invalid_workspace() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let cli = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_notee"))
            .env("HOME", home)
            .env_remove("XDG_CONFIG_HOME")
            .env_remove("XDG_STATE_HOME")
            .env_remove("NOTEE_ROOT")
            .current_dir(home)
            .args(args)
            .output()
            .unwrap()
    };
    for name in ["one", "two"] {
        fs::create_dir_all(home.join(name).join("sub")).unwrap();
        assert!(cli(&["workspace", "add", name]).status.success());
    }
    let registry = home.join(".config/notee/config.json");
    let before = fs::read(&registry).unwrap();
    let local = home.join("one/.notee.toml");
    fs::write(&local, "[execution]\ntimeout_secs = 0").unwrap();
    fs::write(home.join("one/sub/n.md"), "# example").unwrap();
    let out = cli(&["check", "one/sub/n.md"]);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("one/.notee.toml"));
    assert!(cli(&["check", "one/sub/n.md", "--timeout", "5"])
        .status
        .success());
    let out = cli(&["daemon", "--once", "--json"]);
    assert!(out.status.success(), "{out:?}");
    let json: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(json["roots"].as_array().unwrap().len(), 2);
    assert!(json["warnings"].to_string().contains("one/.notee.toml"));
    fs::write(&local, "[execution]\ntimeout_secs = 2").unwrap();
    assert!(cli(&["check", "one/sub/n.md"]).status.success());
    assert_eq!(fs::read(&registry).unwrap(), before);
    assert!(home.join("one/.notee").is_file());
}

#[cfg(unix)]
#[test]
fn daemon_filters_only_notifications_even_with_explicit_timeout() {
    use std::os::unix::fs::PermissionsExt;
    for (policy, count) in [("all", 3), ("failures", 1), ("off", 0)] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        fs::create_dir(root.join("notee")).unwrap();
        fs::write(
            root.join("notee/settings.toml"),
            format!("[daemon]\nnotifications = \"{policy}\""),
        )
        .unwrap();
        let fake = root.join("notify-send");
        fs::write(&fake, "#!/bin/sh\necho \"$4\" >> \"$HOME/sent\"\n").unwrap();
        fs::set_permissions(&fake, fs::Permissions::from_mode(0o755)).unwrap();
        fs::write(root.join("sent"), "").unwrap();
        for (title, body) in [
            ("Reminder", ""),
            ("Success", "@py\nprint(1)\n@end"),
            ("Failure", "@py\nraise ValueError()\n@end"),
        ] {
            fs::write(
                root.join(format!("{title}.md")),
                format!("# {title}\n@trigger cron=\"* * * * *\"\n{body}\n"),
            )
            .unwrap();
        }
        let out = Command::new(env!("CARGO_BIN_EXE_notee"))
            .env("HOME", root)
            .env("XDG_CONFIG_HOME", root)
            .env(
                "PATH",
                format!("{}:{}", root.display(), std::env::var("PATH").unwrap()),
            )
            .arg("--root")
            .arg(root)
            .args(["daemon", "--once", "--json", "--timeout", "5"])
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        let json: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(json["fired"].as_array().unwrap().len(), 3, "{json}");
        let sent = fs::read_to_string(root.join("sent")).unwrap();
        assert_eq!(sent.lines().count(), count, "{policy}: {sent}");
        if policy == "failures" {
            assert_eq!(sent.trim(), "Failure");
        }
    }
}

#[cfg(unix)]
#[test]
#[ignore = "waits for the next real minute"]
fn daemon_reloads_notifications_each_minute() {
    use std::os::unix::fs::PermissionsExt;
    use std::time::{Duration, Instant};

    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::create_dir(root.join("notee")).unwrap();
    let settings = root.join("notee/settings.toml");
    fs::write(&settings, "[daemon]\nnotifications = \"off\"").unwrap();
    fs::write(
        root.join("test.md"),
        "# Scheduled\n@trigger cron=\"* * * * *\"\n",
    )
    .unwrap();
    let fake = root.join("notify-send");
    fs::write(&fake, "#!/bin/sh\necho sent >> \"$HOME/log\"\n").unwrap();
    fs::set_permissions(&fake, fs::Permissions::from_mode(0o755)).unwrap();
    let events = root.join("events");
    let log = root.join("log");
    let mut child = Command::new(env!("CARGO_BIN_EXE_notee"))
        .env("HOME", root)
        .env("XDG_CONFIG_HOME", root)
        .env("XDG_STATE_HOME", root)
        .env("PATH", root)
        .arg("--root")
        .arg(root)
        .args(["daemon", "--json", "--timeout", "5"])
        .stdout(fs::File::create(&events).unwrap())
        .spawn()
        .unwrap();
    let mut changed = false;
    let deadline = Instant::now() + Duration::from_secs(70);
    while Instant::now() < deadline {
        if log.exists() {
            break;
        }
        if !changed && fs::read_to_string(&events).is_ok_and(|s| s.contains("\"event\":\"run\"")) {
            // A run event is emitted after the notification decision.
            if log.exists() {
                break;
            }
            changed = fs::write(&settings, "[daemon]\nnotifications = \"all\"").is_ok();
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let _ = child.kill();
    child.wait().unwrap();
    assert!(changed, "expected a silent first run");
    assert!(log.exists(), "no notification after enabling notifications");
}
