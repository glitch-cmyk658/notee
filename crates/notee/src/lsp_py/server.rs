use std::io::{self, BufReader};
use std::path::Path;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::lsp_rpc::{read_message, write_message, Frame};

use super::process::python_lsp_command;

/// Events from the Python language server reader thread.
pub enum PyEvent {
    Message(Value),
    Closed,
}

fn py_capabilities() -> Value {
    json!({
        "workspace": {
            "configuration": true,
            "workspaceFolders": true
        },
        "window": {
            "workDoneProgress": true
        },
        "textDocument": {
            "synchronization": {
                "dynamicRegistration": false,
                "willSave": false,
                "didSave": true
            },
            "publishDiagnostics": {
                "relatedInformation": true,
                "versionSupport": true,
                "tagSupport": {"valueSet": [1, 2]}
            },
            "completion": {
                "dynamicRegistration": false,
                "contextSupport": true,
                "completionItem": {
                    "snippetSupport": false,
                    "documentationFormat": ["markdown", "plaintext"],
                    "labelDetailsSupport": true,
                    // Do not resolve `additionalTextEdits`: pyright then sends
                    // auto-import edits in the original completion list, where
                    // items that would rewrite the injected header can be
                    // dropped consistently instead of inserted half-broken.
                    "resolveSupport": {"properties": ["documentation", "detail"]}
                }
            },
            "hover": {
                "dynamicRegistration": false,
                "contentFormat": ["markdown", "plaintext"]
            },
            "definition": {
                "dynamicRegistration": false,
                "linkSupport": false
            }
        }
    })
}

fn configuration_response(params: &Value) -> Value {
    let items = params
        .get("items")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        let section = item.get("section").and_then(Value::as_str).unwrap_or("");
        let value = match section {
            "basedpyright" => json!({
                "analysis": {
                    "typeCheckingMode": "basic",
                    "diagnosticMode": "openFilesOnly"
                }
            }),
            "basedpyright.analysis" => json!({
                "typeCheckingMode": "basic",
                "diagnosticMode": "openFilesOnly"
            }),
            "python" | "python.analysis" => json!({}),
            _ => Value::Null,
        };
        out.push(value);
    }
    Value::Array(out)
}

/// Owned `basedpyright-langserver`/`pyright-langserver` child process. The
/// constructor performs the initialize handshake synchronously, then a reader
/// thread forwards notifications/responses through the `on_event` callback.
pub struct PyServer {
    child: Child,
    stdin: ChildStdin,
    workspace_folders: Value,
}

impl PyServer {
    pub fn spawn(
        root: &Path,
        on_event: impl Fn(PyEvent) -> bool + Send + 'static,
    ) -> io::Result<Self> {
        let mut parts = python_lsp_command().ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                tr!(
                    "找不到 Python 语言服务器（basedpyright-langserver/pyright-langserver）",
                    "no Python language server found (basedpyright-langserver/pyright-langserver)"
                ),
            )
        })?;
        let program = parts.remove(0);
        let mut child = Command::new(&program)
            .args(&parts)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let stdin = child.stdin.take().ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::BrokenPipe,
                tr!("无法获取标准输入", "missing stdin"),
            )
        })?;
        let stdout = child.stdout.take().ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::BrokenPipe,
                tr!("无法获取标准输出", "missing stdout"),
            )
        })?;
        let root_uri = crate::lsp::path_to_uri(root);
        let folder_name = root
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("workspace")
            .to_string();
        let workspace_folders = json!([{"uri": root_uri, "name": folder_name}]);
        let mut server = Self {
            child,
            stdin,
            workspace_folders: workspace_folders.clone(),
        };
        const PY_INIT_TIMEOUT: Duration = Duration::from_secs(5);
        server.send(&json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "processId": null,
                "clientInfo": {"name": "notee-lsp", "version": env!("CARGO_PKG_VERSION")},
                "rootUri": root_uri,
                "rootPath": root.to_string_lossy(),
                "workspaceFolders": workspace_folders,
                "capabilities": py_capabilities(),
                "initializationOptions": {}
            }
        }))?;
        let (rx_tx, rx) = mpsc::channel::<io::Result<Option<Frame>>>();
        thread::spawn(move || {
            let mut reader = BufReader::new(stdout);
            loop {
                let result = read_message(&mut reader);
                let stop = matches!(&result, Ok(None) | Err(_));
                if rx_tx.send(result).is_err() {
                    break;
                }
                if stop {
                    break;
                }
            }
        });
        let deadline = Instant::now() + PY_INIT_TIMEOUT;
        loop {
            let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    tr!(
                        "Python 语言服务器初始化超时",
                        "python language server initialize timed out"
                    ),
                ));
            };
            let frame = match rx.recv_timeout(remaining) {
                Ok(result) => result?,
                Err(RecvTimeoutError::Timeout) => {
                    return Err(io::Error::new(
                        io::ErrorKind::TimedOut,
                        tr!(
                            "Python 语言服务器初始化超时",
                            "python language server initialize timed out"
                        ),
                    ));
                }
                Err(RecvTimeoutError::Disconnected) => {
                    return Err(io::Error::new(
                        io::ErrorKind::UnexpectedEof,
                        tr!(
                            "Python 语言服务器在初始化期间关闭",
                            "python language server closed during initialize"
                        ),
                    ));
                }
            };
            match frame {
                Some(Frame::Message(message)) => {
                    let is_initialize_response =
                        message.get("method").is_none() && message.get("id") == Some(&json!(1));
                    if is_initialize_response {
                        if let Some(error) = message.get("error") {
                            return Err(io::Error::other(message!(
                                "Python 语言服务器初始化失败：{error}",
                                "python language server initialize failed: {error}"
                            )));
                        }
                        break;
                    }
                    if message.get("method").is_some() && message.get("id").is_some() {
                        server.reply_to_server_request(&message)?;
                    }
                }
                Some(Frame::ParseError) => continue,
                None => {
                    return Err(io::Error::new(
                        io::ErrorKind::UnexpectedEof,
                        tr!(
                            "Python 语言服务器在初始化期间关闭",
                            "python language server closed during initialize"
                        ),
                    ))
                }
            }
        }
        server.send(&json!({"jsonrpc": "2.0", "method": "initialized", "params": {}}))?;
        thread::spawn(move || {
            while let Ok(result) = rx.recv() {
                match result {
                    Ok(Some(Frame::Message(message))) => {
                        if !on_event(PyEvent::Message(message)) {
                            break;
                        }
                    }
                    Ok(Some(Frame::ParseError)) => continue,
                    Ok(None) | Err(_) => {
                        let _ = on_event(PyEvent::Closed);
                        break;
                    }
                }
            }
        });
        Ok(server)
    }

    fn send(&mut self, message: &Value) -> io::Result<()> {
        write_message(&mut self.stdin, message)
    }

    pub fn send_notification(&mut self, method: &str, params: Value) -> io::Result<()> {
        self.send(&json!({"jsonrpc": "2.0", "method": method, "params": params}))
    }

    pub fn send_request(&mut self, id: i64, method: &str, params: Value) -> io::Result<()> {
        self.send(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}))
    }

    pub fn reply_to_server_request(&mut self, message: &Value) -> io::Result<()> {
        let Some(method) = message.get("method").and_then(Value::as_str) else {
            return Ok(());
        };
        let Some(id) = message.get("id").cloned() else {
            return Ok(());
        };
        let params = message.get("params").cloned().unwrap_or(Value::Null);
        let result = match method {
            "workspace/configuration" => configuration_response(&params),
            "workspace/workspaceFolders" => self.workspace_folders.clone(),
            _ => Value::Null,
        };
        self.send(&json!({"jsonrpc": "2.0", "id": id, "result": result}))
    }

    pub fn close(mut self) {
        let _ = self.send(&json!({
            "jsonrpc": "2.0",
            "id": 9_999_999,
            "method": "shutdown",
            "params": null
        }));
        let _ = self.send(&json!({"jsonrpc": "2.0", "method": "exit", "params": null}));
        for _ in 0..30 {
            if matches!(self.child.try_wait(), Ok(Some(_))) {
                return;
            }
            thread::sleep(Duration::from_millis(10));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Drop for PyServer {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
