use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::io::{BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::NoteeError;
use crate::language::{diagnostics, localized, Language};

pub const HISTORY_FILE: &str = "history.jsonl";
pub const HISTORY_MAX_ENTRIES: usize = 500;
/// Extra entries allowed before the log is rewritten, so a steady stream of
/// runs does not trim (read, parse and rewrite the whole log) on every append.
const HISTORY_TRIM_SLACK: usize = 50;
/// stdout/stderr are stored in full in the latest-state file; the history log
/// keeps at most this many bytes of each to stay bounded.
pub const HISTORY_OUTPUT_LIMIT: usize = 16 * 1024;

fn history_version() -> u32 {
    1
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct HistoryEntry {
    #[serde(default = "history_version")]
    pub version: u32,
    /// Note path relative to the vault root.
    pub note: String,
    #[serde(default)]
    pub title: String,
    /// Canonical trigger expression for scheduled runs; `None` for manual runs.
    #[serde(default)]
    pub trigger: Option<String>,
    pub status: String,
    pub ok: bool,
    pub blocks: usize,
    pub exit_code: Option<i32>,
    pub timed_out: bool,
    pub started_at_ms: u64,
    pub duration_ms: u64,
    pub inputs: BTreeMap<String, String>,
    pub stdout: String,
    pub stderr: String,
    pub output: Option<String>,
    pub output_written: bool,
    pub error: Option<String>,
}

pub fn history_path(root: &Path) -> PathBuf {
    root.join(".state").join(HISTORY_FILE)
}

pub fn truncate_history_output(text: &str) -> String {
    if text.len() <= HISTORY_OUTPUT_LIMIT {
        return text.to_string();
    }
    let mut end = HISTORY_OUTPUT_LIMIT;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}\n…[history truncated]", &text[..end])
}

struct HistoryLock {
    _file: fs::File,
}

/// Serialize appends and trims between NoteE processes (daemon + manual runs)
/// so a concurrent trim cannot overwrite a freshly appended entry.
fn lock_history(path: &Path) -> Result<HistoryLock, NoteeError> {
    let mut name = path
        .file_name()
        .map(|name| name.to_os_string())
        .unwrap_or_default();
    name.push(".lock");
    let lock_path = path.with_file_name(name);
    let parent = lock_path.parent().unwrap_or(path);
    fs::create_dir_all(parent)
        .map_err(|source| NoteeError::io(parent.display().to_string(), source))?;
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
    Ok(HistoryLock { _file: file })
}

/// Append one execution to `<root>/.state/history.jsonl`. Once the log grows
/// past `HISTORY_MAX_ENTRIES + HISTORY_TRIM_SLACK` valid entries it is rewritten
/// to the most recent `HISTORY_MAX_ENTRIES`.
pub fn append_history(root: &Path, entry: &HistoryEntry) -> Result<(), NoteeError> {
    let path = history_path(root);
    let parent = path.parent().unwrap_or(root);
    fs::create_dir_all(parent)
        .map_err(|source| NoteeError::io(parent.display().to_string(), source))?;
    let _lock = lock_history(&path)?;
    let mut line = serde_json::to_string(entry).map_err(|error| {
        NoteeError::Invalid(localized!(
            diagnostics(Language::English),
            "序列化执行历史记录失败：{error}",
            "failed to serialize history entry: {error}"
        ))
    })?;
    line.push('\n');
    let mut options = OpenOptions::new();
    options.create(true).read(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options
        .open(&path)
        .map_err(|source| NoteeError::io(path.display().to_string(), source))?;
    append_line(&mut file, line.as_bytes())
        .map_err(|source| NoteeError::io(path.display(), source))?;
    trim_history(&path)
}

fn append_line(file: &mut fs::File, line: &[u8]) -> std::io::Result<()> {
    // Keep a truncated final record separate from the next successful run.
    if file.metadata()?.len() > 0 {
        let mut last = [0];
        file.seek(SeekFrom::End(-1))?;
        file.read_exact(&mut last)?;
        if last[0] != b'\n' {
            file.write_all(b"\n")?;
        }
    }
    file.write_all(line)?;
    file.flush()
}

/// Read every valid history entry in chronological (append) order. Malformed
/// lines are skipped because the history log is derived data.
pub fn read_history(root: &Path) -> Result<Vec<HistoryEntry>, NoteeError> {
    let path = history_path(root);
    let bytes = match fs::read(&path) {
        Ok(bytes) => bytes,
        Err(source) if source.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(source) => return Err(NoteeError::io(path.display().to_string(), source)),
    };
    Ok(bytes
        .split(|&b| b == b'\n')
        .filter_map(|line| serde_json::from_slice::<HistoryEntry>(line).ok())
        .collect())
}

fn trim_history(path: &Path) -> Result<(), NoteeError> {
    let bytes = fs::read(path).map_err(|source| NoteeError::io(path.display(), source))?;
    let threshold = HISTORY_MAX_ENTRIES + HISTORY_TRIM_SLACK;
    // Appends end in a newline. Skip parsing when even the raw line count
    // cannot exceed the threshold.
    if bytes
        .iter()
        .filter(|&&b| b == b'\n')
        .nth(threshold)
        .is_none()
    {
        return Ok(());
    }
    let valid: Vec<_> = bytes
        .split(|&b| b == b'\n')
        .filter(|line| serde_json::from_slice::<HistoryEntry>(line).is_ok())
        .collect();
    if valid.len() <= threshold {
        return Ok(());
    }
    crate::exec::atomic_write_with(path, |file| {
        let mut writer = BufWriter::new(file);
        for line in &valid[valid.len() - HISTORY_MAX_ENTRIES..] {
            writer.write_all(line)?;
            writer.write_all(b"\n")?;
        }
        writer.flush()
    })
    .map_err(|source| NoteeError::io(path.display(), source))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(index: usize) -> HistoryEntry {
        HistoryEntry {
            version: 1,
            note: format!("note-{index}.md"),
            title: format!("Note {index}"),
            trigger: None,
            status: "ok".to_string(),
            ok: true,
            blocks: 1,
            exit_code: Some(0),
            timed_out: false,
            started_at_ms: index as u64,
            duration_ms: 1,
            inputs: BTreeMap::new(),
            stdout: "hi\n".to_string(),
            stderr: String::new(),
            output: None,
            output_written: false,
            error: None,
        }
    }

    #[test]
    fn append_read_and_trim_history() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        assert!(read_history(root).unwrap().is_empty());

        for index in 0..(HISTORY_MAX_ENTRIES + HISTORY_TRIM_SLACK) {
            append_history(root, &entry(index)).unwrap();
        }
        // At exactly max + slack entries the log is left alone (no rewrite on
        // every append).
        let entries = read_history(root).unwrap();
        assert_eq!(entries.len(), HISTORY_MAX_ENTRIES + HISTORY_TRIM_SLACK);
        assert_eq!(entries[0].note, "note-0.md");

        // Crossing the threshold trims down to the newest max entries.
        append_history(root, &entry(HISTORY_MAX_ENTRIES + HISTORY_TRIM_SLACK)).unwrap();
        let entries = read_history(root).unwrap();
        assert_eq!(entries.len(), HISTORY_MAX_ENTRIES);
        assert_eq!(
            entries[0].note,
            format!("note-{}.md", HISTORY_TRIM_SLACK + 1)
        );
        assert_eq!(
            entries.last().unwrap().note,
            format!("note-{}.md", HISTORY_MAX_ENTRIES + HISTORY_TRIM_SLACK)
        );
    }

    #[test]
    fn append_history_waits_for_the_history_lock() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_path_buf();
        let path = history_path(&root);
        let lock = lock_history(&path).unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let worker_root = root.clone();
        let handle = std::thread::spawn(move || {
            append_history(&worker_root, &entry(1)).unwrap();
            tx.send(()).unwrap();
        });
        assert!(
            rx.recv_timeout(std::time::Duration::from_millis(200))
                .is_err(),
            "append should block while another process holds the history lock"
        );
        drop(lock);
        rx.recv_timeout(std::time::Duration::from_secs(5)).unwrap();
        handle.join().unwrap();
        assert_eq!(read_history(&root).unwrap().len(), 1);
    }

    #[test]
    fn append_recovers_after_a_truncated_or_unterminated_record() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let path = history_path(root);
        fs::create_dir(root.join(".state")).unwrap();
        fs::write(&path, serde_json::to_vec(&entry(1)).unwrap()).unwrap();
        append_history(root, &entry(2)).unwrap();
        OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap()
            .write_all(b"{\"stdout\":\"\xe4\xb8")
            .unwrap();
        append_history(root, &entry(3)).unwrap();
        assert_eq!(
            read_history(root).unwrap(),
            vec![entry(1), entry(2), entry(3)]
        );
    }

    #[test]
    fn malformed_lines_are_skipped() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        append_history(root, &entry(1)).unwrap();
        let path = history_path(root);
        let mut body = fs::read_to_string(&path).unwrap();
        body.push_str("not json\n\n");
        body.push_str(&serde_json::to_string(&entry(2)).unwrap());
        body.push('\n');
        fs::write(&path, body).unwrap();
        let entries = read_history(root).unwrap();
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].note, "note-1.md");
        assert_eq!(entries[1].note, "note-2.md");
    }

    #[test]
    fn long_output_is_truncated_on_a_char_boundary() {
        let text = "中".repeat(HISTORY_OUTPUT_LIMIT);
        let truncated = truncate_history_output(&text);
        assert!(truncated.ends_with("…[history truncated]"));
        assert!(truncated.len() < text.len() + 32);
        assert_eq!(truncate_history_output("short"), "short");
    }
}
