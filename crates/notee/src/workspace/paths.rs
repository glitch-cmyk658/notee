use std::env;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use notee_core::NoteeError;

pub fn home_dir() -> Result<PathBuf, NoteeError> {
    env::var_os("HOME")
        .filter(|home| !home.is_empty())
        .map(PathBuf::from)
        .ok_or_else(|| {
            NoteeError::Invalid(message!(
                "未设置 HOME，无法定位 NoteE 工作区登记表",
                "HOME is not set; cannot locate the NoteE workspace registry"
            ))
        })
}

pub(super) fn xdg_path(value: Option<&OsStr>, home: &Path, fallback: &str, name: &str) -> PathBuf {
    let base = value
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .unwrap_or_else(|| home.join(fallback));
    base.join("notee").join(name)
}

pub fn default_config_path() -> Result<PathBuf, NoteeError> {
    let home = home_dir()?;
    Ok(xdg_path(
        env::var_os("XDG_CONFIG_HOME").as_deref(),
        &home,
        ".config",
        "config.json",
    ))
}

pub fn default_state_path() -> Result<PathBuf, NoteeError> {
    Ok(default_state_dir()?.join("state.json"))
}

pub fn default_state_dir() -> Result<PathBuf, NoteeError> {
    let home = home_dir()?;
    let base = env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .unwrap_or_else(|| home.join(".local/state"));
    Ok(base.join("notee"))
}
