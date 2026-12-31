use std::path::Path;
use std::process::Command;

/// Scheduler tests use temporary vaults and must not send real desktop popups.
/// Tests of notification delivery provide their own fake notify-send instead.
pub fn daemon_once(root: &Path) -> Command {
    let config = root.join(".test-config");
    std::fs::create_dir_all(config.join("notee")).unwrap();
    std::fs::write(
        config.join("notee/settings.toml"),
        "[daemon]\nnotifications = \"off\"\n",
    )
    .unwrap();
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_notee"));
    cmd.env("XDG_CONFIG_HOME", config)
        .args(["--lang", "zh-CN", "--root"])
        .arg(root)
        .args(["daemon", "--once"]);
    cmd
}
