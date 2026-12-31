use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::Instant;

use serde_json::{json, Map, Value};

use super::text::position_params;
use super::*;
use crate::lsp_py::{self, DocMap, PyEvent, PyServer};
use crate::lsp_rpc::write_message;

impl Server {
    pub(super) fn virtual_uri_for(&self, uri: &str, path: &Path) -> String {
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

    pub(super) fn sync_py_doc(&mut self, uri: &str, path: &Path, text: &str) -> Vec<Value> {
        let mut extras = Vec::new();
        if !self.py_enabled {
            return extras;
        }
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

    pub(super) fn close_py(&mut self) {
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
    pub(super) fn spawn_python(&mut self, root: PathBuf) -> bool {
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

    pub(super) fn warn_once(&mut self, make: fn() -> Value) -> Option<Value> {
        if self.py_warned {
            None
        } else {
            self.py_warned = true;
            Some(make())
        }
    }

    /// Drop the Python server state, clear stale Python diagnostics and
    /// re-publish pure NoteE diagnostics for affected open notes.
    pub(super) fn py_degrade(&mut self, warning: Option<Value>) -> Vec<Value> {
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

    pub(super) fn write_py_degrade(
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

    pub(super) fn answer_pending_py(&mut self, writer: &mut impl Write) -> io::Result<()> {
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

    pub(super) fn cancel_py_request(
        &mut self,
        params: &Value,
        writer: &mut impl Write,
    ) -> io::Result<()> {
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
            "error": {"code": -32800, "message": tr!("请求已取消", "request cancelled")}
        });
        write_message(writer, &response)
    }

    pub(super) fn next_py_deadline(&self) -> Option<Instant> {
        self.pending_py
            .values()
            .map(|pending| pending.deadline)
            .min()
    }

    pub(super) fn expire_py_pending(&mut self, writer: &mut impl Write) -> io::Result<()> {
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

    pub(super) fn merged_diagnostic_notification(&self, uri: &str, version: Option<i64>) -> Value {
        let mut diagnostics = self.parse_diags.get(uri).cloned().unwrap_or_default();
        diagnostics.extend(self.dependency_diags.get(uri).cloned().unwrap_or_default());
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

    pub(super) fn py_map_for_virtual(&self, virtual_uri: &str) -> Option<DocMap> {
        self.py_docs
            .values()
            .find(|state| state.map.virtual_uri == virtual_uri)
            .map(|state| state.map.clone())
    }

    pub(super) fn forward_py_request(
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
            let Some(mapped) = lsp_py::completion_for_python(params, &map) else {
                return Ok(false);
            };
            let py_id = self.next_py_id;
            self.next_py_id += 1;
            let sent = match self.py.as_mut() {
                Some(py) => py.send_request(py_id, method, mapped).is_ok(),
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

    pub(super) fn handle_py_spawned(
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

    pub(super) fn handle_py_message(
        &mut self,
        message: &Value,
        writer: &mut impl Write,
    ) -> io::Result<()> {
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

    pub(super) fn handle_py_diagnostics(
        &mut self,
        params: &Value,
        writer: &mut impl Write,
    ) -> io::Result<()> {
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

    pub(super) fn handle_py_closed(&mut self, writer: &mut impl Write) -> io::Result<()> {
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
}

fn py_missing_warning() -> Value {
    json!({
        "jsonrpc": "2.0",
        "method": "window/showMessage",
        "params": {
            "type": 2,
            "message": tr!("NoteE: 未找到或无法启动 Python 语言服务器（basedpyright-langserver / pyright-langserver），@py 代码补全与实时诊断不可用。可运行 `uv tool install basedpyright` 后重开编辑器，或用 NOTEE_PY_LSP 指定命令。", "NoteE: Could not start basedpyright-langserver or pyright-langserver. @py completions and live diagnostics are unavailable. Run `uv tool install basedpyright` and reopen the editor, or set NOTEE_PY_LSP.")
        }
    })
}

fn py_exit_warning() -> Value {
    json!({
        "jsonrpc": "2.0",
        "method": "window/showMessage",
        "params": {
            "type": 2,
            "message": tr!("NoteE: Python 语言服务器（basedpyright）已退出或多次重启失败，@py 代码补全与实时诊断已降级；重新打开编辑器可重试，或用 NOTEE_PY_LSP 指定命令。", "NoteE: The Python language server (basedpyright) exited or failed to restart. @py completions and live diagnostics are degraded. Reopen the editor to retry, or set NOTEE_PY_LSP.")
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
