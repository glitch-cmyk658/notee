use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::Serialize;
use serde_json::json;
use tempfile::NamedTempFile;

use crate::ast::Document;
use crate::error::NoteeError;
use crate::history::{append_history, truncate_history_output, HistoryEntry};
use crate::parser::{note_title, parse_note};
use crate::schedule::trigger_display;
use crate::vault::Vault;

const PY_BOOTSTRAP: &str = r#"
import json
import sys

with open(sys.argv[1], "r", encoding="utf-8") as _f:
    _payload = json.load(_f)

_filename = _payload["filename"]
_blocks = _payload["blocks"]

if _payload.get("mode") == "check":
    for _b in _blocks:
        _src = "\n" * (_b["start_line"] - 1) + _b["code"]
        compile(_src, _filename, "exec")
else:
    _compiled = []
    for _b in _blocks:
        _src = "\n" * (_b["start_line"] - 1) + _b["code"]
        _compiled.append(compile(_src, _filename, "exec"))
    _ns = {"__name__": "__main__", "__file__": _filename}
    _ns.update(_payload["inputs"])
    _ns.update(_payload["queries"])
    for _code in _compiled:
        exec(_code, _ns)
"#;

#[derive(Debug, Clone)]
pub struct CheckOptions {
    pub python: String,
    pub timeout: Duration,
}

#[derive(Debug, Clone)]
pub struct CheckReport {
    pub ok: bool,
    pub blocks: usize,
    pub exit_code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
    pub error: Option<String>,
    pub duration_ms: u64,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct InputSpec {
    pub name: String,
    pub required: bool,
    pub default: Option<String>,
    pub line: usize,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct QuerySpec {
    pub var: String,
    pub collections: Vec<String>,
    pub tags: Vec<String>,
    pub sort: String,
    pub line: usize,
}

/// Machine-readable parsed note metadata (used by `notee inspect` and editor
/// integrations, so they don't need a second parser in Lua).
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct NoteInfo {
    pub note: String,
    pub title: String,
    pub blocks: usize,
    pub collection: Option<String>,
    pub tags: Vec<String>,
    pub inputs: Vec<InputSpec>,
    pub queries: Vec<QuerySpec>,
    pub triggers: Vec<String>,
    pub output: Option<String>,
    pub notify: Option<String>,
}

#[derive(Debug, Clone)]
pub struct RunOptions {
    pub root: PathBuf,
    pub python: String,
    pub timeout: Duration,
    pub inputs: BTreeMap<String, String>,
    /// Canonical `@trigger` expression when the run came from the daemon;
    /// `None` for manual runs.
    pub trigger: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunStatus {
    Ok,
    Error,
    Timeout,
}

impl RunStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            RunStatus::Ok => "ok",
            RunStatus::Error => "error",
            RunStatus::Timeout => "timeout",
        }
    }
}

#[derive(Debug, Clone)]
pub struct RunReport {
    pub ok: bool,
    pub status: RunStatus,
    pub blocks: usize,
    pub exit_code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
    pub error: Option<String>,
    pub duration_ms: u64,
    pub state_path: PathBuf,
    pub output_path: Option<PathBuf>,
    pub output_written: bool,
    pub notify: Option<String>,
    pub inputs: BTreeMap<String, String>,
}

/// Resolve a note path and its vault root.
///
/// If `explicit_root` is given, it wins and the note must live under it.
/// Otherwise the nearest ancestor containing a `.notee` marker is used; if
/// there is no marker, the note's own directory is the vault root.
pub fn resolve_root(
    note: &Path,
    explicit_root: Option<&Path>,
) -> Result<(PathBuf, PathBuf), NoteeError> {
    let note_abs = fs::canonicalize(note).map_err(|source| NoteeError::Note {
        path: note.display().to_string(),
        message: format!("cannot open note: {source}"),
    })?;
    if !note_abs.is_file() {
        return Err(NoteeError::Note {
            path: note_abs.display().to_string(),
            message: "not a regular file".to_string(),
        });
    }

    let root = if let Some(root) = explicit_root {
        let root_abs = fs::canonicalize(root).map_err(|source| NoteeError::Note {
            path: root.display().to_string(),
            message: format!("cannot open vault root: {source}"),
        })?;
        if !root_abs.is_dir() {
            return Err(NoteeError::Note {
                path: root_abs.display().to_string(),
                message: "vault root is not a directory".to_string(),
            });
        }
        if !note_abs.starts_with(&root_abs) {
            return Err(NoteeError::Note {
                path: note_abs.display().to_string(),
                message: format!("note is outside vault root `{}`", root_abs.display()),
            });
        }
        root_abs
    } else {
        let mut found = None;
        if let Some(parent) = note_abs.parent() {
            for ancestor in parent.ancestors() {
                if ancestor.join(".notee").exists() {
                    found = Some(ancestor.to_path_buf());
                    break;
                }
            }
        }
        found.unwrap_or_else(|| {
            note_abs
                .parent()
                .map(Path::to_path_buf)
                .unwrap_or_else(|| PathBuf::from("."))
        })
    };

    Ok((root, note_abs))
}

/// Canonicalize and parse a note.
pub fn read_note(note: &Path) -> Result<(PathBuf, String, Document), NoteeError> {
    let note_abs = fs::canonicalize(note).map_err(|source| NoteeError::Note {
        path: note.display().to_string(),
        message: format!("cannot open note: {source}"),
    })?;
    if !note_abs.is_file() {
        return Err(NoteeError::Note {
            path: note_abs.display().to_string(),
            message: "not a regular file".to_string(),
        });
    }
    let source = fs::read_to_string(&note_abs).map_err(|source| NoteeError::Io {
        path: note_abs.display().to_string(),
        source,
    })?;
    let document = parse_note(&source).map_err(|error| NoteeError::Parse {
        path: note_abs.display().to_string(),
        line: error.line,
        message: error.message,
    })?;
    Ok((note_abs, source, document))
}

/// Parse a note and syntax-check all `@py` blocks without executing code.
pub fn check_note(note: &Path, opts: &CheckOptions) -> Result<CheckReport, NoteeError> {
    let (note_abs, _source, doc) = read_note(note)?;
    let note_dir = note_abs.parent().unwrap_or_else(|| Path::new("."));
    let payload = json!({
        "mode": "check",
        "filename": note_abs.to_string_lossy().into_owned(),
        "inputs": {},
        "queries": {},
        "blocks": blocks_payload(&doc),
    });
    let python = run_python(note_dir, &payload, &opts.python, opts.timeout)?;
    let ok = !python.timed_out && python.exit_code == Some(0);
    let error = if ok {
        None
    } else if python.timed_out {
        Some(format!(
            "compile check timed out after {}",
            format_timeout(opts.timeout)
        ))
    } else {
        Some(match python.exit_code {
            Some(code) => format!("python compile check failed (exit code {code})"),
            None => "python compile check terminated by signal".to_string(),
        })
    };
    Ok(CheckReport {
        ok,
        blocks: doc.blocks.len(),
        exit_code: python.exit_code,
        stdout: String::from_utf8_lossy(&python.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&python.stderr).into_owned(),
        error,
        duration_ms: python.duration_ms,
    })
}

/// Parse a note and return its metadata without executing Python or querying
/// the vault.
pub fn inspect_note(note: &Path) -> Result<NoteInfo, NoteeError> {
    let (note_abs, _source, doc) = read_note(note)?;
    Ok(NoteInfo {
        note: note_abs.display().to_string(),
        title: note_title(&doc, &note_abs),
        blocks: doc.blocks.len(),
        collection: doc.property.collection,
        tags: doc.property.tags,
        inputs: doc
            .inputs
            .iter()
            .map(|input| InputSpec {
                name: input.name.clone(),
                required: input.default.is_none(),
                default: input.default.clone(),
                line: input.line,
            })
            .collect(),
        queries: doc
            .queries
            .iter()
            .map(|query| QuerySpec {
                var: query.var.clone(),
                collections: query.filter.collections.clone(),
                tags: query.filter.tags.clone(),
                sort: query.filter.sort.as_str().to_string(),
                line: query.line,
            })
            .collect(),
        triggers: doc.triggers.iter().map(trigger_display).collect(),
        output: doc.output,
        notify: doc.notify,
    })
}

/// Compile and run a note's `@py` blocks once.
pub fn run_note(note: &Path, opts: &RunOptions) -> Result<RunReport, NoteeError> {
    let (note_abs, _source, doc) = read_note(note)?;
    let root_abs = fs::canonicalize(&opts.root).map_err(|source| NoteeError::Note {
        path: opts.root.display().to_string(),
        message: format!("cannot open vault root: {source}"),
    })?;
    if !root_abs.is_dir() {
        return Err(NoteeError::Note {
            path: root_abs.display().to_string(),
            message: "vault root is not a directory".to_string(),
        });
    }
    let rel_note = note_abs
        .strip_prefix(&root_abs)
        .map_err(|_| NoteeError::Note {
            path: note_abs.display().to_string(),
            message: format!("note is outside vault root `{}`", root_abs.display()),
        })?
        .to_path_buf();

    let mut inputs = BTreeMap::new();
    let mut missing = Vec::new();
    for decl in &doc.inputs {
        if let Some(value) = opts.inputs.get(&decl.name) {
            inputs.insert(decl.name.clone(), value.clone());
        } else if let Some(default) = &decl.default {
            inputs.insert(decl.name.clone(), default.clone());
        } else {
            missing.push(decl.name.clone());
        }
    }
    if !missing.is_empty() {
        return Err(NoteeError::Input(format!(
            "missing required input(s): {} (pass --input name=value)",
            missing.join(", ")
        )));
    }
    let unknown: Vec<String> = opts
        .inputs
        .keys()
        .filter(|key| !doc.inputs.iter().any(|decl| &decl.name == *key))
        .cloned()
        .collect();
    if !unknown.is_empty() {
        return Err(NoteeError::Input(format!(
            "unknown input(s): {}",
            unknown.join(", ")
        )));
    }

    let mut queries = serde_json::Map::new();
    if !doc.queries.is_empty() {
        let vault = Vault::load(&root_abs)?;
        for query in &doc.queries {
            let results = vault.query(&query.filter, Some(&note_abs));
            let value = serde_json::to_value(&results).map_err(|error| {
                NoteeError::Invalid(format!("failed to serialize query results: {error}"))
            })?;
            queries.insert(query.var.clone(), value);
        }
    }

    let note_dir = note_abs.parent().unwrap_or_else(|| Path::new("."));
    let output_target = match &doc.output {
        Some(relative) => {
            let target = note_dir.join(relative);
            if target == note_abs {
                return Err(NoteeError::Invalid(
                    "`@output` path must not overwrite the note itself".to_string(),
                ));
            }
            Some(target)
        }
        None => None,
    };

    let payload = json!({
        "mode": "run",
        "filename": note_abs.to_string_lossy().into_owned(),
        "inputs": inputs.clone(),
        "queries": queries,
        "blocks": blocks_payload(&doc),
    });
    let started_at_ms = now_ms();
    let PythonResult {
        stdout: stdout_bytes,
        stderr: stderr_bytes,
        exit_code,
        timed_out,
        duration_ms,
    } = run_python(note_dir, &payload, &opts.python, opts.timeout)?;

    let stdout = String::from_utf8_lossy(&stdout_bytes).into_owned();
    let stderr = String::from_utf8_lossy(&stderr_bytes).into_owned();
    let mut ok = !timed_out && exit_code == Some(0);
    let mut status = if timed_out {
        RunStatus::Timeout
    } else if ok {
        RunStatus::Ok
    } else {
        RunStatus::Error
    };
    let mut error = if ok {
        None
    } else if timed_out {
        Some(format!(
            "execution timed out after {}",
            format_timeout(opts.timeout)
        ))
    } else {
        Some(match exit_code {
            Some(code) => format!("python exited with status {code}"),
            None => "python terminated by signal".to_string(),
        })
    };

    let mut output_written = false;
    if ok {
        if let (Some(relative), Some(target)) = (&doc.output, &output_target) {
            match atomic_write(target, &stdout_bytes) {
                Ok(()) => output_written = true,
                Err(source) => {
                    ok = false;
                    status = RunStatus::Error;
                    error = Some(format!("failed to write @output {relative}: {source}"));
                }
            }
        }
    }

    let mut state_rel = rel_note.clone().into_os_string();
    state_rel.push(".json");
    let state_path = root_abs.join(".state").join(PathBuf::from(state_rel));

    let state = json!({
        "version": 1,
        "note": rel_note.to_string_lossy(),
        "status": status.as_str(),
        "ok": ok,
        "blocks": doc.blocks.len(),
        "exit_code": exit_code,
        "timed_out": timed_out,
        "started_at_ms": started_at_ms,
        "duration_ms": duration_ms,
        "inputs": inputs,
        "stdout": stdout,
        "stderr": stderr,
        "output": doc.output,
        "output_written": output_written,
        "trigger": opts.trigger,
        "error": error,
    });
    let mut state_bytes = serde_json::to_vec_pretty(&state).map_err(|serialize_error| {
        NoteeError::Invalid(format!("failed to serialize state: {serialize_error}"))
    })?;
    state_bytes.push(b'\n');
    atomic_write(&state_path, &state_bytes).map_err(|source| NoteeError::Io {
        path: state_path.display().to_string(),
        source,
    })?;

    let title = note_title(&doc, &note_abs);
    let history_entry = HistoryEntry {
        version: 1,
        note: rel_note.to_string_lossy().into_owned(),
        title,
        trigger: opts.trigger.clone(),
        status: status.as_str().to_string(),
        ok,
        blocks: doc.blocks.len(),
        exit_code,
        timed_out,
        started_at_ms,
        duration_ms,
        inputs: inputs.clone(),
        stdout: truncate_history_output(&stdout),
        stderr: truncate_history_output(&stderr),
        output: doc.output.clone(),
        output_written,
        error: error.clone(),
    };
    append_history(&root_abs, &history_entry)?;

    Ok(RunReport {
        ok,
        status,
        blocks: doc.blocks.len(),
        exit_code,
        stdout,
        stderr,
        error,
        duration_ms,
        state_path,
        output_path: output_target,
        output_written,
        notify: doc.notify,
        inputs,
    })
}

fn blocks_payload(doc: &Document) -> Vec<serde_json::Value> {
    doc.blocks
        .iter()
        .map(|block| {
            json!({
                "start_line": block.start_line,
                "code": block.code,
            })
        })
        .collect()
}

struct PythonResult {
    stdout: Vec<u8>,
    stderr: Vec<u8>,
    exit_code: Option<i32>,
    timed_out: bool,
    duration_ms: u64,
}

fn run_python(
    cwd: &Path,
    payload: &serde_json::Value,
    python: &str,
    timeout: Duration,
) -> Result<PythonResult, NoteeError> {
    let mut payload_file = NamedTempFile::new().map_err(|source| NoteeError::Io {
        path: "temporary payload file".to_string(),
        source,
    })?;
    let payload_bytes = serde_json::to_vec(payload).map_err(|source| {
        NoteeError::Invalid(format!("failed to serialize execution payload: {source}"))
    })?;
    payload_file
        .write_all(&payload_bytes)
        .and_then(|_| payload_file.flush())
        .map_err(|source| NoteeError::Io {
            path: payload_file.path().display().to_string(),
            source,
        })?;

    // Capture output through regular temp files instead of pipes. With pipes,
    // a background descendant that inherits stdout/stderr keeps the write end
    // open after Python exits, so joining reader threads blocks forever and
    // makes the timeout ineffective. Reading a regular file after `wait`
    // returns whatever was written so far and never waits for EOF.
    let stdout_file = NamedTempFile::new().map_err(|source| NoteeError::Io {
        path: "temporary stdout file".to_string(),
        source,
    })?;
    let stderr_file = NamedTempFile::new().map_err(|source| NoteeError::Io {
        path: "temporary stderr file".to_string(),
        source,
    })?;
    let stdout_handle = reopen_temp(&stdout_file, "temporary stdout file")?;
    let stderr_handle = reopen_temp(&stderr_file, "temporary stderr file")?;

    let mut command = Command::new(python);
    command
        .arg("-u")
        .arg("-c")
        .arg(PY_BOOTSTRAP)
        .arg(payload_file.path())
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::from(stdout_handle))
        .stderr(Stdio::from(stderr_handle))
        .env("PYTHONIOENCODING", "utf-8")
        .env("PYTHONUTF8", "1");
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }

    let started = Instant::now();
    let mut child = command.spawn().map_err(|source| {
        if source.kind() == std::io::ErrorKind::NotFound {
            NoteeError::PythonNotFound {
                python: python.to_string(),
                source,
            }
        } else {
            NoteeError::Io {
                path: format!("spawn `{python}`"),
                source,
            }
        }
    })?;
    let pid = child.id();

    let deadline = started + timeout;
    let mut timed_out = false;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {
                if Instant::now() >= deadline {
                    timed_out = true;
                    kill_process_group(pid);
                    // On non-Unix this is the only termination path; on Unix
                    // it is a harmless fallback if the group signal raced.
                    let _ = child.kill();
                    break child.wait().map_err(|source| NoteeError::Io {
                        path: format!("waiting for `{python}`"),
                        source,
                    })?;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(source) => {
                kill_process_group(pid);
                let _ = child.kill();
                let _ = child.wait();
                return Err(NoteeError::Io {
                    path: format!("waiting for `{python}`"),
                    source,
                });
            }
        }
    };

    let stdout = fs::read(stdout_file.path()).unwrap_or_default();
    let stderr = fs::read(stderr_file.path()).unwrap_or_default();
    let duration_ms = started.elapsed().as_millis() as u64;
    Ok(PythonResult {
        stdout,
        stderr,
        exit_code: if timed_out { None } else { status.code() },
        timed_out,
        duration_ms,
    })
}

fn reopen_temp(file: &NamedTempFile, label: &str) -> Result<fs::File, NoteeError> {
    file.reopen().map_err(|source| NoteeError::Io {
        path: label.to_string(),
        source,
    })
}

#[cfg(unix)]
fn kill_process_group(pid: u32) {
    // The child was spawned as its own process group leader, so the negative
    // pid reaches it and any grandchildren it spawned.
    unsafe {
        libc::kill(-(pid as libc::pid_t), libc::SIGKILL);
    }
}

#[cfg(not(unix))]
fn kill_process_group(_pid: u32) {}

fn format_timeout(timeout: Duration) -> String {
    let seconds = timeout.as_secs_f64();
    if (seconds - seconds.round()).abs() < 1e-9 {
        format!("{}s", seconds.round() as u64)
    } else {
        format!("{seconds:.3}s")
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as u64)
        .unwrap_or(0)
}

pub(crate) fn atomic_write(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let parent = path.parent().ok_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!("no parent directory for {}", path.display()),
        )
    })?;
    fs::create_dir_all(parent)?;
    let mut temp = NamedTempFile::new_in(parent)?;
    temp.write_all(bytes)?;
    temp.flush()?;
    temp.persist(path).map_err(|error| error.error)?;
    Ok(())
}
