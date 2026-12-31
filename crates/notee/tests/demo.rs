use std::{fs, path::Path, process::Command};
use tempfile::tempdir;

fn cli(dir: &Path) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_notee"));
    cmd.current_dir(dir)
        .env("LC_ALL", "zh_CN.UTF-8")
        .env("XDG_CONFIG_HOME", dir.join("config"))
        .env("NOTEE_ROOT", dir);
    cmd
}

#[test]
fn demo_is_self_contained_and_editable() {
    let tmp = tempdir().unwrap();
    let dir = tmp.path();
    fs::write(dir.join(".notee"), "").unwrap();
    fs::write(
        dir.join("other.md"),
        "@property collection=\"任务\" status=\"todo\"",
    )
    .unwrap();
    let out = cli(dir).args(["demo", "--json"]).output().unwrap();
    assert!(out.status.success(), "{out:?}");
    let json: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(json["command"], "demo");
    assert_eq!(json["stdout"], "还有 2 项待办\n- 录制演示\n- 发布新版本\n");
    let task = dir.join("notee-demo/demo.md");
    fs::write(
        &task,
        fs::read_to_string(&task).unwrap().replace("todo", "done"),
    )
    .unwrap();
    let out = cli(dir)
        .args(["run", "notee-demo/board.md"])
        .output()
        .unwrap();
    assert!(out.status.success());
    assert_eq!(out.stdout, "还有 1 项待办\n- 发布新版本\n".as_bytes());
    assert!(!dir.join("config/notee/config.json").exists());
    assert!(!dir.join(".state").exists());
}

#[test]
fn demo_never_reuses_an_existing_path() {
    let tmp = tempdir().unwrap();
    let dir = tmp.path();
    let root = dir.join("notee-demo");
    fs::create_dir(&root).unwrap();
    let board = root.join("board.md");
    let code = "@py\nopen('ran', 'w').close()\n@end\n";
    fs::write(&board, code).unwrap();
    let out = cli(dir).arg("demo").output().unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("notee run notee-demo/board.md"));
    assert_eq!(fs::read_to_string(board).unwrap(), code);
    assert_eq!(fs::read_dir(root).unwrap().count(), 1);
}

#[cfg(unix)]
#[test]
fn demo_refuses_symlink_and_explicit_root() {
    let tmp = tempdir().unwrap();
    let dir = tmp.path();
    let out = cli(dir).args(["--root", ".", "demo"]).output().unwrap();
    assert_eq!(out.status.code(), Some(1));
    std::os::unix::fs::symlink(".", dir.join("notee-demo")).unwrap();
    let out = cli(dir).arg("demo").output().unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(fs::read_dir(dir).unwrap().count(), 1);
}

#[test]
fn language_precedence_and_english_board() {
    for (all, messages, lang, setting, flag, english) in [
        ("C", "zh_CN", "zh_CN", None, None, true),
        ("", "zh-TW", "en_US", None, None, false),
        ("", "", "zh_CN.UTF-8", Some("auto"), None, false),
        ("", "", "", None, None, true),
        ("zh_CN", "", "", Some("en"), None, true),
        ("C", "", "", Some("zh-CN"), None, false),
        ("C", "", "", Some("en"), Some("zh-CN"), false),
        ("C", "", "", Some("zh-CN"), Some("auto"), true),
    ] {
        let tmp = tempdir().unwrap();
        let dir = tmp.path();
        let mut cmd = cli(dir);
        cmd.env("LC_ALL", all)
            .env("LC_MESSAGES", messages)
            .env("LANG", lang);
        if let Some(value) = setting {
            fs::create_dir_all(dir.join("config/notee")).unwrap();
            fs::write(
                dir.join("config/notee/settings.toml"),
                format!("language = \"{value}\""),
            )
            .unwrap();
        }
        if let Some(value) = flag {
            cmd.args(["--lang", value]);
        }
        let out = cmd.args(["demo", "--json"]).output().unwrap();
        assert!(out.status.success(), "{out:?}");
        let json: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(
            json["stdout"],
            if english {
                "Open tasks: 2\n- Record the demo\n- Publish the next release\n"
            } else {
                "还有 2 项待办\n- 录制演示\n- 发布新版本\n"
            }
        );
    }
}

#[test]
fn invalid_language_does_not_create_demo() {
    let tmp = tempdir().unwrap();
    let dir = tmp.path();
    let out = cli(dir).args(["demo", "--lang", "fr"]).output().unwrap();
    assert_eq!(out.status.code(), Some(2));
    fs::create_dir_all(dir.join("config/notee")).unwrap();
    fs::write(dir.join("config/notee/settings.toml"), "language = \"fr\"").unwrap();
    let out = cli(dir).arg("demo").output().unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("settings.toml"));
    assert!(!dir.join("notee-demo").exists());
}
