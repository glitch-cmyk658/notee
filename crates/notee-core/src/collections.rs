//! Explicit collection declarations stored alongside a vault.
//!
//! Collections are normally derived from notes' `@property collection="..."`
//! metadata. To let a collection exist before it has any notes (created from
//! the TUI), a vault may also keep a small list of explicitly declared
//! collection names in `<vault>/.notee-collections.json`. Notes remain the
//! authoritative source for collections that have notes; this file only adds
//! empty collections (and keeps a collection name around even if its last note
//! is removed or edited).

use std::collections::BTreeSet;
use std::fs::{self, OpenOptions};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::NoteeError;
use crate::language::{diagnostics, localized, Language};

pub const COLLECTIONS_FILE: &str = ".notee-collections.json";
pub const COLLECTIONS_FORMAT_VERSION: u32 = 1;
pub const MAX_COLLECTION_NAME_CHARS: usize = 60;
const COLLECTIONS_LOCK_FILE: &str = "collections.lock";

/// Reserved tab name for notes without `@property collection`.
pub const INBOX_COLLECTION_NAME: &str = "未收纳";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CollectionList {
    #[serde(default = "default_version")]
    pub version: u32,
    #[serde(default)]
    pub collections: Vec<String>,
}

fn default_version() -> u32 {
    COLLECTIONS_FORMAT_VERSION
}

/// Path of the explicit collection list for a vault root.
pub fn collections_path(root: &Path) -> PathBuf {
    root.join(COLLECTIONS_FILE)
}

/// Trim and validate a collection name entered by the user.
pub fn normalize_collection_name(raw: &str) -> Result<String, NoteeError> {
    normalize_collection_name_in(raw, diagnostics(Language::Chinese))
}

pub fn normalize_collection_name_in(raw: &str, language: Language) -> Result<String, NoteeError> {
    let name = raw.trim();
    if name.is_empty() {
        return Err(NoteeError::Invalid(localized!(
            language,
            "合集名不能为空",
            "Collection name cannot be empty"
        )));
    }
    if name == INBOX_COLLECTION_NAME {
        return Err(NoteeError::Invalid(localized!(
            language,
            "「{INBOX_COLLECTION_NAME}」是保留名称，不能用作合集名",
            "“{INBOX_COLLECTION_NAME}” is a reserved collection name"
        )));
    }
    if name.chars().any(|ch| ch.is_control()) {
        return Err(NoteeError::Invalid(localized!(
            language,
            "合集名不能包含换行或控制字符",
            "Collection name cannot contain line breaks or control characters"
        )));
    }
    if name.chars().count() > MAX_COLLECTION_NAME_CHARS {
        return Err(NoteeError::Invalid(localized!(
            language,
            "合集名太长（最多 {MAX_COLLECTION_NAME_CHARS} 个字符）",
            "Collection name is too long (max {MAX_COLLECTION_NAME_CHARS} characters)"
        )));
    }
    Ok(name.to_string())
}

fn clean_names(names: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut unique = BTreeSet::new();
    for raw in names {
        let name = raw.trim();
        if !name.is_empty()
            && name != INBOX_COLLECTION_NAME
            && !name.chars().any(|ch| ch.is_control())
        {
            unique.insert(name.to_string());
        }
    }
    unique.into_iter().collect()
}

/// Read explicitly declared collection names for a vault.
///
/// A missing file means no explicit collections. A corrupt file or a newer
/// format version is reported instead of silently discarding the list.
pub fn load_declared_collections(root: &Path) -> Result<Vec<String>, NoteeError> {
    let path = collections_path(root);
    let text = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(source) if source.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(source) => return Err(NoteeError::io(COLLECTIONS_FILE, source)),
    };
    if text.trim().is_empty() {
        return Ok(Vec::new());
    }
    let list: CollectionList = serde_json::from_str(&text).map_err(|error| {
        NoteeError::Invalid(localized!(
            diagnostics(Language::Chinese),
            "合集清单 {COLLECTIONS_FILE} 损坏：{error}",
            "Corrupt collection manifest {COLLECTIONS_FILE}: {error}"
        ))
    })?;
    if list.version > COLLECTIONS_FORMAT_VERSION {
        return Err(NoteeError::Invalid(localized!(
            diagnostics(Language::Chinese),
            "合集清单 {COLLECTIONS_FILE} 版本 {} 太新（当前支持 {}）",
            "Collection manifest {COLLECTIONS_FILE} version {} is too new (supported version: {})",
            list.version,
            COLLECTIONS_FORMAT_VERSION
        )));
    }
    Ok(clean_names(list.collections))
}

struct CollectionsLock {
    _file: fs::File,
}

/// Serialize read-modify-write updates from TUI/quick instances so two
/// concurrent creations cannot lose one another's collection name.
fn lock_collections(root: &Path) -> Result<CollectionsLock, NoteeError> {
    let state_dir = root.join(".state");
    fs::create_dir_all(&state_dir)
        .map_err(|source| NoteeError::io(state_dir.display().to_string(), source))?;
    let lock_path = state_dir.join(COLLECTIONS_LOCK_FILE);
    let file = OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(&lock_path)
        .map_err(|source| NoteeError::io(lock_path.display().to_string(), source))?;
    #[cfg(unix)]
    {
        use std::os::unix::io::AsRawFd;
        let rc = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX) };
        if rc != 0 {
            return Err(NoteeError::io(
                lock_path.display().to_string(),
                std::io::Error::last_os_error(),
            ));
        }
    }
    Ok(CollectionsLock { _file: file })
}

fn write_declared_collections(root: &Path, collections: &[String]) -> Result<(), NoteeError> {
    let path = collections_path(root);
    let list = CollectionList {
        version: COLLECTIONS_FORMAT_VERSION,
        collections: clean_names(collections.iter().cloned()),
    };
    let mut bytes = serde_json::to_vec_pretty(&list).map_err(|error| {
        NoteeError::Invalid(localized!(
            diagnostics(Language::Chinese),
            "合集清单序列化失败：{error}",
            "Failed to serialize collection manifest: {error}"
        ))
    })?;
    bytes.push(b'\n');
    crate::exec::atomic_write(&path, &bytes)
        .map_err(|source| NoteeError::io(COLLECTIONS_FILE, source))
}

/// Persist the explicit collection list (normalized, sorted, deduplicated).
pub fn save_declared_collections(root: &Path, collections: &[String]) -> Result<(), NoteeError> {
    let _lock = lock_collections(root)?;
    write_declared_collections(root, collections)
}

/// Declare a collection explicitly, creating or updating the vault's list.
/// Returns the normalized name. Declaring an existing name is a no-op.
pub fn add_declared_collection(root: &Path, raw: &str) -> Result<String, NoteeError> {
    let name = normalize_collection_name(raw)?;
    let _lock = lock_collections(root)?;
    let mut names = load_declared_collections(root)?;
    if names.iter().any(|existing| existing == &name) {
        return Ok(name);
    }
    names.push(name.clone());
    write_declared_collections(root, &names)?;
    Ok(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_file_means_no_declared_collections() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(
            load_declared_collections(dir.path()).unwrap(),
            Vec::<String>::new()
        );
        assert!(!collections_path(dir.path()).exists());
    }

    #[test]
    fn add_roundtrips_normalizes_and_is_idempotent() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        assert_eq!(add_declared_collection(root, "  项目  ").unwrap(), "项目");
        assert_eq!(add_declared_collection(root, "项目").unwrap(), "项目");
        assert_eq!(add_declared_collection(root, "读书").unwrap(), "读书");
        assert_eq!(
            load_declared_collections(root).unwrap(),
            vec!["读书".to_string(), "项目".to_string()]
        );
        let raw = fs::read_to_string(collections_path(root)).unwrap();
        assert!(raw.contains("\"version\": 1"), "{raw}");
        assert!(raw.contains("\"项目\""), "{raw}");
    }

    #[test]
    fn concurrent_adds_keep_every_collection() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_path_buf();
        let handles: Vec<_> = (0..8)
            .map(|index| {
                let root = root.clone();
                std::thread::spawn(move || {
                    add_declared_collection(&root, &format!("合集{index}")).unwrap()
                })
            })
            .collect();
        for handle in handles {
            handle.join().unwrap();
        }
        let names = load_declared_collections(&root).unwrap();
        let expected: Vec<String> = {
            let mut expected: Vec<String> = (0..8).map(|i| format!("合集{i}")).collect();
            expected.sort();
            expected
        };
        assert_eq!(names, expected);
    }

    #[test]
    fn add_waits_for_the_collections_lock() {
        use std::sync::mpsc;
        use std::time::Duration;

        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_path_buf();
        let lock = lock_collections(&root).unwrap();
        let (tx, rx) = mpsc::channel();
        let worker_root = root.clone();
        let handle = std::thread::spawn(move || {
            add_declared_collection(&worker_root, "等待锁").unwrap();
            tx.send(()).unwrap();
        });
        assert!(
            rx.recv_timeout(Duration::from_millis(150)).is_err(),
            "add should block while another process holds the collections lock"
        );
        drop(lock);
        rx.recv_timeout(Duration::from_secs(5)).unwrap();
        handle.join().unwrap();
        assert_eq!(
            load_declared_collections(&root).unwrap(),
            vec!["等待锁".to_string()]
        );
    }

    #[test]
    fn rejects_empty_reserved_control_and_overlong_names() {
        assert!(matches!(
            normalize_collection_name("   "),
            Err(NoteeError::Invalid(message)) if message.contains("不能为空")
        ));
        assert!(matches!(
            normalize_collection_name("未收纳"),
            Err(NoteeError::Invalid(message)) if message.contains("保留")
        ));
        assert!(matches!(
            normalize_collection_name("a\nb"),
            Err(NoteeError::Invalid(message)) if message.contains("换行")
        ));
        assert!(matches!(
            normalize_collection_name(&"长".repeat(61)),
            Err(NoteeError::Invalid(message)) if message.contains("太长")
        ));
        assert!(normalize_collection_name(&"长".repeat(60)).is_ok());
        assert_eq!(normalize_collection_name(" 学习 ").unwrap(), "学习");
    }

    #[test]
    fn corrupt_or_too_new_file_is_reported_and_not_overwritten() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::write(collections_path(root), "{broken").unwrap();
        assert!(load_declared_collections(root).is_err());
        assert!(add_declared_collection(root, "新合集").is_err());
        assert_eq!(
            fs::read_to_string(collections_path(root)).unwrap(),
            "{broken"
        );

        fs::write(
            collections_path(root),
            r#"{"version":2,"collections":["未来"]}"#,
        )
        .unwrap();
        let error = load_declared_collections(root).unwrap_err();
        assert!(error.to_string().contains("太新"), "{error}");
        let error = {
            fs::write(collections_path(root), "{broken").unwrap();
            load_declared_collections(root).unwrap_err().to_string()
        };
        assert!(error.contains(COLLECTIONS_FILE), "{error}");
        assert!(error.contains("损坏"), "{error}");
    }

    #[test]
    fn load_cleans_blank_duplicate_and_reserved_entries() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::write(
            collections_path(root),
            r#"{"version":1,"collections":[" A ","A","","未收纳"," B ","x\ny"]}"#,
        )
        .unwrap();
        assert_eq!(
            load_declared_collections(root).unwrap(),
            vec!["A".to_string(), "B".to_string()]
        );
        // Overlong names are rejected when creating collections, but an existing
        // manifest entry is kept so it can still be shown and switched to.
        let overlong = format!(r#"{{"version":1,"collections":["{}"]}}"#, "长".repeat(61));
        fs::write(collections_path(root), overlong).unwrap();
        assert_eq!(
            load_declared_collections(root).unwrap(),
            vec!["长".repeat(61)]
        );
    }
}
