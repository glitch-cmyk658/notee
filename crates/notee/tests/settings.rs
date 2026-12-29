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
