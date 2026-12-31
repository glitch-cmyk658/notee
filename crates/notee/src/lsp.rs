//! `notee lsp`: a small stdio language server for NoteE Markdown notes.
//!
//! Speaks a hand-written subset of LSP 3.17 over JSON-RPC on stdin/stdout (no
//! extra crates). It provides:
//!
//! - live syntax diagnostics from the NoteE parser on open/change/save (all
//!   directive errors, not just the first one);
//! - hover for directives and `[[wikilinks]]`;
//! - go-to-definition for `[[wikilinks]]`;
//! - completion for `@` directives and `@property`/`@query` arguments;
//! - proxying a Python language server (basedpyright/pyright) for `@py`
//!   blocks: completion, hover, definition and live Python diagnostics.
//!
//! Positions use LSP's default UTF-16 columns. Documents are synced in full
//! (`TextDocumentSyncKind::Full`); NoteE notes are small and full sync keeps
//! the server robust.

use std::collections::{BTreeMap, HashMap};
use std::io;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender};
use std::time::{Duration, Instant};

use notee_core::LinkIndex;
use serde_json::Value;

use crate::lsp_py::{DocMap, PyEvent, PyServer};
use crate::lsp_rpc::Frame;

mod completion;
mod directives;
mod hover;
mod py;
mod server;
mod session;
#[cfg(test)]
mod tests;
mod text;

pub use session::run;
pub(crate) use text::path_to_uri;

const INDEX_TTL: Duration = Duration::from_secs(2);
const PY_REQUEST_TIMEOUT: Duration = Duration::from_secs(15);
/// How many times a crashed Python language server is restarted before the
/// proxy gives up and degrades.
const PY_MAX_RESTARTS: u32 = 2;
/// A server that stayed up this long gets a fresh restart budget.
const PY_STABLE_UPTIME: Duration = Duration::from_secs(30);

struct OpenDoc {
    path: Option<PathBuf>,
    text: String,
    version: Option<i64>,
}

struct CachedIndex {
    generation: u64,
    at: Instant,
    index: Option<LinkIndex>,
}

#[derive(Clone)]
struct PyDocState {
    map: DocMap,
    version: i64,
    virtual_text: String,
    sent: bool,
}

#[derive(Clone)]
struct PendingPy {
    client_id: Value,
    method: String,
    map: DocMap,
    deadline: Instant,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PyStatus {
    Idle,
    Starting,
    Ready,
    Failed,
}

enum Event {
    Client(io::Result<Option<Frame>>),
    Py(PyEvent),
    PySpawned(io::Result<(PyServer, Receiver<PyEvent>)>),
}

struct Server {
    root: Option<PathBuf>,
    docs: BTreeMap<String, OpenDoc>,
    generation: u64,
    cache: Option<CachedIndex>,
    initialized: bool,
    shutdown_requested: bool,
    event_tx: Option<Sender<Event>>,
    py: Option<PyServer>,
    py_enabled: bool,
    py_status: PyStatus,
    py_warned: bool,
    py_root: Option<PathBuf>,
    py_started: Option<Instant>,
    py_restarts: u32,
    py_docs: HashMap<String, PyDocState>,
    pending_py: HashMap<i64, PendingPy>,
    next_py_id: i64,
    dependency_diags: HashMap<String, Vec<Value>>,
    parse_diags: HashMap<String, Vec<Value>>,
    py_diags: HashMap<String, Vec<Value>>,
}
