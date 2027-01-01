use std::collections::BTreeMap;
use std::fs;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::Serialize;
use serde_json::json;
use tempfile::NamedTempFile;

use crate::ast::{Document, PropertyCondition};
use crate::depends;
use crate::error::NoteeError;
use crate::history::{append_history, truncate_history_output, HistoryEntry};
use crate::language::{diagnostics, localized, Language};
use crate::parser::{note_title, parse_note_in};
use crate::preview::Recording;
use crate::schedule::trigger_display;
use crate::vault::{QueryResultNote, Vault};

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
    _ns = {"__name__": "__main__", "__file__": _filename, "__note__": _payload["note"]}
    _ns.update(_payload["inputs"])
    _ns.update(_payload["queries"])
    _ns.update(_payload["depends"])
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
    pub properties: Vec<PropertyCondition>,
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
    pub properties: BTreeMap<String, String>,
    pub inputs: Vec<InputSpec>,
    pub queries: Vec<QuerySpec>,
    pub triggers: Vec<String>,
    pub output: Option<String>,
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
    /// Stable machine-readable value for JSON and persisted state.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::Error => "error",
            Self::Timeout => "timeout",
        }
    }

    /// User-facing label for human output.
    pub fn label(self, language: Language) -> &'static str {
        match self {
            Self::Ok => language.text("成功", "ok"),
            Self::Error => language.text("失败", "error"),
            Self::Timeout => language.text("超时", "timeout"),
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
    let language = diagnostics(Language::English);
    let note_abs = canonical_note(note, language)?;
    let root = if let Some(root) = explicit_root {
        let root_abs = fs::canonicalize(root).map_err(|source| NoteeError::Note {
            path: root.display().to_string(),
            message: localized!(
                language,
                "无法打开笔记库根目录：{source}",
                "cannot open vault root: {source}"
            ),
        })?;
        if !root_abs.is_dir() {
            return Err(NoteeError::Note {
                path: root_abs.display().to_string(),
                message: localized!(
                    language,
                    "笔记库根路径不是目录",
                    "vault root is not a directory"
                ),
            });
        }
        if !note_abs.starts_with(&root_abs) {
            return Err(NoteeError::Note {
                path: note_abs.display().to_string(),
                message: localized!(
                    language,
                    "笔记位于笔记库根目录 `{}` 之外",
                    "note is outside vault root `{}`",
                    root_abs.display()
                ),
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

fn canonical_note(note: &Path, language: Language) -> Result<PathBuf, NoteeError> {
    let note_abs = fs::canonicalize(note).map_err(|source| NoteeError::Note {
        path: note.display().to_string(),
        message: localized!(
            language,
            "无法打开笔记：{source}",
            "cannot open note: {source}"
        ),
    })?;
    if !note_abs.is_file() {
        return Err(NoteeError::Note {
            path: note_abs.display().to_string(),
            message: localized!(language, "不是普通文件", "not a regular file"),
        });
    }
    Ok(note_abs)
}

/// Canonicalize and parse a note.
pub fn read_note(note: &Path) -> Result<(PathBuf, String, Document), NoteeError> {
    read_note_in(note, diagnostics(Language::English))
}

pub fn read_note_in(
    note: &Path,
    language: Language,
) -> Result<(PathBuf, String, Document), NoteeError> {
    let note_abs = canonical_note(note, language)?;
    let source = fs::read_to_string(&note_abs)
        .map_err(|source| NoteeError::io_in(language, note_abs.display(), source))?;
    let document = parse_note_in(&source, language).map_err(|error| NoteeError::Parse {
        path: note_abs.display().to_string(),
        line: error.line,
        message: error.message,
    })?;
    Ok((note_abs, source, document))
}

/// Parse a note and syntax-check all `@py` blocks without executing code.
pub fn check_note(note: &Path, opts: &CheckOptions) -> Result<CheckReport, NoteeError> {
    check_note_in(note, opts, diagnostics(Language::English))
}

pub fn check_note_in(
    note: &Path,
    opts: &CheckOptions,
    language: Language,
) -> Result<CheckReport, NoteeError> {
    check_note_at_in(note, None, opts, language)
}

pub fn check_note_at_in(
    note: &Path,
    root: Option<&Path>,
    opts: &CheckOptions,
    language: Language,
) -> Result<CheckReport, NoteeError> {
    let (note_abs, _source, doc) = read_note_in(note, language)?;
    if !doc.depends.is_empty() {
        let (root, _) = resolve_root(&note_abs, root)?;
        depends::inspect(&root, &note_abs, &doc, language)?;
    }
    if doc.blocks.is_empty() {
        return Ok(CheckReport {
            ok: true,
            blocks: 0,
            exit_code: Some(0),
            stdout: String::new(),
            stderr: String::new(),
            error: None,
            duration_ms: 0,
        });
    }
    let note_dir = note_abs.parent().unwrap_or_else(|| Path::new("."));
    let payload = json!({
        "mode": "check",
        "filename": note_abs.to_string_lossy().into_owned(),
        "inputs": {},
        "queries": {},
        "blocks": blocks_payload(&doc),
    });
    let python = run_python(note_dir, payload, &opts.python, opts.timeout, language)?;
    let ok = !python.timed_out && python.exit_code == Some(0);
    let error = (!ok).then(|| {
        if python.timed_out {
            localized!(
                language,
                "编译检查超时（{}）",
                "compile check timed out after {}",
                format_timeout(opts.timeout)
            )
        } else if let Some(code) = python.exit_code {
            localized!(
                language,
                "Python 编译检查失败（退出码 {code}）",
                "Python compile check failed (exit code {code})"
            )
        } else {
            localized!(
                language,
                "Python 编译检查被信号终止",
                "Python compile check was terminated by a signal"
            )
        }
    });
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
    inspect_note_in(note, diagnostics(Language::English))
}

pub fn inspect_note_in(note: &Path, language: Language) -> Result<NoteInfo, NoteeError> {
    let (note_abs, _source, doc) = read_note_in(note, language)?;
    Ok(NoteInfo {
        note: note_abs.display().to_string(),
        title: note_title(&doc, &note_abs),
        blocks: doc.blocks.len(),
        collection: doc.property.collection,
        tags: doc.property.tags,
        properties: doc.property.properties,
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
                properties: query.filter.properties.clone(),
                sort: query.filter.sort.as_str().to_string(),
                line: query.line,
            })
            .collect(),
        triggers: doc.triggers.iter().map(trigger_display).collect(),
        output: doc.output,
    })
}

/// Compile and run a note's `@py` blocks once.
pub fn run_note(note: &Path, opts: &RunOptions) -> Result<RunReport, NoteeError> {
    run_note_in(note, opts, diagnostics(Language::English))
}

pub fn run_note_in(
    note: &Path,
    opts: &RunOptions,
    language: Language,
) -> Result<RunReport, NoteeError> {
    run_bound_note_in(note, opts, &BTreeMap::new(), None, language)
}

/// Editors may present a read-only dependency report before starting a run.
/// Recheck the exact reviewed source as well as all asserted paths.
pub fn run_bound_note_in(
    note: &Path,
    opts: &RunOptions,
    assertions: &BTreeMap<String, String>,
    review: Option<&str>,
    language: Language,
) -> Result<RunReport, NoteeError> {
    let loaded = read_note_in(note, language)?;
    if review.is_some_and(|id| id != crate::preview::review_id(&loaded.0, &loaded.1)) {
        return Err(NoteeError::Invalid(
            language
                .text(
                    "笔记已变化，请重新核对后再运行",
                    "Note changed. Review it again before running.",
                )
                .into(),
        ));
    }
    run_loaded(loaded, opts, assertions, language)
}

/// Run only the exact file and source reviewed in the reader. Execute the same
/// parsed document we compare, even if a sync replaces the file afterwards.
pub fn run_reviewed_note(
    note: &Path,
    source: &str,
    opts: &RunOptions,
) -> Result<RunReport, NoteeError> {
    run_reviewed_note_in(note, source, opts, diagnostics(Language::Chinese))
}

pub fn run_reviewed_note_in(
    note: &Path,
    source: &str,
    opts: &RunOptions,
    language: Language,
) -> Result<RunReport, NoteeError> {
    let loaded = read_note_in(note, language)?;
    if loaded.0 != note || loaded.1 != source {
        let message = if opts.trigger.is_some() {
            language.text(
                "扫描后笔记已变化，已跳过本次定时执行",
                "Note changed after scanning. Skipped this scheduled run.",
            )
        } else {
            language.text(
                "笔记已变化，请重新核对后再运行",
                "Note changed. Review it again before running.",
            )
        };
        return Err(NoteeError::Invalid(message.into()));
    }
    run_loaded(loaded, opts, &BTreeMap::new(), language)
}

pub(crate) fn merged_inputs(
    doc: &Document,
    values: &BTreeMap<String, String>,
    language: Language,
) -> Result<BTreeMap<String, String>, NoteeError> {
    let inputs: BTreeMap<String, String> = doc
        .inputs
        .iter()
        .filter_map(|decl| {
            values
                .get(&decl.name)
                .or(decl.default.as_ref())
                .map(|value| (decl.name.clone(), value.clone()))
        })
        .collect();
    let missing: Vec<&str> = doc
        .inputs
        .iter()
        .filter(|decl| !inputs.contains_key(&decl.name))
        .map(|decl| decl.name.as_str())
        .collect();
    if !missing.is_empty() {
        let noun = if missing.len() == 1 {
            "input"
        } else {
            "inputs"
        };
        return Err(NoteeError::Input(localized!(
            language,
            "缺少必填输入：{}（请使用 --input name=value）",
            "missing required {noun}: {} (pass --input name=value)",
            missing.join(", ")
        )));
    }
    let unknown: Vec<&str> = values
        .keys()
        .filter(|key| !doc.inputs.iter().any(|decl| &decl.name == *key))
        .map(String::as_str)
        .collect();
    if !unknown.is_empty() {
        let noun = if unknown.len() == 1 {
            "input"
        } else {
            "inputs"
        };
        return Err(NoteeError::Input(localized!(
            language,
            "未知输入：{}",
            "unknown {noun}: {}",
            unknown.join(", ")
        )));
    }

    Ok(inputs)
}

pub(crate) enum Prepare<'a> {
    Run(&'a BTreeMap<String, String>),
    Verify(&'a depends::Bindings, Option<&'a Vault>),
}

// The snapshot and Python consume this exact payload, including query order.
pub(crate) fn prepare_payload<'a>(
    root: &Path,
    note_abs: &Path,
    doc: &'a Document,
    inputs: &'a BTreeMap<String, String>,
    mode: Prepare<'_>,
    language: Language,
) -> Result<RunPayload<'a>, NoteeError> {
    let mut queries = BTreeMap::new();
    let mut depends = BTreeMap::new();
    if !doc.blocks.is_empty() && (!doc.queries.is_empty() || !doc.depends.is_empty()) {
        let vault = match mode {
            Prepare::Verify(_, Some(vault)) => vault,
            Prepare::Run(_) if doc.depends.is_empty() => &Vault::load(root)?,
            _ => &depends::scan(root, language)?,
        };
        if !doc.depends.is_empty() {
            let prior;
            let (old, assertions) = match mode {
                Prepare::Run(assertions) => {
                    prior = crate::preview::bindings(root, note_abs, language);
                    (&prior, Some(assertions))
                }
                Prepare::Verify(old, _) => (old, None),
            };
            depends = depends::prepare(vault, note_abs, doc, old, assertions, language)?;
        }
        for query in &doc.queries {
            queries.insert(
                query.var.as_str(),
                vault.query(&query.filter, Some(note_abs)),
            );
        }
    }

    Ok(RunPayload {
        mode: "run",
        filename: note_abs.to_string_lossy().into_owned(),
        inputs,
        queries,
        depends,
        note: json!({
            "title": note_title(doc, note_abs),
            "collection": doc.property.collection,
            "tags": doc.property.tags,
            "properties": doc.property.properties,
            "path": note_abs.to_string_lossy(),
        }),
        blocks: blocks_payload(doc),
    })
}

fn run_loaded(
    (note_abs, source, doc): (PathBuf, String, Document),
    opts: &RunOptions,
    assertions: &BTreeMap<String, String>,
    language: Language,
) -> Result<RunReport, NoteeError> {
    let root_abs = fs::canonicalize(&opts.root).map_err(|source| NoteeError::Note {
        path: opts.root.display().to_string(),
        message: localized!(
            language,
            "无法打开笔记库根目录：{source}",
            "cannot open vault root: {source}"
        ),
    })?;
    if !root_abs.is_dir() {
        return Err(NoteeError::Note {
            path: root_abs.display().to_string(),
            message: localized!(
                language,
                "笔记库根路径不是目录",
                "vault root is not a directory"
            ),
        });
    }
    let rel_note = note_abs
        .strip_prefix(&root_abs)
        .map_err(|_| NoteeError::Note {
            path: note_abs.display().to_string(),
            message: localized!(
                language,
                "笔记位于笔记库根目录 `{}` 之外",
                "note is outside vault root `{}`",
                root_abs.display()
            ),
        })?
        .to_path_buf();

    if let Some(unknown) = assertions
        .keys()
        .find(|name| !doc.depends.iter().any(|d| &d.var == *name))
    {
        return Err(NoteeError::Input(localized!(
            language,
            "--bind 指定了未声明的依赖 {unknown}",
            "Unknown --bind variable {unknown}"
        )));
    }
    if opts.trigger.is_some() && !doc.depends.is_empty() {
        return Err(NoteeError::Dependency(
            language
                .text("@depends 仅支持手动运行", "@depends requires a manual run")
                .into(),
        ));
    }
    let inputs = merged_inputs(&doc, &opts.inputs, language)?;
    let payload = if doc.blocks.is_empty() {
        None
    } else {
        Some(prepare_payload(
            &root_abs,
            &note_abs,
            &doc,
            &inputs,
            Prepare::Run(assertions),
            language,
        )?)
    };
    let protected: Vec<PathBuf> = payload
        .iter()
        .flat_map(|p| p.depends.values())
        .map(|dep| PathBuf::from(&dep.value.path))
        .collect();
    let output_target = match &doc.output {
        Some(relative) => Some(resolve_output_target(
            &root_abs, &note_abs, &protected, relative, language,
        )?),
        None => None,
    };
    let note_dir = note_abs.parent().unwrap_or_else(|| Path::new("."));

    let started_at_ms = now_ms();
    let recording = payload.as_ref().and_then(|payload| {
        Recording::begin(
            &root_abs,
            &rel_note,
            &source,
            payload,
            opts,
            started_at_ms,
            language,
        )
    });
    drop(source);
    // Reminder-only notes do not run Python or create previews.
    let python = if let Some(payload) = payload {
        run_python(note_dir, payload, &opts.python, opts.timeout, language)
            .inspect_err(|error| Recording::failed(recording.as_ref(), error))?
    } else {
        PythonResult {
            stdout: Vec::new(),
            stderr: Vec::new(),
            exit_code: Some(0),
            timed_out: false,
            duration_ms: 0,
        }
    };
    let PythonResult {
        stdout: stdout_bytes,
        stderr: stderr_bytes,
        exit_code,
        timed_out,
        duration_ms,
    } = python;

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
        Some(localized!(
            language,
            "执行超时（{}）",
            "execution timed out after {}",
            format_timeout(opts.timeout)
        ))
    } else {
        Some(match exit_code {
            Some(code) => localized!(
                language,
                "Python 退出，状态码为 {code}",
                "Python exited with status {code}"
            ),
            None => localized!(
                language,
                "Python 进程被信号终止",
                "Python was terminated by a signal"
            ),
        })
    };

    let mut output_written = false;
    if ok {
        if let Some(relative) = &doc.output {
            // Directories may have changed while Python was running. Report
            // a failed write in history without losing the execution result.
            let write_result =
                resolve_output_target(&root_abs, &note_abs, &protected, relative, language)
                    .and_then(|target| {
                        atomic_write(&target, &stdout_bytes)
                            .map_err(|source| NoteeError::io_in(language, target.display(), source))
                    });
            match write_result {
                Ok(()) => output_written = true,
                Err(source) => {
                    ok = false;
                    status = RunStatus::Error;
                    error = Some(localized!(
                        language,
                        "写入 @output {relative} 失败：{source}",
                        "failed to write @output {relative}: {source}"
                    ));
                }
            }
        }
    }

    let mut state_rel = rel_note.clone().into_os_string();
    state_rel.push(".json");
    let state_path = root_abs.join(".state").join(PathBuf::from(state_rel));
    let entry = HistoryEntry {
        version: 1,
        note: rel_note.to_string_lossy().into_owned(),
        title: note_title(&doc, &note_abs),
        trigger: opts.trigger.clone(),
        status: status.as_str().to_string(),
        ok,
        blocks: doc.blocks.len(),
        exit_code,
        timed_out,
        started_at_ms,
        duration_ms,
        inputs: inputs.clone(),
        stdout: stdout.clone(),
        stderr: stderr.clone(),
        output: doc.output.clone(),
        output_written,
        error: error.clone(),
    };
    let mut state_bytes = serde_json::to_vec_pretty(&entry)
        .map_err(|e| {
            NoteeError::Invalid(localized!(
                language,
                "序列化执行状态失败：{e}",
                "failed to serialize state: {e}"
            ))
        })
        .inspect_err(|error| Recording::failed(recording.as_ref(), error))?;
    state_bytes.push(b'\n');
    atomic_write(&state_path, &state_bytes)
        .map_err(|source| NoteeError::io_in(language, state_path.display(), source))
        .inspect_err(|error| Recording::failed(recording.as_ref(), error))?;
    if let Some(recording) = recording {
        recording.finish(&entry);
    }
    let history_entry = HistoryEntry {
        stdout: truncate_history_output(&entry.stdout),
        stderr: truncate_history_output(&entry.stderr),
        ..entry
    };
    if let Err(error) = append_history(&root_abs, &history_entry) {
        // History is derived data: the execution already ran and its state
        // file is written, so a log failure must not turn the run into an
        // error (a daemon would otherwise retry the trigger and run it again).
        eprintln!("{}", localized!(language,"notee: 警告: 写入执行历史失败（不影响本次运行结果）：{error}", "notee: warning: failed to write execution history (run result unaffected): {error}"));
    }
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

// Keep query results in their original representation until they are
// streamed to disk. Building a JSON value tree would copy every note body.
#[derive(Serialize)]
pub(crate) struct RunPayload<'a> {
    mode: &'static str,
    filename: String,
    pub(crate) inputs: &'a BTreeMap<String, String>,
    pub(crate) queries: BTreeMap<&'a str, Vec<QueryResultNote>>,
    pub(crate) depends: BTreeMap<String, depends::Input>,
    pub(crate) note: serde_json::Value,
    blocks: Vec<serde_json::Value>,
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
    payload: impl Serialize,
    python: &str,
    timeout: Duration,
    language: Language,
) -> Result<PythonResult, NoteeError> {
    let temp_file = |label: &str| {
        NamedTempFile::new().map_err(|source| NoteeError::io_in(language, label, source))
    };
    let payload_label = language.text("临时执行数据文件", "temporary payload file");
    let mut payload_file = temp_file(payload_label)?;
    {
        let mut writer = BufWriter::new(payload_file.as_file_mut());
        serde_json::to_writer(&mut writer, &payload).map_err(|source| {
            NoteeError::Invalid(localized!(
                language,
                "序列化执行数据失败：{source}",
                "failed to serialize execution payload: {source}"
            ))
        })?;
        writer
            .flush()
            .map_err(|source| NoteeError::io_in(language, payload_label, source))?;
    }
    drop(payload);

    // Capture output through regular temp files instead of pipes. With pipes,
    // a background descendant that inherits stdout/stderr keeps the write end
    // open after Python exits, so joining reader threads blocks forever and
    // makes the timeout ineffective. Reading a regular file after `wait`
    // returns whatever was written so far and never waits for EOF.
    let capture = |label: &str| -> Result<_, NoteeError> {
        let file = temp_file(label)?;
        let handle = file
            .reopen()
            .map_err(|source| NoteeError::io_in(language, label, source))?;
        Ok((file, handle))
    };
    let (stdout_file, stdout_handle) =
        capture(language.text("标准输出临时文件", "temporary stdout file"))?;
    let (stderr_file, stderr_handle) =
        capture(language.text("标准错误临时文件", "temporary stderr file"))?;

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
    let deadline = started.checked_add(timeout).ok_or_else(|| {
        NoteeError::Invalid(localized!(
            language,
            "执行超时时间 {} 超出当前平台支持的范围",
            "execution timeout {} is too large for this platform",
            format_timeout(timeout)
        ))
    })?;
    let child = command.spawn().map_err(|source| {
        if source.kind() == std::io::ErrorKind::NotFound {
            NoteeError::PythonNotFound {
                python: python.to_string(),
                language,
                source,
            }
        } else {
            NoteeError::io_in(
                language,
                localized!(language, "启动 `{python}`", "spawn `{python}`"),
                source,
            )
        }
    })?;
    let (status, timed_out) = wait_with_timeout(child, python, deadline, language)?;

    let read_capture = |file: &NamedTempFile| {
        fs::read(file.path())
            .map_err(|source| NoteeError::io_in(language, file.path().display(), source))
    };
    let stdout = read_capture(&stdout_file)?;
    let stderr = read_capture(&stderr_file)?;
    let duration_ms = started.elapsed().as_millis() as u64;
    Ok(PythonResult {
        stdout,
        stderr,
        exit_code: if timed_out { None } else { status.code() },
        timed_out,
        duration_ms,
    })
}

/// Run a command in its own Unix process group and return None on timeout.
/// The caller must arrange non-blocking stdio (no undrained pipes).
pub fn status_until(
    command: &mut Command,
    deadline: Instant,
) -> Result<Option<ExitStatus>, NoteeError> {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    let language = diagnostics(Language::English);
    let program = command.get_program().to_string_lossy().into_owned();
    let child = command.spawn().map_err(|source| {
        NoteeError::io_in(
            language,
            localized!(language, "启动 `{program}`", "spawn `{program}`"),
            source,
        )
    })?;
    let (status, timed_out) = wait_with_timeout(child, &program, deadline, language)?;
    Ok((!timed_out).then_some(status))
}

/// Wait for `child` until `deadline`. On Unix a helper thread blocks in
/// `Child::wait` and the main thread sleeps on a channel with the remaining
/// timeout, instead of polling `try_wait` every 10ms. On timeout the whole
/// process group is killed and we wait for the helper's result.
fn wait_with_timeout(
    child: Child,
    program: &str,
    deadline: Instant,
    language: Language,
) -> Result<(ExitStatus, bool), NoteeError> {
    let pid = child.id();
    #[cfg(unix)]
    {
        use std::sync::mpsc::{self, RecvTimeoutError};

        let (tx, rx) = mpsc::channel();
        let waiter = std::thread::spawn(move || {
            let mut child = child;
            let _ = tx.send(child.wait());
        });
        let remaining = deadline.saturating_duration_since(Instant::now());
        let (status, timed_out) = match rx.recv_timeout(remaining) {
            Ok(result) => (result, false),
            Err(RecvTimeoutError::Timeout) => {
                kill_process_group(pid);
                let result = rx.recv().unwrap_or_else(|_| {
                    Err(std::io::Error::other(language.text(
                        "等待进程退出的线程意外结束",
                        "waiter thread ended unexpectedly",
                    )))
                });
                (result, true)
            }
            Err(RecvTimeoutError::Disconnected) => {
                let _ = waiter.join();
                return Err(NoteeError::io_in(
                    language,
                    localized!(language, "等待 `{program}` 退出", "waiting for `{program}`"),
                    std::io::Error::other(language.text(
                        "等待进程退出的线程意外结束",
                        "waiter thread ended unexpectedly",
                    )),
                ));
            }
        };
        let _ = waiter.join();
        match status {
            Ok(status) => Ok((status, timed_out)),
            Err(source) => {
                if !timed_out {
                    kill_process_group(pid);
                }
                Err(NoteeError::io_in(
                    language,
                    localized!(language, "等待 `{program}` 退出", "waiting for `{program}`"),
                    source,
                ))
            }
        }
    }
    #[cfg(not(unix))]
    {
        let mut child = child;
        loop {
            match child.try_wait() {
                Ok(Some(status)) => return Ok((status, false)),
                Ok(None) => {
                    if Instant::now() >= deadline {
                        kill_process_group(pid);
                        let _ = child.kill();
                        let status = child.wait().map_err(|source| {
                            NoteeError::io_in(
                                language,
                                localized!(
                                    language,
                                    "等待 `{program}` 退出",
                                    "waiting for `{program}`"
                                ),
                                source,
                            )
                        })?;
                        return Ok((status, true));
                    }
                    std::thread::sleep(Duration::from_millis(10));
                }
                Err(source) => {
                    kill_process_group(pid);
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(NoteeError::io_in(
                        language,
                        localized!(language, "等待 `{program}` 退出", "waiting for `{program}`"),
                        source,
                    ));
                }
            }
        }
    }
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
    atomic_write_with(path, |file| file.write_all(bytes))
}

pub(crate) fn atomic_write_with(
    path: &Path,
    write: impl FnOnce(&mut fs::File) -> std::io::Result<()>,
) -> std::io::Result<()> {
    let parent = path.parent().ok_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            localized!(
                diagnostics(Language::English),
                "{} 没有父目录",
                "no parent directory for {}",
                path.display()
            ),
        )
    })?;
    fs::create_dir_all(parent)?;
    let mut temp = NamedTempFile::new_in(parent)?;
    write(temp.as_file_mut())?;
    temp.flush()?;
    temp.persist(path).map_err(|error| error.error)?;
    Ok(())
}

/// Resolve an `@output` path and reject targets that would land outside the
/// vault after following symlinks in existing parent directories. The final
/// component itself is not followed because `atomic_write` replaces it with a
/// rename rather than writing through it.
fn resolve_output_target(
    root_abs: &Path,
    note_abs: &Path,
    protected: &[PathBuf],
    relative: &str,
    language: Language,
) -> Result<PathBuf, NoteeError> {
    let note_dir = note_abs.parent().unwrap_or_else(|| Path::new("."));
    let target = note_dir.join(relative);
    let parent = target.parent().ok_or_else(|| {
        NoteeError::Invalid(localized!(
            language,
            "`@output {relative}` 没有父目录",
            "`@output {relative}` has no parent directory"
        ))
    })?;
    let mut probe = parent.to_path_buf();
    let mut suffix = Vec::new();
    while fs::symlink_metadata(&probe).is_err() {
        let Some(name) = probe.file_name().map(|name| name.to_os_string()) else {
            break;
        };
        suffix.push(name);
        let Some(next) = probe.parent() else {
            break;
        };
        probe = next.to_path_buf();
    }
    let mut resolved = fs::canonicalize(&probe)
        .map_err(|source| NoteeError::io_in(language, probe.display(), source))?;
    for part in suffix.iter().rev() {
        resolved.push(part);
    }
    if !resolved.starts_with(root_abs) {
        return Err(NoteeError::Invalid(localized!(
            language,
            "`@output {relative}` 解析后的路径位于笔记库根目录之外",
            "`@output {relative}` resolves outside the vault root"
        )));
    }
    if target
        .file_name()
        .is_some_and(|name| resolved.join(name) == note_abs)
    {
        return Err(NoteeError::Invalid(localized!(
            language,
            "`@output` 路径不能覆盖笔记本身",
            "`@output` path must not overwrite the note itself"
        )));
    }
    if let Some(path) = target.file_name().map(|name| resolved.join(name)) {
        if protected.contains(&path) {
            return Err(NoteeError::Dependency(localized!(
                language,
                "@output 不能覆盖 @depends 的上游笔记 {path:?}",
                "@output must not overwrite an @depends source {path:?}"
            )));
        }
    }
    Ok(target)
}
