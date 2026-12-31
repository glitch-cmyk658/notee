use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use notee_core::NoteeError;
use serde::Serialize;

pub(crate) struct FileLock {
    _file: fs::File,
}

pub(crate) fn lock_path_for(path: &Path) -> PathBuf {
    let mut name = path
        .file_name()
        .map(|name| name.to_os_string())
        .unwrap_or_default();
    name.push(".lock");
    path.with_file_name(name)
}

pub(crate) fn acquire_file_lock(path: &Path) -> Result<FileLock, NoteeError> {
    let parent = path.parent().ok_or_else(|| {
        NoteeError::Invalid(message!(
            "工作区路径无效：{}",
            "invalid workspace path: {}",
            path.display()
        ))
    })?;
    fs::create_dir_all(parent)
        .map_err(|source| NoteeError::io(parent.display().to_string(), source))?;
    let file = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(path)
        .map_err(|source| NoteeError::io(path.display().to_string(), source))?;
    #[cfg(unix)]
    {
        use std::os::unix::io::AsRawFd;
        let rc = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX) };
        if rc != 0 {
            return Err(NoteeError::io(
                path.display().to_string(),
                std::io::Error::last_os_error(),
            ));
        }
    }
    Ok(FileLock { _file: file })
}

/// Try to take the same exclusive lock without blocking. Returns `Ok(None)`
/// when another process already holds it.
pub(crate) fn try_acquire_file_lock(path: &Path) -> Result<Option<FileLock>, NoteeError> {
    let parent = path.parent().ok_or_else(|| {
        NoteeError::Invalid(message!(
            "工作区路径无效：{}",
            "invalid workspace path: {}",
            path.display()
        ))
    })?;
    fs::create_dir_all(parent)
        .map_err(|source| NoteeError::io(parent.display().to_string(), source))?;
    let file = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(path)
        .map_err(|source| NoteeError::io(path.display().to_string(), source))?;
    #[cfg(unix)]
    {
        use std::os::unix::io::AsRawFd;
        let rc = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
        if rc != 0 {
            let error = std::io::Error::last_os_error();
            if error.kind() == std::io::ErrorKind::WouldBlock
                || error.raw_os_error() == Some(libc::EWOULDBLOCK)
            {
                return Ok(None);
            }
            return Err(NoteeError::io(path.display().to_string(), error));
        }
    }
    Ok(Some(FileLock { _file: file }))
}

pub(crate) fn atomic_write_json<T: Serialize>(path: &Path, value: &T) -> Result<(), NoteeError> {
    let parent = path.parent().ok_or_else(|| {
        NoteeError::Invalid(message!(
            "工作区路径无效：{}",
            "invalid workspace path: {}",
            path.display()
        ))
    })?;
    fs::create_dir_all(parent)
        .map_err(|source| NoteeError::io(parent.display().to_string(), source))?;
    let text = serde_json::to_string_pretty(value).map_err(|e| {
        NoteeError::Invalid(message!(
            "序列化工作区文件 {} 失败：{e}",
            "failed to serialize workspace file {}: {e}",
            path.display()
        ))
    })?;
    let tmp = parent.join(format!(".notee.tmp-{}", std::process::id()));
    fs::write(&tmp, format!("{text}\n"))
        .map_err(|source| NoteeError::io(tmp.display().to_string(), source))?;
    if let Err(source) = fs::rename(&tmp, path) {
        let _ = fs::remove_file(&tmp);
        return Err(NoteeError::io(path.display().to_string(), source));
    }
    Ok(())
}

pub(super) fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as u64)
        .unwrap_or(0)
}
