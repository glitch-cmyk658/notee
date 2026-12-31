//! Only the short read/modify/rename sections hold the per-note lock.
use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::{Attempt, AttemptStatus, Snapshot, Success, LIMIT, VERSION};
use crate::exec::atomic_write;
use crate::language::Language;

const MAX_BYTES: usize = 512 * 1024;

#[derive(Serialize, Deserialize)]
pub(super) struct Cache {
    pub version: u32,
    pub note: String,
    pub generation: u64,
    pub last_success: Option<Success>,
    pub snapshot: Option<Snapshot>,
    pub last_attempt: Attempt,
}

pub(super) struct Entry {
    root: PathBuf,
    pub note: String,
    key: String,
    lang: Language,
}

impl Entry {
    pub fn new(root: &Path, relative: &Path, lang: Language) -> io::Result<Self> {
        let note = relative.to_str().ok_or_else(|| {
            io::Error::other(lang.text("笔记路径不是 UTF-8", "Note path is not UTF-8"))
        })?;
        Ok(Self {
            root: root.to_owned(),
            note: note.into(),
            key: format!("{:x}", Sha256::digest(note.as_bytes())),
            lang,
        })
    }

    fn path(&self, create: bool) -> io::Result<PathBuf> {
        let mut dir = self.root.clone();
        for part in [".state", "rendered", "v1"] {
            dir.push(part);
            if create {
                match fs::create_dir(&dir) {
                    Err(e) if e.kind() != io::ErrorKind::AlreadyExists => return Err(e),
                    _ => {}
                }
            }
            if !fs::symlink_metadata(&dir)?.is_dir() {
                return Err(io::Error::other(
                    self.lang
                        .text("预览目录不是普通目录", "Expected a real preview directory"),
                ));
            }
        }
        Ok(dir.join(format!("{}.cache", self.key)))
    }

    fn open(&self, path: &Path, lock: bool) -> io::Result<File> {
        let mut options = OpenOptions::new();
        options.read(true).write(lock).create(lock);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
        }
        let file = options.open(path)?;
        if !file.metadata()?.is_file() {
            return Err(io::Error::other(
                self.lang
                    .text("预览路径不是普通文件", "Expected a regular preview file"),
            ));
        }
        Ok(file)
    }

    fn invalid(&self) -> io::Error {
        io::Error::new(
            io::ErrorKind::InvalidData,
            self.lang
                .text("预览文件损坏或过大", "Invalid or oversized preview file"),
        )
    }

    fn load(&self) -> io::Result<Cache> {
        let file = self.open(&self.path(false)?, false)?;
        let mut bytes = Vec::new();
        file.take(MAX_BYTES as u64 + 1).read_to_end(&mut bytes)?;
        if bytes.len() > MAX_BYTES {
            return Err(self.invalid());
        }
        let cache: Cache = serde_json::from_slice(&bytes).map_err(|_| self.invalid())?;
        if cache.version != VERSION || cache.note != self.note {
            return Err(io::Error::other(self.lang.text(
                "预览版本或笔记路径不匹配",
                "Preview version or note path mismatch",
            )));
        }
        if cache.last_success.is_some() != cache.snapshot.is_some()
            || (cache.last_attempt.status == AttemptStatus::Ok && cache.last_success.is_none())
            || cache
                .last_success
                .as_ref()
                .is_some_and(|s| s.stdout.len() > LIMIT)
            || cache.last_attempt.error.len() > LIMIT
            || cache.snapshot.as_ref().is_some_and(|s| !s.valid())
        {
            return Err(self.invalid());
        }
        Ok(cache)
    }

    pub fn read(&self) -> io::Result<Option<Cache>> {
        match self.load() {
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            result => result.map(Some),
        }
    }

    pub fn update(&self, change: impl FnOnce(Option<Cache>) -> Option<Cache>) -> io::Result<()> {
        let path = self.path(true)?;
        let lock = self.open(&path.with_extension("lock"), true)?;
        // Cache contention must not stall the scheduler or an explicit run.
        let start = Instant::now();
        loop {
            match lock.try_lock() {
                Ok(()) => break,
                Err(TryLockError::Error(error)) => return Err(error),
                Err(TryLockError::WouldBlock) if start.elapsed() < Duration::from_millis(100) => {
                    std::thread::sleep(Duration::from_millis(2));
                }
                Err(TryLockError::WouldBlock) => {
                    return Err(io::Error::other(
                        self.lang.text("预览文件正忙", "Preview file is busy"),
                    ))
                }
            }
        }
        // A new execution can replace a corrupt preview. Reading never repairs it.
        let old = match self.read() {
            Err(e) if e.kind() == io::ErrorKind::InvalidData => None,
            result => result?,
        };
        if let Some(cache) = change(old) {
            let bytes = serde_json::to_vec(&cache).map_err(|_| self.invalid())?;
            if bytes.len() > MAX_BYTES {
                return Err(self.invalid());
            }
            atomic_write(&path, &bytes)?;
        }
        Ok(())
    }
}
