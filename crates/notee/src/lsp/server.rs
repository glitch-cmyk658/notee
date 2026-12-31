use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::io::{self, ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::time::Instant;

use notee_core::{load_declared_collections, LinkIndex};
use serde_json::{json, Value};

use super::completion::PropertyVocabulary;
use super::text::{
    detect_vault_root, diagnostics_for, initialize_root, normalize_doc_path, uri_to_path,
};
use super::*;
use crate::lsp_py::PyEvent;
use crate::lsp_rpc::{write_message, Frame};

impl Server {
    pub(super) fn new(explicit_root: Option<PathBuf>, py_enabled: bool) -> Self {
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
            py_enabled,
            py_status: PyStatus::Idle,
            py_warned: false,
            py_root: None,
            py_started: None,
            py_restarts: 0,
            py_docs: HashMap::new(),
            pending_py: HashMap::new(),
            next_py_id: 1,
            dependency_diags: HashMap::new(),
            parse_diags: HashMap::new(),
            py_diags: HashMap::new(),
        }
    }

    pub(super) fn serve(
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
                                "error": {"code": -32700, "message": tr!("解析错误", "parse error")}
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
                                "error": {"code": -32600, "message": tr!("服务器正在关闭", "server is shutting down")}
                            });
                            write_message(writer, &response)?;
                            continue;
                        }
                        if !self.initialized && method != "initialize" {
                            let response = json!({
                                "jsonrpc": "2.0",
                                "id": id,
                                "error": {"code": -32002, "message": tr!("服务器尚未初始化", "server not initialized")}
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

    pub(super) fn handle_request(
        &mut self,
        method: &str,
        params: &Value,
    ) -> Result<Value, (i64, String)> {
        match method {
            "initialize" => {
                if self.initialized {
                    return Err((
                        -32600,
                        tr!("服务器已初始化", "server already initialized").to_string(),
                    ));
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
            _ => Err((
                -32601,
                message!("找不到方法：{method}", "method not found: {method}"),
            )),
        }
    }

    pub(super) fn handle_notification(&mut self, method: &str, params: &Value) -> Vec<Value> {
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

    pub(super) fn initialize(&mut self, params: &Value) -> Value {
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

    pub(super) fn adopt_root(&mut self, root: PathBuf) {
        let root = fs::canonicalize(&root).unwrap_or(root);
        if self.root.as_deref() != Some(root.as_path()) {
            self.root = Some(root);
            self.generation += 1;
        }
    }

    pub(super) fn did_open(&mut self, params: &Value) -> Vec<Value> {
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
        let changed = self.refresh_dependencies(uri);
        let mut out = vec![self.merged_diagnostic_notification(uri, version)];
        out.extend(changed);
        if let Some(path) = py_path {
            out.extend(self.sync_py_doc(uri, &path, text));
        }
        out
    }

    pub(super) fn did_change(&mut self, params: &Value) -> Vec<Value> {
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
        let check_links =
            self.docs.values().any(|d| d.text.contains("@depends")) || text.contains("@depends");
        let Some(doc) = self.docs.get_mut(uri) else {
            return Vec::new();
        };
        // Re-resolve when a title or declaration changes, not on each
        // keystroke in a Python block or the body of a long report.
        let refresh = check_links && {
            let old = notee_core::parse_note_lenient(&doc.text);
            let new = notee_core::parse_note_lenient(text);
            old.title != new.title || old.depends != new.depends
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
        let changed = if refresh {
            self.refresh_dependencies(uri)
        } else {
            Vec::new()
        };
        let mut out = vec![self.merged_diagnostic_notification(uri, version)];
        out.extend(changed);
        out.extend(extras);
        out
    }

    pub(super) fn did_save(&mut self, params: &Value) -> Vec<Value> {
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
        let changed = self.refresh_dependencies(uri);
        let mut out = vec![self.merged_diagnostic_notification(uri, version)];
        out.extend(changed);
        out.extend(extras);
        out
    }

    pub(super) fn did_close(&mut self, params: &Value) -> Vec<Value> {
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
        self.dependency_diags.remove(&uri);
        let mut out = vec![json!({
            "jsonrpc": "2.0",
            "method": "textDocument/publishDiagnostics",
            "params": {"uri": uri, "diagnostics": []}
        })];
        out.extend(self.refresh_dependencies(&uri));
        out
    }

    fn refresh_dependencies(&mut self, current: &str) -> Vec<Value> {
        let Some(root) = &self.root else {
            return Vec::new();
        };
        if !self.docs.values().any(|d| d.text.contains("@depends")) {
            self.dependency_diags.clear();
            return Vec::new();
        }
        let buffers: Vec<_> = self
            .docs
            .values()
            .filter_map(|doc| Some((normalize_doc_path(doc.path.as_deref()?), doc.text.as_str())))
            .collect();
        let mut issues =
            notee_core::depends::editor_diagnostics(root, &buffers, crate::language::current())
                .unwrap_or_default();
        let mut out = Vec::new();
        for (uri, doc) in &self.docs {
            let Some(path) = &doc.path else { continue };
            let errors = issues.remove(&normalize_doc_path(path)).unwrap_or_default();
            let diagnostics = super::text::line_diagnostics(&doc.text, errors, "dependency");
            if self
                .dependency_diags
                .get(uri)
                .map(Vec::as_slice)
                .unwrap_or_default()
                != diagnostics
            {
                self.dependency_diags.insert(uri.clone(), diagnostics);
                if uri != current {
                    out.push(self.merged_diagnostic_notification(uri, doc.version));
                }
            }
        }
        out
    }

    pub(super) fn current_index(&mut self) -> Option<&LinkIndex> {
        let root = self.root.clone()?;
        let stale = match &self.cache {
            Some(cached) => cached.generation != self.generation || cached.at.elapsed() > INDEX_TTL,
            None => true,
        };
        if stale {
            let root_abs = normalize_doc_path(&root);
            let mut overlays = Vec::new();
            for doc in self.docs.values() {
                if let Some(path) = &doc.path {
                    let abs = normalize_doc_path(path);
                    if abs.starts_with(&root_abs) {
                        overlays.push((abs, doc.text.as_str()));
                    }
                }
            }
            let built = LinkIndex::build_with_buffers(
                &root_abs,
                overlays.iter().map(|(path, text)| (path.as_path(), *text)),
            )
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

    pub(super) fn vocabulary(&mut self) -> (Vec<String>, Vec<String>) {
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

    pub(super) fn property_vocabulary(&mut self) -> PropertyVocabulary {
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

    pub(super) fn doc_in_root(&self, path: &Path) -> bool {
        let Some(root) = &self.root else {
            return false;
        };
        let root_abs = normalize_doc_path(root);
        normalize_doc_path(path).starts_with(root_abs)
    }

    pub(super) fn doc_text_and_path(&self, uri: &str) -> Option<(String, PathBuf)> {
        let doc = self.docs.get(uri)?;
        let path = doc.path.clone()?;
        Some((doc.text.clone(), path))
    }
}
