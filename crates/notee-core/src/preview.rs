//! Disposable, read-only previews of the last successful Python run.
mod store;

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use self::store::{Cache, Entry};
use crate::depends::Bindings;
use crate::exec::{merged_inputs, prepare_payload, read_note_in, Prepare, RunOptions, RunPayload};
use crate::history::HistoryEntry;
use crate::language::{localized, Language};
use crate::{NoteeError, Vault};

const VERSION: u32 = 1;
const ENGINE: u32 = 1;
const LIMIT: usize = 16 * 1024;

// All maps in RunPayload are sorted and query arrays retain their injection
// order. Stream the JSON to avoid copying every matched note body again.
fn digest(field: &str, value: impl Serialize) -> String {
    let mut hash = Sha256::new();
    serde_json::to_writer(&mut hash, &(VERSION, field, value))
        .expect("string-keyed JSON payload written to an infallible digest");
    format!("{:x}", hash.finalize())
}

pub fn review_id(note: &Path, source: &str) -> String {
    digest("review", (note.as_os_str().as_encoded_bytes(), source))
}

pub(crate) fn bindings(root: &Path, note: &Path, lang: Language) -> Bindings {
    Preview::read(root, note, lang)
        .verification
        .filter(|check| check.snapshot.vault == digest("root", root.to_string_lossy()))
        .map(|check| check.snapshot.bindings)
        .unwrap_or_default()
}

#[derive(Clone, Serialize, Deserialize)]
struct Snapshot {
    source: String,
    note: String,
    engine: String,
    inputs: String,
    queries: BTreeMap<String, String>,
    // Older v1 previews have no explicit dependencies.
    #[serde(default)]
    vault: String,
    #[serde(default)]
    bindings: Bindings,
    #[serde(default)]
    depends: BTreeMap<String, String>,
}

impl Snapshot {
    fn capture(root: &Path, source: &str, payload: &RunPayload<'_>, python: &str) -> Self {
        Self {
            vault: digest("root", root.to_string_lossy()),
            bindings: payload
                .depends
                .iter()
                .map(|(var, input)| (var.clone(), input.binding.clone()))
                .collect(),
            depends: payload
                .depends
                .iter()
                .map(|(var, input)| (var.clone(), digest("depends", (var, &input.value))))
                .collect(),
            source: digest("source", source),
            note: digest("note", &payload.note),
            engine: digest("engine", (ENGINE, python)),
            inputs: digest("inputs", payload.inputs),
            queries: payload
                .queries
                .iter()
                .map(|(&name, rows)| (name.to_owned(), digest("query", (name, rows))))
                .collect(),
        }
    }

    fn valid(&self) -> bool {
        self.bindings.keys().eq(self.depends.keys())
            && (self.depends.is_empty() || self.vault.len() == 64)
            && [&self.source, &self.note, &self.engine, &self.inputs]
                .into_iter()
                .chain(self.queries.values())
                .chain(self.depends.values())
                .all(|s| s.len() == 64 && s.bytes().all(|c| c.is_ascii_hexdigit()))
    }
}

#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Origin {
    Manual,
    Scheduled,
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AttemptStatus {
    Started,
    Ok,
    Error,
    Timeout,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Attempt {
    pub started_at_ms: u64,
    pub origin: Origin,
    pub status: AttemptStatus,
    pub error: String,
    pub truncated: bool,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Success {
    pub started_at_ms: u64,
    pub origin: Origin,
    pub stdout: String,
    pub truncated: bool,
}

pub(crate) struct Recording {
    entry: Entry,
    generation: u64,
    snapshot: Snapshot,
    lang: Language,
}

fn warn(lang: Language, error: io::Error) {
    eprintln!(
        "{}",
        localized!(
            lang,
            "notee: 警告：无法更新结果预览：{error}",
            "notee: warning: could not update preview: {error}"
        )
    );
}

fn clipped(text: &str) -> String {
    text[..text.floor_char_boundary(LIMIT)].to_owned()
}

impl Recording {
    pub(crate) fn begin(
        root: &Path,
        relative: &Path,
        source: &str,
        payload: &RunPayload<'_>,
        opts: &RunOptions,
        started_at_ms: u64,
        lang: Language,
    ) -> Option<Self> {
        let start = || -> io::Result<Self> {
            let entry = Entry::new(root, relative, lang)?;
            let snapshot = Snapshot::capture(root, source, payload, &opts.python);
            let generation = getrandom::u64().map_err(io::Error::other)?;
            let attempt = Attempt {
                started_at_ms,
                origin: if opts.trigger.is_some() {
                    Origin::Scheduled
                } else {
                    Origin::Manual
                },
                status: AttemptStatus::Started,
                error: String::new(),
                truncated: false,
            };
            entry.update(|old| {
                let (last_success, snapshot) = old
                    .map(|c| (c.last_success, c.snapshot))
                    .unwrap_or_default();
                Some(Cache {
                    version: VERSION,
                    note: entry.note.clone(),
                    generation,
                    last_success,
                    snapshot,
                    last_attempt: attempt,
                })
            })?;
            Ok(Self {
                entry,
                generation,
                snapshot,
                lang,
            })
        };
        start().map_err(|e| warn(lang, e)).ok()
    }

    pub(crate) fn failed(recording: Option<&Self>, error: &NoteeError) {
        if let Some(recording) = recording {
            recording.complete(AttemptStatus::Error, &error.to_string());
        }
    }

    pub(crate) fn finish(self, run: &HistoryEntry) {
        if run.ok {
            self.complete(AttemptStatus::Ok, &run.stdout);
        } else {
            let status = if run.timed_out {
                AttemptStatus::Timeout
            } else {
                AttemptStatus::Error
            };
            let mut message = run.error.clone().unwrap_or_default();
            if !run.stderr.is_empty() {
                message.push('\n');
                message.push_str(&clipped(&run.stderr));
            }
            self.complete(status, &message);
        }
    }

    fn complete(&self, status: AttemptStatus, text: &str) {
        if let Err(error) = self.entry.update(|cache| {
            let mut cache = cache.filter(|c| c.generation == self.generation)?;
            let attempt = &mut cache.last_attempt;
            attempt.status = status;
            if status == AttemptStatus::Ok {
                cache.last_success = Some(Success {
                    started_at_ms: attempt.started_at_ms,
                    origin: attempt.origin,
                    stdout: clipped(text),
                    truncated: text.len() > LIMIT,
                });
                cache.snapshot = Some(self.snapshot.clone());
            } else {
                attempt.error = clipped(text);
                attempt.truncated = text.len() > LIMIT;
            }
            Some(cache)
        }) {
            warn(self.lang, error);
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Missing,
    Unavailable,
    Unverified,
    Stale,
    Matched,
}

#[derive(Clone)]
struct Verification {
    root: PathBuf,
    note: PathBuf,
    snapshot: Snapshot,
}

#[derive(Clone, Serialize)]
pub struct Preview {
    pub status: Status,
    pub message: String,
    pub has_queries: bool,
    pub last_success: Option<Success>,
    pub last_attempt: Option<Attempt>,
    #[serde(skip)]
    verification: Option<Verification>,
}

/// Verify previews against one complete, read-only vault scan. Return false
/// from the visitor to stop when the requesting view has closed.
pub fn scan_reports(
    root: &Path,
    python: &str,
    lang: Language,
    mut visit: impl FnMut(&crate::vault::NoteRecord, Preview) -> bool,
) -> Result<(), NoteeError> {
    let vault = crate::depends::scan(root, lang)?;
    let inputs = BTreeMap::new();
    for note in vault.notes() {
        let mut preview = Preview::read(vault.root(), &note.abs_path, lang);
        preview.verify_with(python, &inputs, Some(&note.text), lang, Some(&vault));
        if !visit(note, preview) {
            break;
        }
    }
    Ok(())
}

impl Preview {
    /// Read one bounded file using canonical paths from resolve_root or Vault.
    /// This step never scans the vault, creates directories or launches Python.
    pub fn read(root: &Path, note: &Path, lang: Language) -> Self {
        let mut preview = Self {
            status: Status::Missing,
            message: lang.text("尚无预览", "No preview yet").into(),
            has_queries: false,
            last_success: None,
            last_attempt: None,
            verification: None,
        };
        let cache = note
            .strip_prefix(root)
            .map_err(io::Error::other)
            .and_then(|relative| Entry::new(root, relative, lang)?.read());
        match cache {
            Ok(Some(cache)) => {
                preview.last_attempt = Some(cache.last_attempt);
                preview.last_success = cache.last_success;
                if let Some(snapshot) = cache.snapshot {
                    preview.status = Status::Unverified;
                    preview.message = lang.text("尚未核对", "Not verified").into();
                    // Both kinds of vault lookup can change when another buffer is saved.
                    preview.has_queries =
                        !snapshot.queries.is_empty() || !snapshot.depends.is_empty();
                    preview.verification = Some(Verification {
                        root: root.into(),
                        note: note.into(),
                        snapshot,
                    });
                }
            }
            Ok(None) => {}
            Err(error) => {
                preview.status = Status::Unavailable;
                preview.message =
                    localized!(lang, "预览不可用：{error}", "Preview unavailable: {error}");
            }
        }
        preview
    }

    /// The caller can show the cached result immediately and verify a copy
    /// on a worker. A missing required input cannot be inferred from history.
    pub fn verify(
        &mut self,
        python: &str,
        inputs: &BTreeMap<String, String>,
        reviewed: Option<&str>,
        lang: Language,
    ) {
        self.verify_with(python, inputs, reviewed, lang, None);
    }

    fn verify_with(
        &mut self,
        python: &str,
        inputs: &BTreeMap<String, String>,
        reviewed: Option<&str>,
        lang: Language,
        vault: Option<&Vault>,
    ) {
        let Some(check) = &self.verification else {
            return;
        };
        (self.status, self.message) = match check.difference(python, inputs, reviewed, lang, vault)
        {
            Ok(None) => (
                Status::Matched,
                lang.text("已记录的输入未变", "Recorded inputs unchanged")
                    .into(),
            ),
            Ok(Some(reason)) => (
                Status::Stale,
                localized!(lang, "已过期 · {reason}", "Stale · {reason}"),
            ),
            Err(NoteeError::Dependency(reason)) => (
                Status::Unavailable,
                localized!(
                    lang,
                    "依赖不可用 · {reason}",
                    "Dependency unavailable · {reason}"
                ),
            ),
            Err(e) => (
                Status::Unverified,
                localized!(lang, "尚未核对 · {e}", "Not verified · {e}"),
            ),
        };
    }

    pub fn display(&self, lang: Language) -> String {
        let mut lines = vec![self.message.clone()];
        let truncated = lang.text("…（预览已截断）", "… (preview truncated)");
        if let Some(attempt) = &self.last_attempt {
            let label = match attempt.status {
                AttemptStatus::Started => {
                    lang.text("最近一次运行未确认完成", "Last run not confirmed complete")
                }
                AttemptStatus::Timeout => lang.text("最近一次运行超时", "Last run timed out"),
                AttemptStatus::Error => lang.text("最近一次运行失败", "Last run failed"),
                AttemptStatus::Ok => "",
            };
            if !label.is_empty() {
                lines.push(format!(
                    "{label} · {}",
                    crate::format_local_ms(attempt.started_at_ms)
                ));
            }
        }
        if let Some(success) = &self.last_success {
            let time = crate::format_local_ms(success.started_at_ms);
            lines.push(localized!(
                lang,
                "上次成功 · {time}",
                "Last success · {time}"
            ));
            lines.push(if success.stdout.is_empty() {
                lang.text("（无输出）", "(no output)").into()
            } else {
                success.stdout.trim_end_matches('\n').to_owned()
            });
            if success.truncated {
                lines.push(truncated.into());
            }
        }
        if let Some(attempt) = &self.last_attempt {
            if !attempt.error.is_empty() {
                lines.push(lang.text("── 最近一次错误 ──", "── Last error ──").into());
                lines.push(attempt.error.trim_end_matches('\n').to_owned());
                if attempt.truncated {
                    lines.push(truncated.into());
                }
            }
        }
        lines
            .join("\n")
            .replace(|c: char| c.is_control() && c != '\n', " ")
    }
}

impl Verification {
    fn difference(
        &self,
        python: &str,
        values: &BTreeMap<String, String>,
        reviewed: Option<&str>,
        lang: Language,
        vault: Option<&Vault>,
    ) -> Result<Option<String>, NoteeError> {
        let (path, source, doc) = read_note_in(&self.note, lang)?;
        if path != self.note || reviewed.is_some_and(|text| text != source) {
            return Err(NoteeError::Invalid(
                lang.text("阅读内容与磁盘不一致", "Reader and disk differ")
                    .into(),
            ));
        }
        let old = &self.snapshot;
        if !old.depends.is_empty() && old.vault != digest("root", self.root.to_string_lossy()) {
            return Err(NoteeError::Dependency(
                lang.text(
                    "笔记库路径已变，请重新核对绑定",
                    "Vault moved. Confirm the bindings again.",
                )
                .into(),
            ));
        }
        let prepare = |inputs| {
            prepare_payload(
                &self.root,
                &path,
                &doc,
                inputs,
                Prepare::Verify(&old.bindings, vault),
                lang,
            )
        };
        // Explain retargeted links before a generic source change.
        if old.source != digest("source", &source) {
            if !doc.depends.is_empty() {
                prepare(&BTreeMap::new())?;
            }
            return Ok(Some(
                lang.text("笔记内容已变", "Note content changed").into(),
            ));
        }
        if old.engine != digest("engine", (ENGINE, python)) {
            return Ok(Some(
                lang.text(
                    "Python 命令或执行版本已变",
                    "Python command or engine version changed",
                )
                .into(),
            ));
        }
        let inputs = merged_inputs(&doc, values, lang)?;
        if old.inputs != digest("inputs", &inputs) {
            return Ok(Some(lang.text("参数已变", "Input values changed").into()));
        }
        let payload = prepare(&inputs)?;
        for (name, dep) in &payload.depends {
            if old.depends.get(name) != Some(&digest("depends", (name, &dep.value))) {
                let path = &dep.binding.path;
                return Ok(Some(localized!(
                    lang,
                    "@depends {name} 的上游笔记 {path:?} 已变化",
                    "@depends {name} source {path:?} changed"
                )));
            }
        }
        if old.note != digest("note", &payload.note) {
            return Ok(Some(
                lang.text("路径或笔记元数据已变", "Path or note metadata changed")
                    .into(),
            ));
        }
        if old.queries.len() != payload.queries.len() {
            return Ok(Some(
                lang.text("查询声明已变", "Query declarations changed")
                    .into(),
            ));
        }
        for (name, rows) in payload.queries {
            if old.queries.get(name) != Some(&digest("query", (name, rows))) {
                return Ok(Some(localized!(
                    lang,
                    "@query {name} 的结果或顺序已变",
                    "@query {name} results or order changed"
                )));
            }
        }
        Ok(None)
    }
}
