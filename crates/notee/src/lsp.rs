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

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::io::{self, BufReader, ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread;
use std::time::{Duration, Instant};

use notee_core::markdown::content_lines;
use notee_core::{
    directive_lines, load_declared_collections, parse_line_links, parse_note_errors, IndexedLink,
    LinkIndex, NoteeError, ResolutionStatus,
};
use serde_json::{json, Map, Value};

use crate::lsp_py::{self, DocMap, PyEvent, PyServer};
use crate::lsp_rpc::{read_message, write_message, Frame};

const INDEX_TTL: Duration = Duration::from_secs(2);
const PY_REQUEST_TIMEOUT: Duration = Duration::from_secs(15);
/// How many times a crashed Python language server is restarted before the
/// proxy gives up and degrades.
const PY_MAX_RESTARTS: u32 = 2;
/// A server that stayed up this long gets a fresh restart budget.
const PY_STABLE_UPTIME: Duration = Duration::from_secs(30);

const KIND_PROPERTY: u32 = 10;
const KIND_VALUE: u32 = 12;
const KIND_KEYWORD: u32 = 14;

struct DirectiveInfo {
    name: &'static str,
    summary: &'static str,
    help: &'static str,
}

const DIRECTIVES: &[DirectiveInfo] = &[
    DirectiveInfo {
        name: "py",
        summary: "开始 @py 代码块（用 @end 结束）",
        help: "`@py` 开始一段 Python 代码块，用独占一行的 `@end` 结束；`@py` 不接受参数。所有块一起编译，任一语法错误都不执行。",
    },
    DirectiveInfo {
        name: "end",
        summary: "结束最近的 @py 代码块",
        help: "`@end` 结束最近的 `@py` 代码块，必须独占一行（允许行尾空白）。代码块外的 `@end` 是错误。",
    },
    DirectiveInfo {
        name: "input",
        summary: "声明运行输入 @input name[=\"默认\"]",
        help: "`@input name` 声明运行输入（必填，CLI 用 `--input name=value` 提供）；`@input name=\"默认\"` 带默认值。被 `@trigger` 调度的笔记，所有 `@input` 都必须有默认值。",
    },
    DirectiveInfo {
        name: "query",
        summary: "查询笔记库 @query var = collection=... tag=... 属性条件 sort=...",
        help: "`@query 变量 = [collection=...] [tag=...] [属性条件...] [sort=...]` 查询库里其他可解析笔记，结果注入为 `list[dict]`（`title`/`text`/`collection`/`tags`/`properties`/`path`）。属性条件支持 `key=\"v\"`、`key!=\"v\"`、`key>\"v\"`、`key>=\"v\"`、`key<\"v\"`、`key<=\"v\"`（逗号多值为 OR；缺该属性的笔记不匹配；顺序可用库根 `.notee-properties.json` 的 `orders` 声明，否则数字优先、再按字符串）。`sort`：`-mtime`（默认）、`mtime`、`title`、`-title`、`path`、`-path`，或自定义属性 `priority` / `-priority`。",
    },
    DirectiveInfo {
        name: "property",
        summary: "笔记元数据 @property collection=... tag=... 自定义 key=value",
        help: "`@property collection=\"合集\" tag=\"标签1\",\"标签2\" status=\"doing\"` 设置当前笔记的合集、标签与任意自定义属性；`collection` 与自定义键重复出现时后者覆盖，`tag` 累积去重；自定义键名为 ASCII 标识符（字母或 `_` 开头，后接字母/数字/`_`/`-`），值一律字符串；`sort` 是保留键。属性值的比较顺序可在库根 `.notee-properties.json` 的 `orders` 里声明（从小到大）。",
    },
    DirectiveInfo {
        name: "trigger",
        summary: "定时触发 at / every day / cron",
        help: "`@trigger` 支持三种形式：`at HH:MM`（一次性）、`every day HH:MM`、`cron=\"分 时 日 月 周\"`。时间按本机本地时区解释；被调度的笔记要求所有 `@input` 有默认值。",
    },
    DirectiveInfo {
        name: "output",
        summary: "把运行输出写到相对路径文件",
        help: "`@output 相对路径` 把本次运行成功后的 stdout 写入笔记所在目录的相对路径；不允许绝对路径、`..` 或指向笔记自身。",
    },
];

const PROPERTY_KEYS: &[&str] = &["collection", "tag"];
const QUERY_KEYS: &[&str] = &["collection", "tag", "sort"];
const SORTS: &[&str] = &["-mtime", "mtime", "title", "-title", "path", "-path"];

pub fn run(root: Option<&Path>) -> Result<(), NoteeError> {
    let mut server = Server::new(root.map(Path::to_path_buf));
    let (tx, rx) = mpsc::channel::<Event>();
    let client_tx = tx.clone();
    thread::spawn(move || {
        let stdin = io::stdin();
        let mut reader = BufReader::new(stdin.lock());
        loop {
            let result = read_message(&mut reader);
            let stop = matches!(&result, Ok(None))
                || matches!(&result, Err(error) if error.kind() == ErrorKind::InvalidData);
            if client_tx.send(Event::Client(result)).is_err() {
                break;
            }
            if stop {
                break;
            }
        }
    });
    let stdout = io::stdout();
    let mut writer = stdout.lock();
    let result = server.serve(rx, tx, &mut writer);
    server.close_py();
    let code = result.map_err(|source| NoteeError::io("<lsp>", source))?;
    if code != 0 {
        std::process::exit(code);
    }
    Ok(())
}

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
    py_status: PyStatus,
    py_warned: bool,
    py_root: Option<PathBuf>,
    py_started: Option<Instant>,
    py_restarts: u32,
    py_docs: HashMap<String, PyDocState>,
    pending_py: HashMap<i64, PendingPy>,
    next_py_id: i64,
    parse_diags: HashMap<String, Vec<Value>>,
    py_diags: HashMap<String, Vec<Value>>,
}

impl Server {
    fn new(explicit_root: Option<PathBuf>) -> Self {
        let root = explicit_root.or_else(|| std::env::var_os("NOTEE_ROOT").map(PathBuf::from));
        let root = root.map(|root| fs::canonicalize(&root).unwrap_or(root));
        Self {
            root,
            docs: BTreeMap::new(),
            generation: 0,
            cache: None,
            initialized: false,
            shutdown_requested: false,
            event_tx: None,
            py: None,
            py_status: PyStatus::Idle,
            py_warned: false,
            py_root: None,
            py_started: None,
            py_restarts: 0,
            py_docs: HashMap::new(),
            pending_py: HashMap::new(),
            next_py_id: 1,
            parse_diags: HashMap::new(),
            py_diags: HashMap::new(),
        }
    }

    fn serve(
        &mut self,
        rx: Receiver<Event>,
        tx: Sender<Event>,
        writer: &mut impl Write,
    ) -> io::Result<i32> {
        self.event_tx = Some(tx);
        loop {
            let event = match self.next_py_deadline() {
                Some(deadline) => {
                    let timeout = deadline.saturating_duration_since(Instant::now());
                    if timeout.is_zero() {
                        self.expire_py_pending(writer)?;
                        continue;
                    }
                    match rx.recv_timeout(timeout) {
                        Ok(event) => event,
                        Err(RecvTimeoutError::Timeout) => {
                            self.expire_py_pending(writer)?;
                            continue;
                        }
                        Err(RecvTimeoutError::Disconnected) => return Ok(0),
                    }
                }
                None => match rx.recv() {
                    Ok(event) => event,
                    Err(_) => return Ok(0),
                },
            };
            match event {
                Event::Py(PyEvent::Message(message)) => {
                    self.handle_py_message(&message, writer)?;
                }
                Event::Py(PyEvent::Closed) => {
                    self.handle_py_closed(writer)?;
                }
                Event::PySpawned(result) => {
                    self.handle_py_spawned(result, writer)?;
                }
                Event::Client(result) => {
                    let frame = match result {
                        Ok(Some(frame)) => frame,
                        Ok(None) => return Ok(0),
                        Err(error) if error.kind() == ErrorKind::InvalidData => return Ok(1),
                        Err(error) => return Err(error),
                    };
                    let message = match frame {
                        Frame::Message(message) => message,
                        Frame::ParseError => {
                            let response = json!({
                                "jsonrpc": "2.0",
                                "id": null,
                                "error": {"code": -32700, "message": "parse error"}
                            });
                            write_message(writer, &response)?;
                            continue;
                        }
                    };
                    let Some(method) = message
                        .get("method")
                        .and_then(Value::as_str)
                        .map(str::to_owned)
                    else {
                        continue;
                    };
                    let params = message.get("params").cloned().unwrap_or(Value::Null);
                    if let Some(id) = message.get("id").cloned() {
                        if self.shutdown_requested {
                            let response = json!({
                                "jsonrpc": "2.0",
                                "id": id,
                                "error": {"code": -32600, "message": "server is shutting down"}
                            });
                            write_message(writer, &response)?;
                            continue;
                        }
                        if !self.initialized && method != "initialize" {
                            let response = json!({
                                "jsonrpc": "2.0",
                                "id": id,
                                "error": {"code": -32002, "message": "server not initialized"}
                            });
                            write_message(writer, &response)?;
                            continue;
                        }
                        if self.forward_py_request(&id, &method, &params, writer)? {
                            continue;
                        }
                        if method == "shutdown" {
                            self.answer_pending_py(writer)?;
                        }
                        let result = self.handle_request(&method, &params);
                        let response = match result {
                            Ok(result) => json!({"jsonrpc": "2.0", "id": id, "result": result}),
                            Err((code, message)) => {
                                json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}})
                            }
                        };
                        write_message(writer, &response)?;
                    } else {
                        if method == "exit" {
                            self.close_py();
                            return Ok(if self.shutdown_requested { 0 } else { 1 });
                        }
                        if self.shutdown_requested {
                            continue;
                        }
                        if method == "$/cancelRequest" {
                            self.cancel_py_request(&params, writer)?;
                            continue;
                        }
                        for notification in self.handle_notification(&method, &params) {
                            write_message(writer, &notification)?;
                        }
                    }
                }
            }
        }
    }

    fn handle_request(&mut self, method: &str, params: &Value) -> Result<Value, (i64, String)> {
        match method {
            "initialize" => {
                if self.initialized {
                    return Err((-32600, "server already initialized".to_string()));
                }
                self.initialized = true;
                Ok(self.initialize(params))
            }
            "shutdown" => {
                self.shutdown_requested = true;
                self.close_py();
                Ok(Value::Null)
            }
            "textDocument/hover" => Ok(self.hover(params).unwrap_or(Value::Null)),
            "textDocument/definition" => Ok(self.definition(params).unwrap_or(Value::Null)),
            "textDocument/completion" => Ok(self.completion(params).unwrap_or(Value::Null)),
            "completionItem/resolve" => Ok(params.clone()),
            _ => Err((-32601, format!("method not found: {method}"))),
        }
    }

    fn handle_notification(&mut self, method: &str, params: &Value) -> Vec<Value> {
        match method {
            "textDocument/didOpen" => self.did_open(params),
            "textDocument/didChange" => self.did_change(params),
            "textDocument/didSave" => self.did_save(params),
            "textDocument/didClose" => self.did_close(params),
            "workspace/didChangeWatchedFiles" => {
                self.generation += 1;
                Vec::new()
            }
            // initialized, exit, $/setTrace, didChangeConfiguration, ...
            _ => Vec::new(),
        }
    }

    fn initialize(&mut self, params: &Value) -> Value {
        if self.root.is_none() {
            if let Some(root) = initialize_root(params) {
                self.adopt_root(root);
            }
        }
        json!({
            "capabilities": {
                "textDocumentSync": {
                    "openClose": true,
                    "change": 1,
                    "save": true
                },
                "hoverProvider": true,
                "definitionProvider": true,
                "completionProvider": {
                    "triggerCharacters": ["@", "=", "\"", ",", ".", "[", "'"],
                    "resolveProvider": true
                }
            },
            "serverInfo": {
                "name": "notee",
                "version": env!("CARGO_PKG_VERSION")
            }
        })
    }

    fn adopt_root(&mut self, root: PathBuf) {
        let root = fs::canonicalize(&root).unwrap_or(root);
        if self.root.as_deref() != Some(root.as_path()) {
            self.root = Some(root);
            self.generation += 1;
        }
    }

    fn did_open(&mut self, params: &Value) -> Vec<Value> {
        let Some(text_document) = params.get("textDocument") else {
            return Vec::new();
        };
        let (Some(uri), Some(text)) = (
            text_document.get("uri").and_then(Value::as_str),
            text_document.get("text").and_then(Value::as_str),
        ) else {
            return Vec::new();
        };
        let version = text_document.get("version").and_then(Value::as_i64);
        let path = uri_to_path(uri);
        if self.root.is_none() {
            if let Some(root) = path.as_deref().and_then(detect_vault_root) {
                self.adopt_root(root);
            }
        }
        let py_path = path.clone();
        self.docs.insert(
            uri.to_string(),
            OpenDoc {
                path,
                text: text.to_string(),
                version,
            },
        );
        self.parse_diags
            .insert(uri.to_string(), diagnostics_for(text));
        self.generation += 1;
        let mut out = vec![self.merged_diagnostic_notification(uri, version)];
        if let Some(path) = py_path {
            out.extend(self.sync_py_doc(uri, &path, text));
        }
        out
    }

    fn did_change(&mut self, params: &Value) -> Vec<Value> {
        let Some(text_document) = params.get("textDocument") else {
            return Vec::new();
        };
        let Some(uri) = text_document.get("uri").and_then(Value::as_str) else {
            return Vec::new();
        };
        let version = text_document.get("version").and_then(Value::as_i64);
        let Some(changes) = params.get("contentChanges").and_then(Value::as_array) else {
            return Vec::new();
        };
        // Full-document sync: the client sends the whole buffer as `text`.
        let Some(text) = changes
            .last()
            .and_then(|change| change.get("text"))
            .and_then(Value::as_str)
        else {
            return Vec::new();
        };
        let Some(doc) = self.docs.get_mut(uri) else {
            return Vec::new();
        };
        doc.text = text.to_string();
        doc.version = version;
        let path = self.docs.get(uri).and_then(|doc| doc.path.clone());
        self.generation += 1;
        self.parse_diags
            .insert(uri.to_string(), diagnostics_for(text));
        let mut extras = Vec::new();
        if let Some(path) = path {
            extras = self.sync_py_doc(uri, &path, text);
        }
        let mut out = vec![self.merged_diagnostic_notification(uri, version)];
        out.extend(extras);
        out
    }

    fn did_save(&mut self, params: &Value) -> Vec<Value> {
        let Some(uri) = params
            .get("textDocument")
            .and_then(|doc| doc.get("uri"))
            .and_then(Value::as_str)
        else {
            return Vec::new();
        };
        let text = params.get("text").and_then(Value::as_str);
        {
            let Some(doc) = self.docs.get_mut(uri) else {
                return Vec::new();
            };
            if let Some(text) = text {
                doc.text = text.to_string();
            }
        }
        let Some(doc) = self.docs.get(uri) else {
            return Vec::new();
        };
        let version = doc.version;
        let text = doc.text.clone();
        let path = doc.path.clone();
        // The save may have changed links/headings seen by other notes.
        self.generation += 1;
        self.parse_diags
            .insert(uri.to_string(), diagnostics_for(&text));
        let mut extras = Vec::new();
        if let Some(path) = path {
            extras = self.sync_py_doc(uri, &path, &text);
        }
        let mut out = vec![self.merged_diagnostic_notification(uri, version)];
        out.extend(extras);
        out
    }

    fn did_close(&mut self, params: &Value) -> Vec<Value> {
        let Some(uri) = params
            .get("textDocument")
            .and_then(|doc| doc.get("uri"))
            .and_then(Value::as_str)
        else {
            return Vec::new();
        };
        let uri = uri.to_string();
        self.docs.remove(&uri);
        self.parse_diags.remove(&uri);
        self.py_diags.remove(&uri);
        if let Some(state) = self.py_docs.remove(&uri) {
            let virtual_uri = state.map.virtual_uri;
            if state.sent {
                if let Some(py) = self.py.as_mut() {
                    let _ = py.send_notification(
                        "textDocument/didClose",
                        json!({"textDocument": {"uri": virtual_uri}}),
                    );
                }
            }
        }
        self.generation += 1;
        vec![json!({
            "jsonrpc": "2.0",
            "method": "textDocument/publishDiagnostics",
            "params": {"uri": uri, "diagnostics": []}
        })]
    }

    fn virtual_uri_for(&self, uri: &str, path: &Path) -> String {
        if let Some(state) = self.py_docs.get(uri) {
            return state.map.virtual_uri.clone();
        }
        let path_uri = path_to_uri(path);
        let mut candidate = format!("{path_uri}.py");
        let mut n = 1;
        while self
            .py_docs
            .iter()
            .any(|(other, state)| other != uri && state.map.virtual_uri == candidate)
        {
            candidate = format!("{path_uri}.note{n}.py");
            n += 1;
        }
        candidate
    }

    fn sync_py_doc(&mut self, uri: &str, path: &Path, text: &str) -> Vec<Value> {
        let mut extras = Vec::new();
        let virtual_doc = lsp_py::build_virtual(text);
        if virtual_doc.code_lines.is_empty() {
            if let Some(state) = self.py_docs.remove(uri) {
                if state.sent {
                    if let Some(py) = self.py.as_mut() {
                        let _ = py.send_notification(
                            "textDocument/didClose",
                            json!({"textDocument": {"uri": state.map.virtual_uri}}),
                        );
                    }
                }
            }
            self.py_diags.remove(uri);
            return extras;
        }
        let virtual_uri = self.virtual_uri_for(uri, path);
        match self.py_status {
            PyStatus::Failed => return extras,
            PyStatus::Idle => {
                let root = self.root.clone().unwrap_or_else(|| {
                    path.parent()
                        .map(Path::to_path_buf)
                        .unwrap_or_else(|| path.to_path_buf())
                });
                if !self.spawn_python(root) {
                    return extras;
                }
            }
            PyStatus::Starting | PyStatus::Ready => {}
        }
        if self.py_status != PyStatus::Ready {
            self.py_docs.insert(
                uri.to_string(),
                PyDocState {
                    map: DocMap::new(uri, &virtual_uri, &virtual_doc),
                    version: 0,
                    virtual_text: virtual_doc.text,
                    sent: false,
                },
            );
            return extras;
        }
        let existing = self.py_docs.get(uri).cloned();
        if let Some(state) = &existing {
            if state.sent
                && state.map.virtual_uri == virtual_uri
                && state.virtual_text == virtual_doc.text
            {
                return extras;
            }
        }
        let map = DocMap::new(uri, &virtual_uri, &virtual_doc);
        let (method, params, next_version) = match &existing {
            Some(state) if state.sent => {
                let next = state.version + 1;
                (
                    "textDocument/didChange",
                    json!({
                        "textDocument": {"uri": virtual_uri, "version": next},
                        "contentChanges": [{"text": virtual_doc.text}]
                    }),
                    next,
                )
            }
            _ => (
                "textDocument/didOpen",
                json!({
                    "textDocument": {
                        "uri": virtual_uri,
                        "languageId": "python",
                        "version": 1,
                        "text": virtual_doc.text
                    }
                }),
                1,
            ),
        };
        let sent = match self.py.as_mut() {
            Some(py) => py.send_notification(method, params).is_ok(),
            None => false,
        };
        if !sent {
            let warn = self.warn_once(py_exit_warning);
            extras.extend(self.py_degrade(warn));
            return extras;
        }
        self.py_docs.insert(
            uri.to_string(),
            PyDocState {
                map,
                version: next_version,
                virtual_text: virtual_doc.text,
                sent: true,
            },
        );
        extras
    }

    fn close_py(&mut self) {
        self.pending_py.clear();
        self.py_status = PyStatus::Idle;
        self.py_root = None;
        self.py_started = None;
        self.py_restarts = 0;
        if let Some(py) = self.py.take() {
            py.close();
        }
    }

    /// Start the Python language server for `root` in a background thread.
    /// Returns false when spawning is not possible (shutdown or no event loop).
    fn spawn_python(&mut self, root: PathBuf) -> bool {
        if self.shutdown_requested {
            return false;
        }
        let Some(tx) = self.event_tx.clone() else {
            return false;
        };
        self.py_root = Some(root.clone());
        self.py_status = PyStatus::Starting;
        thread::spawn(move || {
            let (ev_tx, ev_rx) = mpsc::channel::<PyEvent>();
            let result = PyServer::spawn(&root, move |event| ev_tx.send(event).is_ok());
            let payload = result.map(|server| (server, ev_rx));
            let _ = tx.send(Event::PySpawned(payload));
        });
        true
    }

    fn warn_once(&mut self, make: fn() -> Value) -> Option<Value> {
        if self.py_warned {
            None
        } else {
            self.py_warned = true;
            Some(make())
        }
    }

    /// Drop the Python server state, clear stale Python diagnostics and
    /// re-publish pure NoteE diagnostics for affected open notes.
    fn py_degrade(&mut self, warning: Option<Value>) -> Vec<Value> {
        self.py = None;
        self.py_status = PyStatus::Failed;
        self.py_docs.clear();
        let stale: Vec<String> = self.py_diags.keys().cloned().collect();
        self.py_diags.clear();
        let mut out = Vec::new();
        if let Some(warning) = warning {
            out.push(warning);
        }
        for uri in stale {
            if self.docs.contains_key(&uri) {
                let version = self.docs.get(&uri).and_then(|doc| doc.version);
                out.push(self.merged_diagnostic_notification(&uri, version));
            }
        }
        out
    }

    fn write_py_degrade(
        &mut self,
        writer: &mut impl Write,
        warning: fn() -> Value,
    ) -> io::Result<()> {
        let warn = self.warn_once(warning);
        for message in self.py_degrade(warn) {
            write_message(writer, &message)?;
        }
        Ok(())
    }

    fn answer_pending_py(&mut self, writer: &mut impl Write) -> io::Result<()> {
        let pending: Vec<PendingPy> = self.pending_py.drain().map(|(_, p)| p).collect();
        for pending in pending {
            let response = json!({
                "jsonrpc": "2.0",
                "id": pending.client_id,
                "result": Value::Null
            });
            write_message(writer, &response)?;
        }
        Ok(())
    }

    fn cancel_py_request(&mut self, params: &Value, writer: &mut impl Write) -> io::Result<()> {
        let Some(id) = params.get("id") else {
            return Ok(());
        };
        let Some(py_id) = self
            .pending_py
            .iter()
            .find(|(_, pending)| &pending.client_id == id)
            .map(|(py_id, _)| *py_id)
        else {
            return Ok(());
        };
        let Some(pending) = self.pending_py.remove(&py_id) else {
            return Ok(());
        };
        if let Some(py) = self.py.as_mut() {
            let _ = py.send_notification("$/cancelRequest", json!({"id": py_id}));
        }
        let response = json!({
            "jsonrpc": "2.0",
            "id": pending.client_id,
            "error": {"code": -32800, "message": "request cancelled"}
        });
        write_message(writer, &response)
    }

    fn next_py_deadline(&self) -> Option<Instant> {
        self.pending_py
            .values()
            .map(|pending| pending.deadline)
            .min()
    }

    fn expire_py_pending(&mut self, writer: &mut impl Write) -> io::Result<()> {
        let now = Instant::now();
        let expired: Vec<i64> = self
            .pending_py
            .iter()
            .filter(|(_, pending)| pending.deadline <= now)
            .map(|(py_id, _)| *py_id)
            .collect();
        for py_id in expired {
            let Some(pending) = self.pending_py.remove(&py_id) else {
                continue;
            };
            if let Some(py) = self.py.as_mut() {
                let _ = py.send_notification("$/cancelRequest", json!({"id": py_id}));
            }
            let response = json!({
                "jsonrpc": "2.0",
                "id": pending.client_id,
                "result": Value::Null
            });
            write_message(writer, &response)?;
        }
        Ok(())
    }

    fn merged_diagnostic_notification(&self, uri: &str, version: Option<i64>) -> Value {
        let mut diagnostics = self.parse_diags.get(uri).cloned().unwrap_or_default();
        diagnostics.extend(self.py_diags.get(uri).cloned().unwrap_or_default());
        let mut params = Map::new();
        params.insert("uri".to_string(), json!(uri));
        if let Some(version) = version {
            params.insert("version".to_string(), json!(version));
        }
        params.insert("diagnostics".to_string(), Value::Array(diagnostics));
        json!({
            "jsonrpc": "2.0",
            "method": "textDocument/publishDiagnostics",
            "params": Value::Object(params)
        })
    }

    fn py_map_for_virtual(&self, virtual_uri: &str) -> Option<DocMap> {
        self.py_docs
            .values()
            .find(|state| state.map.virtual_uri == virtual_uri)
            .map(|state| state.map.clone())
    }

    fn forward_py_request(
        &mut self,
        id: &Value,
        method: &str,
        params: &Value,
        writer: &mut impl Write,
    ) -> io::Result<bool> {
        match method {
            "textDocument/hover"
            | "textDocument/definition"
            | "textDocument/completion"
            | "completionItem/resolve" => {}
            _ => return Ok(false),
        }
        if method == "completionItem/resolve" {
            let Some(virtual_uri) = params
                .get("data")
                .and_then(|data| data.get("uri"))
                .and_then(Value::as_str)
            else {
                return Ok(false);
            };
            let Some(map) = self.py_map_for_virtual(virtual_uri) else {
                return Ok(false);
            };
            if self.py.is_none() {
                return Ok(false);
            }
            let py_id = self.next_py_id;
            self.next_py_id += 1;
            let sent = match self.py.as_mut() {
                Some(py) => py.send_request(py_id, method, params.clone()).is_ok(),
                None => false,
            };
            if !sent {
                let response = json!({"jsonrpc": "2.0", "id": id, "result": params.clone()});
                write_message(writer, &response)?;
                self.write_py_degrade(writer, py_exit_warning)?;
                return Ok(true);
            }
            self.pending_py.insert(
                py_id,
                PendingPy {
                    client_id: id.clone(),
                    method: method.to_string(),
                    map,
                    deadline: Instant::now() + PY_REQUEST_TIMEOUT,
                },
            );
            return Ok(true);
        }
        let Some((uri, line0, character)) = position_params(params) else {
            return Ok(false);
        };
        let Some(map) = self.py_docs.get(&uri).map(|state| state.map.clone()) else {
            return Ok(false);
        };
        if !map.code_line(line0) {
            return Ok(false);
        }
        if self.py.is_none() {
            let response = json!({"jsonrpc": "2.0", "id": id, "result": Value::Null});
            write_message(writer, &response)?;
            return Ok(true);
        }
        let Some((py_line, py_char)) = map.to_python_position(line0, character) else {
            return Ok(false);
        };
        let mut mapped = params.clone();
        if let Some(object) = mapped.as_object_mut() {
            if let Some(text_document) = object
                .get_mut("textDocument")
                .and_then(Value::as_object_mut)
            {
                text_document.insert("uri".to_string(), json!(map.virtual_uri));
            }
            if let Some(position) = object.get_mut("position").and_then(Value::as_object_mut) {
                position.insert("line".to_string(), json!(py_line));
                position.insert("character".to_string(), json!(py_char));
            }
        }
        let py_id = self.next_py_id;
        self.next_py_id += 1;
        let sent = match self.py.as_mut() {
            Some(py) => py.send_request(py_id, method, mapped).is_ok(),
            None => false,
        };
        if !sent {
            let response = json!({"jsonrpc": "2.0", "id": id, "result": Value::Null});
            write_message(writer, &response)?;
            self.write_py_degrade(writer, py_exit_warning)?;
            return Ok(true);
        }
        self.pending_py.insert(
            py_id,
            PendingPy {
                client_id: id.clone(),
                method: method.to_string(),
                map,
                deadline: Instant::now() + PY_REQUEST_TIMEOUT,
            },
        );
        Ok(true)
    }

    fn handle_py_spawned(
        &mut self,
        result: io::Result<(PyServer, Receiver<PyEvent>)>,
        writer: &mut impl Write,
    ) -> io::Result<()> {
        if self.py_status != PyStatus::Starting || self.shutdown_requested {
            // A spawn finished after shutdown or after we already degraded;
            // dropping the result kills the child (PyServer's Drop).
            return Ok(());
        }
        match result {
            Ok((server, rx)) => {
                self.py = Some(server);
                self.py_status = PyStatus::Ready;
                self.py_started = Some(Instant::now());
                if let Some(tx) = self.event_tx.clone() {
                    thread::spawn(move || {
                        while let Ok(event) = rx.recv() {
                            if tx.send(Event::Py(event)).is_err() {
                                break;
                            }
                        }
                    });
                }
                let uris: Vec<String> = self
                    .py_docs
                    .iter()
                    .filter(|(_, state)| !state.sent)
                    .map(|(uri, _)| uri.clone())
                    .collect();
                for uri in uris {
                    let Some((virtual_uri, text)) = self
                        .py_docs
                        .get(&uri)
                        .map(|state| (state.map.virtual_uri.clone(), state.virtual_text.clone()))
                    else {
                        continue;
                    };
                    let sent = match self.py.as_mut() {
                        Some(py) => py
                            .send_notification(
                                "textDocument/didOpen",
                                json!({
                                    "textDocument": {
                                        "uri": virtual_uri,
                                        "languageId": "python",
                                        "version": 1,
                                        "text": text
                                    }
                                }),
                            )
                            .is_ok(),
                        None => false,
                    };
                    if !sent {
                        self.write_py_degrade(writer, py_exit_warning)?;
                        return Ok(());
                    }
                    if let Some(state) = self.py_docs.get_mut(&uri) {
                        state.sent = true;
                        state.version = 1;
                    }
                }
            }
            Err(_) => {
                let warn = self.warn_once(py_missing_warning);
                for message in self.py_degrade(warn) {
                    write_message(writer, &message)?;
                }
            }
        }
        Ok(())
    }

    fn handle_py_message(&mut self, message: &Value, writer: &mut impl Write) -> io::Result<()> {
        if let Some(method) = message.get("method").and_then(Value::as_str) {
            if message.get("id").is_some() {
                if let Some(py) = self.py.as_mut() {
                    let _ = py.reply_to_server_request(message);
                }
            } else if method == "textDocument/publishDiagnostics" {
                self.handle_py_diagnostics(message.get("params").unwrap_or(&Value::Null), writer)?;
            }
            return Ok(());
        }
        let Some(py_id) = message.get("id").and_then(Value::as_i64) else {
            return Ok(());
        };
        let Some(pending) = self.pending_py.remove(&py_id) else {
            return Ok(());
        };
        let response = finish_py_response(pending, message);
        write_message(writer, &response)
    }

    fn handle_py_diagnostics(&mut self, params: &Value, writer: &mut impl Write) -> io::Result<()> {
        let Some(uri) = params.get("uri").and_then(Value::as_str) else {
            return Ok(());
        };
        let Some((note_uri, map, state_version)) = self
            .py_docs
            .iter()
            .find(|(_, state)| state.sent && state.map.virtual_uri == uri)
            .map(|(note_uri, state)| (note_uri.clone(), state.map.clone(), state.version))
        else {
            return Ok(());
        };
        if let Some(version) = params.get("version").and_then(Value::as_i64) {
            if version != state_version {
                return Ok(());
            }
        }
        let raw = params
            .get("diagnostics")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let mapped = lsp_py::translate_diagnostics(&raw, &map);
        let previous = self
            .py_diags
            .insert(note_uri.clone(), mapped.clone())
            .unwrap_or_default();
        if mapped == previous {
            return Ok(());
        }
        if !self.docs.contains_key(&note_uri) {
            return Ok(());
        }
        let version = self.docs.get(&note_uri).and_then(|doc| doc.version);
        let notification = self.merged_diagnostic_notification(&note_uri, version);
        write_message(writer, &notification)
    }

    fn handle_py_closed(&mut self, writer: &mut impl Write) -> io::Result<()> {
        let was_running = self.py.take().is_some();
        self.answer_pending_py(writer)?;
        if !was_running {
            return Ok(());
        }
        if self.shutdown_requested {
            self.py_status = PyStatus::Idle;
            return Ok(());
        }
        if self
            .py_started
            .take()
            .is_some_and(|started| started.elapsed() >= PY_STABLE_UPTIME)
        {
            self.py_restarts = 0;
        }
        if self.py_docs.is_empty() {
            // Nothing to serve; the next @py edit starts a fresh server.
            self.py_status = PyStatus::Idle;
            return Ok(());
        }
        if self.py_restarts < PY_MAX_RESTARTS {
            if let Some(root) = self.py_root.clone() {
                self.py_restarts += 1;
                for state in self.py_docs.values_mut() {
                    state.sent = false;
                    state.version = 0;
                }
                if self.spawn_python(root) {
                    return Ok(());
                }
            }
        }
        self.write_py_degrade(writer, py_exit_warning)
    }

    fn current_index(&mut self) -> Option<&LinkIndex> {
        let root = self.root.clone()?;
        let stale = match &self.cache {
            Some(cached) => cached.generation != self.generation || cached.at.elapsed() > INDEX_TTL,
            None => true,
        };
        if stale {
            let root_abs = normalize_doc_path(&root);
            let mut overlays: Vec<(PathBuf, String)> = Vec::new();
            for doc in self.docs.values() {
                if let Some(path) = &doc.path {
                    let abs = normalize_doc_path(path);
                    if abs.starts_with(&root_abs) {
                        overlays.push((abs, doc.text.clone()));
                    }
                }
            }
            let built = LinkIndex::build_with_overlays(&root_abs, &overlays)
                .or_else(|_| LinkIndex::build(&root_abs))
                .ok();
            self.cache = Some(CachedIndex {
                generation: self.generation,
                at: Instant::now(),
                index: built,
            });
        }
        self.cache.as_ref().and_then(|cached| cached.index.as_ref())
    }

    fn vocabulary(&mut self) -> (Vec<String>, Vec<String>) {
        let Some(index) = self.current_index() else {
            return (Vec::new(), Vec::new());
        };
        let mut collections: BTreeSet<String> = index
            .stats
            .collections
            .iter()
            .filter(|stats| !stats.name.is_empty())
            .map(|stats| stats.name.clone())
            .collect();
        let root = fs::canonicalize(&index.root).unwrap_or_else(|_| PathBuf::from(&index.root));
        if let Ok(declared) = load_declared_collections(&root) {
            collections.extend(declared);
        }
        let mut tags = BTreeSet::new();
        for note in &index.notes {
            tags.extend(note.tags.iter().cloned());
        }
        (
            collections.into_iter().collect(),
            tags.into_iter().collect(),
        )
    }

    fn property_vocabulary(&mut self) -> PropertyVocabulary {
        let Some(index) = self.current_index() else {
            return PropertyVocabulary::default();
        };
        let mut keys: BTreeSet<String> = BTreeSet::new();
        let mut observed: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        for note in &index.notes {
            for (key, value) in &note.properties {
                keys.insert(key.clone());
                observed
                    .entry(key.clone())
                    .or_default()
                    .insert(value.clone());
            }
        }
        let mut values: BTreeMap<String, Vec<String>> = BTreeMap::new();
        let root = fs::canonicalize(&index.root).unwrap_or_else(|_| PathBuf::from(&index.root));
        if let Ok(config) = notee_core::load_property_config(&root) {
            for (key, order) in config.orders {
                keys.insert(key.clone());
                values.insert(key, order);
            }
        }
        for (key, observed_values) in observed {
            let entry = values.entry(key).or_default();
            for value in observed_values {
                if !entry.contains(&value) {
                    entry.push(value);
                }
            }
        }
        PropertyVocabulary {
            keys: keys.into_iter().collect(),
            values,
        }
    }

    fn doc_in_root(&self, path: &Path) -> bool {
        let Some(root) = &self.root else {
            return false;
        };
        let root_abs = normalize_doc_path(root);
        normalize_doc_path(path).starts_with(root_abs)
    }

    fn hover(&mut self, params: &Value) -> Option<Value> {
        let (uri, line0, character) = position_params(params)?;
        let (text, path) = self.doc_text_and_path(&uri)?;
        let line = text.lines().nth(line0 as usize)?.to_string();
        let col = position_to_byte(&line, character);
        let directive_line = directive_lines(&text)
            .get(line0 as usize)
            .copied()
            .unwrap_or(false);

        if directive_line && line.starts_with('@') {
            if let Some((name, end)) = directive_keyword(&line) {
                if col < end {
                    return Some(json!({
                        "contents": {"kind": "markdown", "value": directive_help(name)},
                        "range": line_range_json(line0, &line, 0, end)
                    }));
                }
            }
        }

        if !content_lines(&text).any(|(idx, _)| idx == line0 as usize) {
            return None;
        }
        let span = parse_line_links(&line)
            .into_iter()
            .find(|span| col >= span.start && col < span.end)?;
        let range = line_range_json(line0, &line, span.start, span.end);
        let canon = normalize_doc_path(&path);
        let in_root = self.doc_in_root(&path);
        let value = {
            if !in_root {
                format!("**`[[{}]]`**（当前笔记不在 NoteE 库内）", span.link.label())
            } else {
                let index = self.current_index();
                match index {
                    Some(index) => {
                        let in_index = index
                            .notes
                            .iter()
                            .any(|note| Path::new(&note.path) == canon.as_path());
                        if in_index {
                            // The note is indexed but this `[[...]]` is not one of
                            // its links (for example it sits inside a code block).
                            find_indexed_link(index, &canon, line0, span.start)
                                .map(|link| link_hover_markdown(index, link))?
                        } else {
                            format!(
                                "**`[[{}]]`**（当前没有可用的笔记库索引）",
                                span.link.label()
                            )
                        }
                    }
                    None => format!(
                        "**`[[{}]]`**（当前没有可用的笔记库索引）",
                        span.link.label()
                    ),
                }
            }
        };
        Some(json!({
            "contents": {"kind": "markdown", "value": value},
            "range": range
        }))
    }

    fn definition(&mut self, params: &Value) -> Option<Value> {
        let (uri, line0, character) = position_params(params)?;
        let (text, path) = self.doc_text_and_path(&uri)?;
        let line = text.lines().nth(line0 as usize)?;
        let col = position_to_byte(line, character);
        if !content_lines(&text).any(|(idx, _)| idx == line0 as usize) {
            return None;
        }
        let span = parse_line_links(line)
            .into_iter()
            .find(|span| col >= span.start && col < span.end)?;
        let canon = normalize_doc_path(&path);
        let index = self.current_index()?;
        let link = find_indexed_link(index, &canon, line0, span.start)?;
        if link.status != ResolutionStatus::Ok || link.heading_missing {
            return None;
        }
        let target = PathBuf::from(link.target_path.as_deref()?);
        let target_line = link.heading_line.unwrap_or(1).saturating_sub(1);
        Some(json!({
            "uri": path_to_uri(&target),
            "range": {
                "start": {"line": target_line, "character": 0},
                "end": {"line": target_line, "character": 0}
            }
        }))
    }

    fn completion(&mut self, params: &Value) -> Option<Value> {
        let (uri, line0, character) = position_params(params)?;
        let (text, path) = self.doc_text_and_path(&uri)?;
        let line = text.lines().nth(line0 as usize)?.to_string();
        if !line.starts_with('@') {
            return None;
        }
        if !directive_lines(&text)
            .get(line0 as usize)
            .copied()
            .unwrap_or(false)
        {
            return None;
        }
        let col = position_to_byte(&line, character);
        let (collections, tags, properties) = if self.doc_in_root(&path) {
            let (collections, tags) = self.vocabulary();
            (collections, tags, self.property_vocabulary())
        } else {
            (Vec::new(), Vec::new(), PropertyVocabulary::default())
        };
        let suggestions = completions_with(&line, col, &collections, &tags, &properties);
        if suggestions.is_empty() {
            return None;
        }
        let items: Vec<Value> = suggestions
            .iter()
            .map(|suggestion| completion_item(suggestion, &line, line0))
            .collect();
        Some(Value::Array(items))
    }

    fn doc_text_and_path(&self, uri: &str) -> Option<(String, PathBuf)> {
        let doc = self.docs.get(uri)?;
        let path = doc.path.clone()?;
        Some((doc.text.clone(), path))
    }
}

fn initialize_root(params: &Value) -> Option<PathBuf> {
    if let Some(folders) = params.get("workspaceFolders").and_then(Value::as_array) {
        for folder in folders {
            if let Some(uri) = folder.get("uri").and_then(Value::as_str) {
                if let Some(path) = uri_to_path(uri) {
                    return Some(path);
                }
            }
        }
    }
    if let Some(uri) = params.get("rootUri").and_then(Value::as_str) {
        if let Some(path) = uri_to_path(uri) {
            return Some(path);
        }
    }
    params
        .get("rootPath")
        .and_then(Value::as_str)
        .map(PathBuf::from)
}

fn position_params(params: &Value) -> Option<(String, u32, u32)> {
    let uri = params
        .get("textDocument")?
        .get("uri")?
        .as_str()?
        .to_string();
    let position = params.get("position")?;
    let line = u32::try_from(position.get("line")?.as_u64()?).ok()?;
    let character = u32::try_from(position.get("character")?.as_u64()?).ok()?;
    Some((uri, line, character))
}

/// Convert all parser errors for a note into LSP diagnostics (whole-line ranges).
fn diagnostics_for(text: &str) -> Vec<Value> {
    let mut errors = parse_note_errors(text);
    errors.sort_by_key(|error| error.line);
    errors
        .into_iter()
        .filter_map(|error| {
            let line_text = text.lines().nth(error.line.checked_sub(1)?)?;
            let end = utf16_len(line_text);
            Some(json!({
                "range": {
                    "start": {"line": error.line - 1, "character": 0},
                    "end": {"line": error.line - 1, "character": end}
                },
                "severity": 1,
                "code": "parse",
                "source": "notee",
                "message": error.message
            }))
        })
        .collect()
}

fn py_missing_warning() -> Value {
    json!({
        "jsonrpc": "2.0",
        "method": "window/showMessage",
        "params": {
            "type": 2,
            "message": "NoteE: 未找到或无法启动 Python 语言服务器（basedpyright-langserver / pyright-langserver），@py 代码补全与实时诊断不可用。可运行 `uv tool install basedpyright` 后重开编辑器，或用 NOTEE_PY_LSP 指定命令。"
        }
    })
}

fn py_exit_warning() -> Value {
    json!({
        "jsonrpc": "2.0",
        "method": "window/showMessage",
        "params": {
            "type": 2,
            "message": "NoteE: Python 语言服务器（basedpyright）已退出或多次重启失败，@py 代码补全与实时诊断已降级；重新打开编辑器可重试，或用 NOTEE_PY_LSP 指定命令。"
        }
    })
}

fn finish_py_response(pending: PendingPy, message: &Value) -> Value {
    let id = pending.client_id;
    if let Some(error) = message.get("error") {
        return json!({"jsonrpc": "2.0", "id": id, "error": error});
    }
    let result = message.get("result").cloned().unwrap_or(Value::Null);
    let translated = match pending.method.as_str() {
        "textDocument/hover" => lsp_py::translate_hover(result, &pending.map),
        "textDocument/definition" => lsp_py::translate_definition(result, &pending.map),
        "textDocument/completion" => lsp_py::translate_completion(result, &pending.map),
        "completionItem/resolve" => lsp_py::translate_resolved_item(result, &pending.map),
        _ => result,
    };
    json!({"jsonrpc": "2.0", "id": id, "result": translated})
}

fn percent_decode(input: &str) -> Option<String> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hi = (bytes[i + 1] as char).to_digit(16)?;
            let lo = (bytes[i + 2] as char).to_digit(16)?;
            out.push((hi * 16 + lo) as u8);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

fn uri_to_path(uri: &str) -> Option<PathBuf> {
    let rest = uri.strip_prefix("file://")?;
    let rest = rest.strip_prefix("localhost").unwrap_or(rest);
    percent_decode(rest).map(PathBuf::from)
}

pub(crate) fn path_to_uri(path: &Path) -> String {
    let raw = path.to_string_lossy();
    let mut out = String::from("file://");
    for byte in raw.as_bytes() {
        let byte = *byte;
        let unreserved =
            byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~' | b'/');
        if unreserved {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

fn normalize_doc_path(path: &Path) -> PathBuf {
    if let Ok(abs) = fs::canonicalize(path) {
        return abs;
    }
    if let (Some(parent), Some(name)) = (path.parent(), path.file_name()) {
        if let Ok(parent) = fs::canonicalize(parent) {
            return parent.join(name);
        }
    }
    path.to_path_buf()
}

fn detect_vault_root(path: &Path) -> Option<PathBuf> {
    let abs = normalize_doc_path(path);
    let mut dir = abs.parent()?.to_path_buf();
    loop {
        if dir.join(".notee").is_file() {
            return Some(dir);
        }
        let parent = dir.parent()?.to_path_buf();
        dir = parent;
    }
}

fn floor_char_boundary(text: &str, byte: usize) -> usize {
    let mut byte = byte.min(text.len());
    while byte > 0 && !text.is_char_boundary(byte) {
        byte -= 1;
    }
    byte
}

fn position_to_byte(line: &str, character: u32) -> usize {
    let mut units = 0u32;
    for (idx, ch) in line.char_indices() {
        if units >= character {
            return idx;
        }
        units += ch.len_utf16() as u32;
    }
    line.len()
}

fn byte_to_utf16(line: &str, byte: usize) -> u32 {
    let byte = floor_char_boundary(line, byte);
    line[..byte].encode_utf16().count() as u32
}

fn utf16_len(text: &str) -> u32 {
    text.encode_utf16().count() as u32
}

fn line_range_json(line0: u32, line: &str, start: usize, end: usize) -> Value {
    json!({
        "start": {"line": line0, "character": byte_to_utf16(line, start)},
        "end": {"line": line0, "character": byte_to_utf16(line, end)}
    })
}

/// Split a line's leading `@keyword` token; returns `("", 1)` for a lone `@`.
fn directive_keyword(line: &str) -> Option<(&str, usize)> {
    let body = line.strip_prefix('@')?;
    let len = body
        .bytes()
        .take_while(|b| b.is_ascii_alphanumeric() || *b == b'_')
        .count();
    Some((&body[..len], 1 + len))
}

fn directive_help(name: &str) -> String {
    if name.is_empty() {
        return "行首的 `@` 需要转义：写成 `\\@` 才会作为普通正文。NoteE 指令：`@py`、`@end`、`@input`、`@query`、`@property`、`@trigger`、`@output`。".to_string();
    }
    match DIRECTIVES.iter().find(|directive| directive.name == name) {
        Some(directive) => format!("`@{name}`\n\n{}", directive.help),
        None => format!(
            "未知指令 `@{name}`。NoteE 支持的指令：`@py`、`@end`、`@input`、`@query`、`@property`、`@trigger`、`@output`。"
        ),
    }
}

fn find_indexed_link<'a>(
    index: &'a LinkIndex,
    canon: &Path,
    line0: u32,
    start_col: usize,
) -> Option<&'a IndexedLink> {
    let entry = index
        .notes
        .iter()
        .find(|note| Path::new(&note.path) == canon)?;
    entry
        .links
        .iter()
        .find(|link| link.line == line0 as usize + 1 && link.start_col == start_col)
}

fn link_hover_markdown(index: &LinkIndex, link: &IndexedLink) -> String {
    let root = Path::new(&index.root);
    let relative = |path: &str| -> String {
        Path::new(path)
            .strip_prefix(root)
            .map(|path| path.display().to_string())
            .unwrap_or_else(|_| path.to_string())
    };
    match link.status {
        ResolutionStatus::Ok => {
            let target_path = link.target_path.as_deref().unwrap_or("");
            let target = index.notes.iter().find(|note| note.path == target_path);
            let mut out = format!("**`[[{}]]`** → `{}`", link.label, relative(target_path));
            if let Some(target) = target {
                out.push_str(&format!("\n\n标题：{}", target.title));
                if let Some(collection) = &target.collection {
                    out.push_str(&format!("　·　合集：{collection}"));
                }
            }
            if let Some(anchor) = &link.anchor {
                match link.heading_line {
                    Some(line) => out.push_str(&format!("\n\n标题锚点 `#{anchor}` → 第 {line} 行")),
                    None if link.heading_missing => {
                        out.push_str(&format!("\n\n⚠ 找不到标题 `#{anchor}`"));
                    }
                    None => {}
                }
            }
            out
        }
        ResolutionStatus::Ambiguous => {
            let mut out = format!("**`[[{}]]`** 匹配到多篇笔记：", link.label);
            for path in &link.matches {
                out.push_str(&format!("\n- `{}`", relative(path)));
            }
            out
        }
        ResolutionStatus::Broken => {
            if link.heading_missing {
                format!(
                    "⚠ 找不到标题 `#{}`（当前笔记或目标笔记里没有这个标题）",
                    link.anchor.clone().unwrap_or_default()
                )
            } else if link.target.is_empty() {
                format!(
                    "⚠ 当前笔记里找不到标题 `#{}`",
                    link.anchor.clone().unwrap_or_default()
                )
            } else {
                format!("**`[[{}]]`**：目标笔记不存在", link.label)
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Suggestion {
    edit_start: usize,
    edit_end: usize,
    label: String,
    kind: u32,
    detail: Option<String>,
    documentation: Option<String>,
    new_text: String,
}

#[derive(Debug, Clone, Default)]
struct PropertyVocabulary {
    keys: Vec<String>,
    values: BTreeMap<String, Vec<String>>,
}

fn key_suggestions(
    keys: &[String],
    prefix: &str,
    edit_start: usize,
    edit_end: usize,
) -> Vec<Suggestion> {
    keys.iter()
        .filter(|key| key.starts_with(prefix))
        .map(|key| Suggestion {
            edit_start,
            edit_end,
            label: key.clone(),
            kind: KIND_PROPERTY,
            detail: Some(
                match key.as_str() {
                    "collection" => "合集名",
                    "tag" => "标签",
                    "sort" => "排序方式",
                    _ => "属性",
                }
                .to_string(),
            ),
            documentation: None,
            new_text: key.clone(),
        })
        .collect()
}

fn escape_value(value: &str) -> String {
    value.replace('\\', "\\\\").replace('"', "\\\"")
}

#[cfg(test)]
fn completions(line: &str, col: usize, collections: &[String], tags: &[String]) -> Vec<Suggestion> {
    completions_with(line, col, collections, tags, &PropertyVocabulary::default())
}

fn completion_operator(token: &str) -> Option<(usize, usize)> {
    let bytes = token.as_bytes();
    let mut in_quotes = false;
    let mut escaped = false;
    let mut i = 0;
    while i < token.len() {
        let byte = bytes[i];
        if in_quotes {
            if escaped {
                escaped = false;
            } else if byte == b'\\' {
                escaped = true;
            } else if byte == b'"' {
                in_quotes = false;
            }
            i += 1;
            continue;
        }
        if byte == b'"' {
            in_quotes = true;
            i += 1;
            continue;
        }
        if matches!(token.get(i..i + 2), Some(">=") | Some("<=") | Some("!=")) {
            return Some((i, i + 2));
        }
        if matches!(byte, b'=' | b'>' | b'<') {
            return Some((i, i + 1));
        }
        i += 1;
    }
    None
}

fn completions_with(
    line: &str,
    col: usize,
    collections: &[String],
    tags: &[String],
    property_vocab: &PropertyVocabulary,
) -> Vec<Suggestion> {
    let col = floor_char_boundary(line, col);
    let Some((keyword, kw_end)) = directive_keyword(line) else {
        return Vec::new();
    };
    if col < 1 {
        return Vec::new();
    }
    if col <= kw_end {
        let prefix = &line[1..col];
        if col == kw_end && DIRECTIVES.iter().any(|directive| directive.name == prefix) {
            return Vec::new();
        }
        return DIRECTIVES
            .iter()
            .filter(|directive| directive.name.starts_with(prefix))
            .map(|directive| Suggestion {
                edit_start: 1,
                edit_end: kw_end,
                label: directive.name.to_string(),
                kind: KIND_KEYWORD,
                detail: Some(directive.summary.to_string()),
                documentation: Some(directive.help.to_string()),
                new_text: directive.name.to_string(),
            })
            .collect();
    }
    let mut keys: Vec<String> = match keyword {
        "property" => PROPERTY_KEYS.iter().map(|key| (*key).to_string()).collect(),
        "query" => QUERY_KEYS.iter().map(|key| (*key).to_string()).collect(),
        _ => return Vec::new(),
    };
    keys.extend(property_vocab.keys.iter().cloned());

    let bytes = line.as_bytes();
    let mut token_start: Option<usize> = None;
    let mut in_quotes = false;
    let mut escaped = false;
    let mut i = kw_end;
    while i < col {
        let byte = bytes[i];
        if in_quotes {
            if escaped {
                escaped = false;
            } else if byte == b'\\' {
                escaped = true;
            } else if byte == b'"' {
                in_quotes = false;
            }
            i += 1;
            continue;
        }
        match byte {
            b' ' | b'\t' => {
                if let Some(start) = token_start {
                    // The parser keeps natural spaces after list commas inside
                    // the same argument (`tag="a", "b"`); mirror that.
                    if !line[start..i].trim_end().ends_with(',') {
                        token_start = None;
                    }
                }
            }
            b'"' => {
                token_start.get_or_insert(i);
                in_quotes = true;
            }
            _ => {
                token_start.get_or_insert(i);
            }
        }
        i += 1;
    }

    let Some(token_start) = token_start else {
        let before = line[kw_end..col].trim();
        if before.is_empty() {
            return if keyword == "property" {
                key_suggestions(&keys, "", col, col)
            } else {
                Vec::new()
            };
        }
        if before.ends_with('=') {
            return key_suggestions(&keys, "", col, col);
        }
        return Vec::new();
    };
    let token = &line[token_start..col];
    let Some((op_start, op_end)) = completion_operator(token) else {
        if token.contains('"') {
            return Vec::new();
        }
        let mut token_end = col;
        while token_end < line.len() {
            let byte = bytes[token_end];
            if matches!(byte, b' ' | b'\t' | b'=' | b'>' | b'<' | b'!' | b'"') {
                break;
            }
            token_end += 1;
        }
        return key_suggestions(&keys, token, token_start, token_end);
    };

    let key = token[..op_start].trim();
    let value_offset = token_start + op_end;
    let value_raw = &line[value_offset..col];
    let values: Vec<String> = match (keyword, key) {
        (_, "collection") => collections.to_vec(),
        (_, "tag") => tags.to_vec(),
        ("query", "sort") => {
            let mut sorts: Vec<String> = SORTS.iter().map(|sort| (*sort).to_string()).collect();
            for custom in &property_vocab.keys {
                sorts.push(custom.clone());
                sorts.push(format!("-{custom}"));
            }
            sorts
        }
        _ => property_vocab.values.get(key).cloned().unwrap_or_default(),
    };
    if values.is_empty() {
        return Vec::new();
    }
    let detail = match key {
        "collection" => "合集",
        "tag" => "标签",
        "sort" => "排序",
        _ => "属性",
    };

    // Find the current list item (after the last unquoted comma) and whether
    // the cursor is inside an unclosed quoted string.
    let mut item_start = 0usize;
    let mut quoted = false;
    let mut escaped = false;
    let mut list_used_quotes = false;
    let mut pos = 0usize;
    while pos < value_raw.len() {
        let byte = value_raw.as_bytes()[pos];
        if quoted {
            if escaped {
                escaped = false;
            } else if byte == b'\\' {
                escaped = true;
            } else if byte == b'"' {
                quoted = false;
            }
            pos += 1;
            continue;
        }
        match byte {
            b'"' => {
                quoted = true;
                list_used_quotes = true;
            }
            b',' => item_start = pos + 1,
            _ => {}
        }
        pos += 1;
    }
    let item = &value_raw[item_start..];
    let item_trim_start = item_start + (item.len() - item.trim_start().len());
    let item_trimmed = item.trim_start();
    let quoted_item = item_trimmed.starts_with('"');
    if !quoted && value_raw[item_start..].contains('"') {
        // Cursor is after a closing quote; nothing to complete in this item.
        return Vec::new();
    }
    let edit_end = if quoted {
        let mut end = col;
        let mut escaped = false;
        while end < line.len() {
            let byte = bytes[end];
            if escaped {
                escaped = false;
            } else if byte == b'\\' {
                escaped = true;
            } else if byte == b'"' {
                break;
            }
            end += 1;
        }
        end
    } else {
        let mut end = col;
        while end < line.len() {
            let byte = bytes[end];
            if matches!(byte, b',' | b' ' | b'\t' | b'"') {
                break;
            }
            end += 1;
        }
        end
    };
    let edit_start = if quoted_item {
        value_offset + item_trim_start + 1
    } else {
        value_offset + item_trim_start
    };
    let prefix = if quoted_item {
        &value_raw[item_trim_start + 1..]
    } else {
        item_trimmed
    };
    let prefix_lower = prefix.to_lowercase();
    values
        .into_iter()
        .filter(|value| value.to_lowercase().starts_with(&prefix_lower))
        .map(|value| {
            let new_text = if quoted_item {
                escape_value(&value)
            } else if list_used_quotes
                || value.chars().any(char::is_whitespace)
                || value.contains('"')
                || value.contains(',')
            {
                format!("\"{}\"", escape_value(&value))
            } else {
                value.clone()
            };
            Suggestion {
                edit_start,
                edit_end,
                label: value.clone(),
                kind: KIND_VALUE,
                detail: Some(detail.to_string()),
                documentation: None,
                new_text,
            }
        })
        .collect()
}

fn completion_item(suggestion: &Suggestion, line: &str, line0: u32) -> Value {
    let mut item = Map::new();
    item.insert("label".to_string(), json!(suggestion.label));
    item.insert("kind".to_string(), json!(suggestion.kind));
    if let Some(detail) = &suggestion.detail {
        item.insert("detail".to_string(), json!(detail));
    }
    if let Some(documentation) = &suggestion.documentation {
        item.insert(
            "documentation".to_string(),
            json!({"kind": "markdown", "value": documentation}),
        );
    }
    item.insert(
        "textEdit".to_string(),
        json!({
            "range": line_range_json(line0, line, suggestion.edit_start, suggestion.edit_end),
            "newText": suggestion.new_text
        }),
    );
    Value::Object(item)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn labels(suggestions: &[Suggestion]) -> Vec<&str> {
        suggestions
            .iter()
            .map(|suggestion| suggestion.label.as_str())
            .collect()
    }

    #[test]
    fn uri_round_trips_spaces_and_unicode() {
        let path = Path::new("/home/example/notes/中文 空格/note#1.md");
        let uri = path_to_uri(path);
        assert_eq!(
            uri,
            "file:///home/example/notes/%E4%B8%AD%E6%96%87%20%E7%A9%BA%E6%A0%BC/note%231.md"
        );
        assert_eq!(uri_to_path(&uri).as_deref(), Some(path));
        assert_eq!(
            uri_to_path("file:///tmp/a.md"),
            Some(PathBuf::from("/tmp/a.md"))
        );
        assert_eq!(uri_to_path("untitled:Untitled-1"), None);
    }

    #[test]
    fn utf16_positions_handle_cjk_and_surrogates() {
        let line = "中文😀ab";
        // 中(1) 文(1) 😀(2) a(1) b(1)
        assert_eq!(byte_to_utf16(line, "中".len()), 1);
        assert_eq!(byte_to_utf16(line, "中文".len()), 2);
        assert_eq!(byte_to_utf16(line, "中文😀".len()), 4);
        assert_eq!(position_to_byte(line, 0), 0);
        assert_eq!(position_to_byte(line, 2), "中文".len());
        assert_eq!(position_to_byte(line, 4), "中文😀".len());
        assert_eq!(position_to_byte(line, 99), line.len());
    }

    #[test]
    fn diagnostics_cover_every_error_with_line_ranges() {
        let text = "# 标题\n@unknown thing\n@property collection=\"a\"\n@trigger cron=\"99 99 * * *\"\n@input bad-name\n";
        let diagnostics = diagnostics_for(text);
        assert_eq!(diagnostics.len(), 3, "{diagnostics:?}");
        for (diag, line) in diagnostics.iter().zip([1, 3, 4]) {
            assert_eq!(diag["range"]["start"]["line"], line);
            assert_eq!(diag["range"]["start"]["character"], 0);
            assert_eq!(diag["severity"], 1);
            assert_eq!(diag["source"], "notee");
            assert_eq!(diag["code"], "parse");
        }
        assert!(diagnostics[0]["message"]
            .as_str()
            .unwrap()
            .contains("unknown directive"));
        assert!(
            diagnostics[1]["message"]
                .as_str()
                .unwrap()
                .contains("invalid time")
                || diagnostics[1]["message"].as_str().unwrap().contains("cron")
        );
        assert!(diagnostics[2]["message"]
            .as_str()
            .unwrap()
            .contains("invalid input name"));
    }

    #[test]
    fn diagnostics_report_unclosed_code_block_at_its_start_line() {
        let diagnostics = diagnostics_for("x\n@py\nprint(1)\n");
        assert_eq!(diagnostics.len(), 1);
        assert_eq!(diagnostics[0]["range"]["start"]["line"], 1);
        assert!(diagnostics[0]["message"]
            .as_str()
            .unwrap()
            .contains("unclosed `@py`"));
    }

    #[test]
    fn completions_offer_directives_and_keys() {
        let all = completions("@", 1, &[], &[]);
        assert_eq!(
            labels(&all),
            vec!["py", "end", "input", "query", "property", "trigger", "output"]
        );
        let filtered = completions("@pr", 3, &[], &[]);
        assert_eq!(labels(&filtered), vec!["property"]);
        assert_eq!((filtered[0].edit_start, filtered[0].edit_end), (1, 3));
        // Typing a complete directive name must not suggest itself again.
        assert!(completions("@property", 9, &[], &[]).is_empty());

        let keys = completions("@property ", 10, &[], &[]);
        assert_eq!(labels(&keys), vec!["collection", "tag"]);
        assert_eq!((keys[0].edit_start, keys[0].edit_end), (10, 10));

        let partial_key = completions("@property coll", 14, &[], &[]);
        assert_eq!(labels(&partial_key), vec!["collection"]);
        assert_eq!(
            (partial_key[0].edit_start, partial_key[0].edit_end),
            (10, 14)
        );

        let line = "@query todos = ";
        let query_keys = completions(line, line.len(), &[], &[]);
        assert_eq!(labels(&query_keys), vec!["collection", "tag", "sort"]);
        assert_eq!(
            (query_keys[0].edit_start, query_keys[0].edit_end),
            (line.len(), line.len())
        );
        let line = "@query todos ";
        assert!(completions(line, line.len(), &[], &[]).is_empty());
        let line = "@query ";
        assert!(completions(line, line.len(), &[], &[]).is_empty());
    }

    #[test]
    fn completions_offer_property_and_query_values() {
        let collections = vec!["学习".to_string(), "工作 安排".to_string()];
        let tags = vec!["期末".to_string(), "复习".to_string()];
        let line = "@property collection=\"";
        let values = completions(line, line.len(), &collections, &tags);
        assert_eq!(labels(&values), vec!["学习", "工作 安排"]);
        assert_eq!(values[0].detail.as_deref(), Some("合集"));
        // Inside an open quote: replace between the quotes, keep them.
        let line = "@property collection=\"学";
        let quote = line.rfind('"').unwrap();
        let quoted = completions(line, line.len(), &collections, &tags);
        assert_eq!(labels(&quoted), vec!["学习"]);
        assert_eq!(
            (quoted[0].edit_start, quoted[0].edit_end),
            (quote + 1, line.len())
        );
        assert_eq!(quoted[0].new_text, "学习");
        // Value with a space needs quotes when inserted unquoted.
        let line = "@property collection=工";
        let unquoted = completions(line, line.len(), &collections, &tags);
        assert_eq!(labels(&unquoted), vec!["工作 安排"]);
        assert_eq!(unquoted[0].new_text, "\"工作 安排\"");
        assert_eq!(
            (unquoted[0].edit_start, unquoted[0].edit_end),
            (line.find('=').unwrap() + 1, line.len())
        );
        // Cursor after the closing quote: no completion.
        let line = "@property collection=\"学习\"";
        assert!(completions(line, line.len(), &collections, &tags).is_empty());

        let line = "@property tag=\"期末\",复";
        let tag_list = completions(line, line.len(), &collections, &tags);
        assert_eq!(labels(&tag_list), vec!["复习"]);
        assert_eq!(tag_list[0].new_text, "\"复习\"");
        assert_eq!(
            (tag_list[0].edit_start, tag_list[0].edit_end),
            (line.rfind(',').unwrap() + 1, line.len())
        );
        let line = "@property tag=\"期末\",\"复";
        let quoted_tag = completions(line, line.len(), &collections, &tags);
        assert_eq!(labels(&quoted_tag), vec!["复习"]);
        assert_eq!(quoted_tag[0].new_text, "复习");
        assert_eq!(
            (quoted_tag[0].edit_start, quoted_tag[0].edit_end),
            (line.rfind('"').unwrap() + 1, line.len())
        );
        let line = "@property tag=\"期末\",";
        let new_tag = completions(line, line.len(), &collections, &tags);
        assert_eq!(labels(&new_tag), vec!["期末", "复习"]);
        assert_eq!(new_tag[0].new_text, "\"期末\"");
        assert_eq!(
            (new_tag[0].edit_start, new_tag[0].edit_end),
            (line.len(), line.len())
        );
        // Natural spaces after a list comma (allowed by the parser).
        let line = "@property tag=\"期末\", ";
        let spaced = completions(line, line.len(), &collections, &tags);
        assert_eq!(labels(&spaced), vec!["期末", "复习"]);
        assert_eq!(spaced[1].new_text, "\"复习\"");
        assert_eq!(
            (spaced[0].edit_start, spaced[0].edit_end),
            (line.len(), line.len())
        );
        let line = "@property tag=\"期末\", 复";
        let spaced = completions(line, line.len(), &collections, &tags);
        assert_eq!(labels(&spaced), vec!["复习"]);
        assert_eq!(
            (spaced[0].edit_start, spaced[0].edit_end),
            (line.rfind(' ').unwrap() + 1, line.len())
        );
        // A value containing a comma must be quoted when inserted bare.
        let comma_tags = vec!["a,b".to_string()];
        let line = "@property tag=";
        let comma = completions(line, line.len(), &[], &comma_tags);
        assert_eq!(comma[0].new_text, "\"a,b\"");

        let line = "@query todos = sort=-";
        let sorts = completions(line, line.len(), &collections, &tags);
        assert_eq!(labels(&sorts), vec!["-mtime", "-title", "-path"]);
        let line = "@property sort=-";
        assert!(completions(line, line.len(), &collections, &tags).is_empty());
    }

    #[test]
    fn completions_offer_custom_property_keys_values_and_sorts() {
        let mut values = BTreeMap::new();
        values.insert(
            "priority".to_string(),
            vec!["P3".to_string(), "P2".to_string(), "P1".to_string()],
        );
        values.insert(
            "status".to_string(),
            vec!["todo".to_string(), "doing".to_string()],
        );
        let props = PropertyVocabulary {
            keys: vec!["priority".to_string(), "status".to_string()],
            values,
        };
        let keys = completions_with("@property ", 10, &[], &[], &props);
        assert_eq!(
            labels(&keys),
            vec!["collection", "tag", "priority", "status"]
        );
        let partial = completions_with("@property sta", 14, &[], &[], &props);
        assert_eq!(labels(&partial), vec!["status"]);
        assert_eq!(partial[0].detail.as_deref(), Some("属性"));
        let query_keys = completions_with("@query todos = ", 16, &[], &[], &props);
        assert_eq!(
            labels(&query_keys),
            vec!["collection", "tag", "sort", "priority", "status"]
        );

        let line = "@query todos = priority>=\"P";
        let values = completions_with(line, line.len(), &[], &[], &props);
        assert_eq!(labels(&values), vec!["P3", "P2", "P1"]);
        assert_eq!(values[0].detail.as_deref(), Some("属性"));
        assert_eq!(values[0].edit_start, line.rfind('"').unwrap() + 1);
        let line = "@property status=";
        let status_values = completions_with(line, line.len(), &[], &[], &props);
        assert_eq!(labels(&status_values), vec!["todo", "doing"]);
        let line = "@query todos = status!=\"d";
        let quoted = completions_with(line, line.len(), &[], &[], &props);
        assert_eq!(labels(&quoted), vec!["doing"]);
        assert_eq!(quoted[0].new_text, "doing");

        let line = "@query todos = sort=";
        let sorts = completions_with(line, line.len(), &[], &[], &props);
        let labels = labels(&sorts);
        assert!(labels.contains(&"priority"));
        assert!(labels.contains(&"-priority"));
        let line = "@property unknown=";
        assert!(completions_with(line, line.len(), &[], &[], &props).is_empty());
    }

    #[test]
    fn completions_do_not_fire_in_prose_or_with_wrong_directive() {
        for line in ["hello @property ", "@trigger at 21:30", "  @property "] {
            assert!(completions(line, line.len(), &[], &[]).is_empty(), "{line}");
        }
    }

    #[test]
    fn directive_help_covers_known_stray_and_unknown() {
        assert!(directive_help("property").contains("@property"));
        assert!(directive_help("property").contains(".notee-properties.json"));
        assert!(directive_help("query").contains("properties"));
        assert!(directive_help("").contains("\\@"));
        assert!(directive_help("nope").contains("未知指令"));
    }

    #[test]
    fn read_and_write_messages_round_trip() {
        let message = json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {}});
        let mut buffer = Vec::new();
        write_message(&mut buffer, &message).unwrap();
        assert!(buffer.starts_with(b"Content-Length: "));
        let mut reader = BufReader::new(buffer.as_slice());
        match read_message(&mut reader).unwrap().unwrap() {
            Frame::Message(decoded) => assert_eq!(decoded, message),
            Frame::ParseError => panic!("expected a valid message"),
        }
        assert!(read_message(&mut reader).unwrap().is_none());

        let mut reader = BufReader::new(b"Content-Length: 5\r\n\r\n{bad}".as_slice());
        assert!(matches!(
            read_message(&mut reader).unwrap(),
            Some(Frame::ParseError)
        ));
    }
}
