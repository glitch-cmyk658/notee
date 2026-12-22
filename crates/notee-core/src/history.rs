use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::NoteeError;

pub const HISTORY_FILE: &str = "history.jsonl";
pub const HISTORY_MAX_ENTRIES: usize = 500;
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

/// Append one execution to `<root>/.state/history.jsonl`, trimming the log to
/// the most recent `HISTORY_MAX_ENTRIES` valid entries.
pub fn append_history(root: &Path, entry: &HistoryEntry) -> Result<(), NoteeError> {
    let path = history_path(root);
    let parent = path.parent().unwrap_or(root);
    fs::create_dir_all(parent).map_err(|source| NoteeError::Io {
        path: parent.display().to_string(),
        source,
    })?;
    let mut line = serde_json::to_string(entry).map_err(|error| {
        NoteeError::Invalid(format!("failed to serialize history entry: {error}"))
    })?;
    line.push('\n');
    let mut options = OpenOptions::new();
    options.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(&path).map_err(|source| NoteeError::Io {
        path: path.display().to_string(),
        source,
    })?;
    file.write_all(line.as_bytes())
        .and_then(|_| file.flush())
        .map_err(|source| NoteeError::Io {
            path: path.display().to_string(),
            source,
        })?;
    trim_history(&path)
}

/// Read every valid history entry in chronological (append) order. Malformed
/// lines are skipped because the history log is derived data.
pub fn read_history(root: &Path) -> Result<Vec<HistoryEntry>, NoteeError> {
    let path = history_path(root);
    let text = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(source) if source.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(source) => {
            return Err(NoteeError::Io {
                path: path.display().to_string(),
                source,
            })
        }
    };
    let entries = text
        .lines()
        .filter(|line| !line.trim().is_empty())
        .filter_map(|line| serde_json::from_str::<HistoryEntry>(line).ok())
        .collect();
    Ok(entries)
}

fn trim_history(path: &Path) -> Result<(), NoteeError> {
    let text = fs::read_to_string(path).map_err(|source| NoteeError::Io {
        path: path.display().to_string(),
        source,
    })?;
    let valid: Vec<&str> = text
        .lines()
        .filter(|line| !line.trim().is_empty())
        .filter(|line| serde_json::from_str::<HistoryEntry>(line).is_ok())
        .collect();
    if valid.len() <= HISTORY_MAX_ENTRIES {
        return Ok(());
    }
    let keep = &valid[valid.len() - HISTORY_MAX_ENTRIES..];
    let mut body = keep.join("\n");
    body.push('\n');
    crate::exec::atomic_write(path, body.as_bytes()).map_err(|source| NoteeError::Io {
        path: path.display().to_string(),
        source,
    })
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

        for index in 0..(HISTORY_MAX_ENTRIES + 5) {
            append_history(root, &entry(index)).unwrap();
        }
        let entries = read_history(root).unwrap();
        assert_eq!(entries.len(), HISTORY_MAX_ENTRIES);
        assert_eq!(entries[0].note, format!("note-{}.md", 5));
        assert_eq!(
            entries.last().unwrap().note,
            format!("note-{}.md", HISTORY_MAX_ENTRIES + 4)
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
