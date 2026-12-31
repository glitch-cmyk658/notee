use std::fs;
use std::path::{Path, PathBuf};

use notee_core::NoteeError;
use serde::{Deserialize, Serialize};

use crate::workspace;

use super::util::prefixed_warning;

const HEARTBEAT_FILE: &str = "daemon.json";
const HEARTBEAT_VERSION: u32 = 1;
const LOCK_FILE: &str = "daemon.lock";
/// A heartbeat older than this means the daemon is not running.
pub(crate) const HEARTBEAT_FRESH_MS: u64 = 120_000;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub(crate) struct DaemonHeartbeat {
    #[serde(default = "heartbeat_version")]
    pub(super) version: u32,
    #[serde(default)]
    pub(super) pid: u32,
    /// Wall-clock liveness timestamp, refreshed before and after each tick.
    #[serde(default)]
    pub(crate) heartbeat_ms: u64,
    /// Start time of the last fully evaluated tick. Used by a restarted daemon
    /// to catch up missed minutes only after this point.
    #[serde(default)]
    pub(super) evaluated_ms: u64,
}

fn heartbeat_version() -> u32 {
    HEARTBEAT_VERSION
}

pub(crate) fn heartbeat_path(root: &Path) -> PathBuf {
    root.join(".state").join(HEARTBEAT_FILE)
}

pub(crate) fn lock_path(root: &Path) -> PathBuf {
    let root = fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    root.join(".state").join(LOCK_FILE)
}

/// Take this vault's scheduler lock for one tick. If another daemon already
/// owns the vault it owns the minute, so skip the vault rather than running
/// the same triggers twice.
pub(super) fn try_vault_lock(
    root: &Path,
    multi: bool,
    warnings: &mut Vec<String>,
) -> Option<workspace::FileLock> {
    match workspace::try_acquire_file_lock(&lock_path(root)) {
        Ok(Some(lock)) => Some(lock),
        Ok(None) => {
            warnings.push(prefixed_warning(
                root,
                tr!(
                    "另一个 notee daemon 正在处理该库，本次跳过",
                    "Skipping vault already handled by another notee daemon"
                ),
                multi,
            ));
            None
        }
        Err(error) => {
            warnings.push(prefixed_warning(
                root,
                &message!(
                    "无法获取 daemon 锁，本次跳过：{error}",
                    "Skipping vault, cannot acquire daemon lock: {error}"
                ),
                multi,
            ));
            None
        }
    }
}

pub(crate) fn read_heartbeat_at(path: &Path) -> Option<DaemonHeartbeat> {
    let text = fs::read_to_string(path).ok()?;
    let beat: DaemonHeartbeat = serde_json::from_str(&text).ok()?;
    (beat.heartbeat_ms > 0 && beat.version <= HEARTBEAT_VERSION).then_some(beat)
}

pub(super) fn write_heartbeat_at(path: &Path, beat: &DaemonHeartbeat) -> Result<(), NoteeError> {
    let parent = path.parent().ok_or_else(|| {
        NoteeError::Invalid(message!(
            "心跳文件路径无效：{}",
            "invalid heartbeat path: {}",
            path.display()
        ))
    })?;
    fs::create_dir_all(parent)
        .map_err(|source| NoteeError::io(parent.display().to_string(), source))?;
    let text = serde_json::to_string_pretty(beat).map_err(|error| {
        NoteeError::Invalid(message!(
            "序列化守护进程心跳失败：{error}",
            "failed to serialize daemon heartbeat: {error}"
        ))
    })?;
    let tmp = parent.join(format!(".{HEARTBEAT_FILE}.tmp-{}", std::process::id()));
    fs::write(&tmp, format!("{text}\n"))
        .map_err(|source| NoteeError::io(tmp.display().to_string(), source))?;
    if let Err(source) = fs::rename(&tmp, path) {
        let _ = fs::remove_file(&tmp);
        return Err(NoteeError::io(path.display().to_string(), source));
    }
    Ok(())
}

pub(super) fn heartbeat_for(heartbeat_ms: u64, evaluated_ms: u64) -> DaemonHeartbeat {
    DaemonHeartbeat {
        version: HEARTBEAT_VERSION,
        pid: std::process::id(),
        heartbeat_ms,
        evaluated_ms,
    }
}
