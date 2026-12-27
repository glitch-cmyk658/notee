//! Python language-server proxy helpers for `notee lsp`.
//!
//! NoteE notes live in Markdown, so running a Python language server directly
//! on the note would not work. Instead we flatten every `@py ... @end` block
//! (including an unclosed trailing block while the user is typing) into a
//! virtual Python document whose lines line up with the note, prepend a short
//! header that declares the injected `@input` / `@query` variables, and map
//! positions, ranges, URIs and diagnostics between the two views.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{self, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

use notee_core::markdown::py_code_flags;
use notee_core::parse_note_lenient;
use serde_json::{json, Value};

use crate::lsp_rpc::{read_message, write_message, Frame};

pub const PY_LSP_ENV: &str = "NOTEE_PY_LSP";

/// A virtual Python document built from a note.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VirtualDoc {
    pub text: String,
    /// Number of injected declaration lines prepended to `text`.
    pub header_lines: u32,
    /// Header line (0-based) -> note directive line (0-based) for injected
    /// declarations, so go-to-definition on an `@input`/`@query` variable can
    /// jump to its directive instead of leaking a virtual header line.
    pub header_to_note: BTreeMap<u32, u32>,
    /// 0-based note lines that are Python code inside `@py` blocks.
    pub code_lines: BTreeSet<u32>,
    /// Number of lines in the note (same as the note's LSP line count).
    pub line_count: u32,
}

/// Build the virtual Python document for a note.
pub fn build_virtual(source: &str) -> VirtualDoc {
    let doc = parse_note_lenient(source);
    let mut header: Vec<String> = Vec::new();
    let mut header_to_note: BTreeMap<u32, u32> = BTreeMap::new();
    if !doc.queries.is_empty() {
        let query_line = doc.queries[0].line.saturating_sub(1) as u32;
        // `from typing import TypedDict` and the blank line are not mapped;
        // the class and its field definitions belong to the first @query.
        header.push("from typing import TypedDict".to_string());
        header.push(String::new());
        header.push("class _NoteeQueryNote(TypedDict):".to_string());
        header.push("    title: str".to_string());
        header.push("    text: str".to_string());
        header.push("    collection: str | None".to_string());
        header.push("    tags: list[str]".to_string());
        header.push("    path: str".to_string());
        header.push(String::new());
        for line in 2..=7u32 {
            header_to_note.insert(line, query_line);
        }
    }
    header.push("__name__: str = \"__main__\"".to_string());
    header.push("__file__: str = \"\"".to_string());
    let mut injected = BTreeSet::new();
    injected.insert("__name__".to_string());
    injected.insert("__file__".to_string());
    injected.insert("_NoteeQueryNote".to_string());
    for input in &doc.inputs {
        if is_py_keyword(&input.name) || !injected.insert(input.name.clone()) {
            continue;
        }
        header_to_note.insert(header.len() as u32, input.line.saturating_sub(1) as u32);
        header.push(format!("{}: str = str()", input.name));
    }
    for query in &doc.queries {
        if is_py_keyword(&query.var) || !injected.insert(query.var.clone()) {
            continue;
        }
        header_to_note.insert(header.len() as u32, query.line.saturating_sub(1) as u32);
        header.push(format!("{}: list[_NoteeQueryNote] = []", query.var));
    }
    let header_lines = header.len() as u32;

    let note_lines: Vec<&str> = source.lines().collect();
    let flags = py_code_flags(source);
    let mut lines = header;
    lines.reserve(note_lines.len());
    for (idx, line) in note_lines.iter().enumerate() {
        if flags.get(idx).copied().unwrap_or(false) {
            lines.push((*line).to_string());
        } else {
            lines.push(String::new());
        }
    }
    let code_lines = flags
        .iter()
        .enumerate()
        .filter_map(|(idx, &flag)| flag.then_some(idx as u32))
        .collect();
    VirtualDoc {
        text: lines.join("\n"),
        header_lines,
        header_to_note,
        code_lines,
        line_count: note_lines.len() as u32,
    }
}

fn is_py_keyword(name: &str) -> bool {
    matches!(
        name,
        "False"
            | "None"
            | "True"
            | "and"
            | "as"
            | "assert"
            | "async"
            | "await"
            | "break"
            | "class"
            | "continue"
            | "def"
            | "del"
            | "elif"
            | "else"
            | "except"
            | "finally"
            | "for"
            | "from"
            | "global"
            | "if"
            | "import"
            | "in"
            | "is"
            | "lambda"
            | "nonlocal"
            | "not"
            | "or"
            | "pass"
            | "raise"
            | "return"
            | "try"
            | "while"
            | "with"
            | "yield"
    )
}

/// Mapping between one note URI and its virtual Python URI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocMap {
    pub note_uri: String,
    pub virtual_uri: String,
    pub header_lines: u32,
    pub header_to_note: BTreeMap<u32, u32>,
    pub code_lines: BTreeSet<u32>,
    pub line_count: u32,
}

impl DocMap {
    pub fn new(
        note_uri: impl Into<String>,
        virtual_uri: impl Into<String>,
        doc: &VirtualDoc,
    ) -> Self {
        Self {
            note_uri: note_uri.into(),
            virtual_uri: virtual_uri.into(),
            header_lines: doc.header_lines,
            header_to_note: doc.header_to_note.clone(),
            code_lines: doc.code_lines.clone(),
            line_count: doc.line_count,
        }
    }

    pub fn code_line(&self, line: u32) -> bool {
        self.code_lines.contains(&line)
    }

    pub fn to_python_position(&self, line: u32, character: u32) -> Option<(u32, u32)> {
        self.code_line(line)
            .then(|| (line + self.header_lines, character))
    }

    fn max_line(&self) -> u64 {
        u64::from(self.line_count.saturating_sub(1))
    }

    fn map_line(&self, line: u64) -> Option<u64> {
        let mapped = line.checked_sub(u64::from(self.header_lines))?;
        (mapped <= self.max_line()).then_some(mapped)
    }

    pub fn header_line_target(&self, virtual_line: u32) -> Option<u32> {
        self.header_to_note.get(&virtual_line).copied()
    }

    /// Map an LSP range from virtual coordinates to note coordinates. Returns
    /// `None` when the range starts inside the injected header or past the
    /// note's last line.
    pub fn map_range(&self, range: &Value) -> Option<Value> {
        let start = range.get("start")?;
        let end = range.get("end")?;
        let start_line = start.get("line")?.as_u64()?;
        let start_char = start.get("character")?.as_u64()?;
        let end_line = end.get("line")?.as_u64()?;
        let end_char = end.get("character")?.as_u64()?;
        let new_start = self.map_line(start_line)?;
        let new_end = end_line
            .checked_sub(u64::from(self.header_lines))
            .unwrap_or(new_start)
            .min(self.max_line());
        let (new_end_line, new_end_char) =
            if new_end < new_start || (new_end == new_start && end_char < start_char) {
                (new_start, start_char)
            } else {
                (new_end, end_char)
            };
        Some(json!({
            "start": {"line": new_start, "character": start_char},
            "end": {"line": new_end_line, "character": new_end_char}
        }))
    }
}

fn map_text_edit(edit: &Value, map: &DocMap) -> Option<Value> {
    let range = edit.get("range")?;
    let mapped = map.map_range(range)?;
    let mut out = edit.clone();
    out["range"] = mapped;
    Some(out)
}

pub fn translate_hover(result: Value, map: &DocMap) -> Value {
    if result.is_null() {
        return Value::Null;
    }
    let mut result = result;
    if let Some(range) = result.get("range").cloned() {
        match map.map_range(&range) {
            Some(mapped) => result["range"] = mapped,
            None => {
                if let Some(object) = result.as_object_mut() {
                    object.remove("range");
                }
            }
        }
    }
    result
}

/// Map a virtual header position to its note directive line, if it has one.
fn header_range(map: &DocMap, range: &Value) -> Option<Value> {
    let line = range.pointer("/start/line")?.as_u64()? as u32;
    let note_line = map.header_line_target(line)?;
    Some(json!({
        "start": {"line": note_line, "character": 0},
        "end": {"line": note_line, "character": 0}
    }))
}

/// Map a Location from virtual to note coordinates. `None` means the location
/// points into the injected header without a matching directive and must be
/// dropped rather than leaking virtual line numbers.
fn translate_location(location: &Value, map: &DocMap) -> Option<Value> {
    let mut out = location.clone();
    let Some(uri) = location.get("uri").and_then(Value::as_str) else {
        return Some(out);
    };
    if uri != map.virtual_uri {
        return Some(out);
    }
    let range = location.get("range")?;
    let mapped = match map.map_range(range) {
        Some(mapped) => mapped,
        None => header_range(map, range)?,
    };
    out["uri"] = json!(map.note_uri);
    out["range"] = mapped;
    Some(out)
}

fn translate_location_link(link: &Value, map: &DocMap) -> Option<Value> {
    let mut out = link.clone();
    if let Some(range) = link.get("originSelectionRange").cloned() {
        match map.map_range(&range) {
            Some(mapped) => out["originSelectionRange"] = mapped,
            None => {
                if let Some(object) = out.as_object_mut() {
                    object.remove("originSelectionRange");
                }
            }
        }
    }
    let target_matches =
        link.get("targetUri").and_then(Value::as_str) == Some(map.virtual_uri.as_str());
    if target_matches {
        let target_range = link.get("targetRange")?;
        let target_selection = link.get("targetSelectionRange").unwrap_or(target_range);
        let map_target = |range: &Value| map.map_range(range).or_else(|| header_range(map, range));
        out["targetUri"] = json!(map.note_uri);
        out["targetRange"] = map_target(target_range)?;
        out["targetSelectionRange"] = map_target(target_selection)?;
    }
    Some(out)
}

pub fn translate_definition(result: Value, map: &DocMap) -> Value {
    match result {
        Value::Null => Value::Null,
        Value::Array(items) => {
            let mapped: Vec<Value> = items
                .iter()
                .filter_map(|item| {
                    if item.get("targetUri").is_some() {
                        translate_location_link(item, map)
                    } else {
                        translate_location(item, map)
                    }
                })
                .collect();
            if mapped.is_empty() {
                Value::Null
            } else {
                Value::Array(mapped)
            }
        }
        Value::Object(object) if object.contains_key("targetUri") => {
            translate_location_link(&Value::Object(object), map).unwrap_or(Value::Null)
        }
        other => translate_location(&other, map).unwrap_or(Value::Null),
    }
}

fn translate_completion_item(item: &Value, map: &DocMap) -> Option<Value> {
    let mut out = item.clone();
    if let Some(edit) = item.get("textEdit") {
        out["textEdit"] = map_text_edit(edit, map)?;
    }
    if let Some(edits) = item.get("additionalTextEdits").and_then(Value::as_array) {
        let mapped: Vec<Value> = edits
            .iter()
            .map(|edit| map_text_edit(edit, map))
            .collect::<Option<Vec<_>>>()?;
        out["additionalTextEdits"] = Value::Array(mapped);
    }
    Some(out)
}

pub fn translate_completion(result: Value, map: &DocMap) -> Value {
    match result {
        Value::Array(items) => Value::Array(
            items
                .iter()
                .filter_map(|item| translate_completion_item(item, map))
                .collect(),
        ),
        Value::Object(mut object) => {
            if let Some(items) = object.get("items").and_then(Value::as_array).cloned() {
                let mapped = items
                    .iter()
                    .filter_map(|item| translate_completion_item(item, map))
                    .collect();
                object.insert("items".to_string(), Value::Array(mapped));
            }
            Value::Object(object)
        }
        other => other,
    }
}

pub fn translate_resolved_item(mut item: Value, map: &DocMap) -> Value {
    if let Some(edit) = item.get("textEdit").cloned() {
        match map_text_edit(&edit, map) {
            Some(mapped) => item["textEdit"] = mapped,
            None => {
                if let Some(object) = item.as_object_mut() {
                    object.remove("textEdit");
                }
            }
        }
    }
    if let Some(edits) = item
        .get("additionalTextEdits")
        .and_then(Value::as_array)
        .cloned()
    {
        let mapped: Vec<Value> = edits
            .iter()
            .filter_map(|edit| map_text_edit(edit, map))
            .collect();
        if mapped.is_empty() {
            if let Some(object) = item.as_object_mut() {
                object.remove("additionalTextEdits");
            }
        } else {
            item["additionalTextEdits"] = Value::Array(mapped);
        }
    }
    item
}

/// Map pyright diagnostics to note coordinates, dropping anything that points
/// into the injected header.
pub fn translate_diagnostics(diagnostics: &[Value], map: &DocMap) -> Vec<Value> {
    let mut out = Vec::new();
    for diagnostic in diagnostics {
        let Some(range) = diagnostic.get("range") else {
            continue;
        };
        let Some(mapped_range) = map.map_range(range) else {
            continue;
        };
        let Some(start_line) = mapped_range.pointer("/start/line").and_then(Value::as_u64) else {
            continue;
        };
        let start_line = start_line as u32;
        if !map.code_line(start_line) {
            continue;
        }
        let mut mapped_range = mapped_range;
        let end_line = mapped_range
            .pointer("/end/line")
            .and_then(Value::as_u64)
            .unwrap_or(u64::from(start_line)) as u32;
        if !map.code_line(end_line) {
            let start_char = mapped_range
                .pointer("/start/character")
                .and_then(Value::as_u64)
                .unwrap_or(0);
            mapped_range["end"] = json!({
                "line": start_line,
                "character": start_char
            });
        }
        let mut diagnostic = diagnostic.clone();
        diagnostic["range"] = mapped_range;
        if let Some(related) = diagnostic
            .get("relatedInformation")
            .and_then(Value::as_array)
            .cloned()
        {
            let mut mapped_related = Vec::new();
            for info in &related {
                let Some(location) = info.get("location") else {
                    continue;
                };
                let Some(mapped_location) = translate_location(location, map) else {
                    continue;
                };
                let mut info_out = info.clone();
                info_out["location"] = mapped_location;
                mapped_related.push(info_out);
            }
            diagnostic["relatedInformation"] = Value::Array(mapped_related);
        }
        out.push(diagnostic);
    }
    out
}

/// Events from the Python language server reader thread.
pub enum PyEvent {
    Message(Value),
    Closed,
}

pub fn find_in_path(name: &str) -> Option<PathBuf> {
    if name.contains('/') {
        let path = PathBuf::from(name);
        return is_executable(&path).then_some(path);
    }
    let mut dirs: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|paths| std::env::split_paths(&paths).collect())
        .unwrap_or_default();
    if let Some(home) = std::env::var_os("HOME") {
        let local = PathBuf::from(home).join(".local/bin");
        if !dirs.contains(&local) {
            dirs.push(local);
        }
    }
    for dir in dirs {
        let candidate = dir.join(name);
        if is_executable(&candidate) {
            return Some(candidate);
        }
    }
    None
}

fn is_executable(path: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::metadata(path)
            .map(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
            .unwrap_or(false)
    }
    #[cfg(not(unix))]
    {
        path.is_file()
    }
}

/// Resolve the Python language server command. `NOTEE_PY_LSP` overrides
/// auto-detection (whitespace-separated command + args; empty disables it);
/// `--stdio` is appended when missing.
pub fn python_lsp_command() -> Option<Vec<String>> {
    if let Some(raw) = std::env::var_os(PY_LSP_ENV) {
        let mut parts: Vec<String> = raw
            .to_string_lossy()
            .split_whitespace()
            .map(str::to_string)
            .collect();
        if parts.is_empty() {
            return None;
        }
        if !parts.iter().any(|arg| arg == "--stdio") {
            parts.push("--stdio".to_string());
        }
        if let Some(path) = find_in_path(&parts[0]) {
            parts[0] = path.to_string_lossy().into_owned();
        }
        return Some(parts);
    }
    for name in ["basedpyright-langserver", "pyright-langserver"] {
        if let Some(path) = find_in_path(name) {
            return Some(vec![
                path.to_string_lossy().into_owned(),
                "--stdio".to_string(),
            ]);
        }
    }
    None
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
                "no Python language server found (basedpyright-langserver/pyright-langserver)",
            )
        })?;
        let program = parts.remove(0);
        let mut child = Command::new(&program)
            .args(&parts)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| io::Error::new(io::ErrorKind::BrokenPipe, "missing stdin"))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| io::Error::new(io::ErrorKind::BrokenPipe, "missing stdout"))?;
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
                    "python language server initialize timed out",
                ));
            };
            let frame = match rx.recv_timeout(remaining) {
                Ok(result) => result?,
                Err(RecvTimeoutError::Timeout) => {
                    return Err(io::Error::new(
                        io::ErrorKind::TimedOut,
                        "python language server initialize timed out",
                    ));
                }
                Err(RecvTimeoutError::Disconnected) => {
                    return Err(io::Error::new(
                        io::ErrorKind::UnexpectedEof,
                        "python language server closed during initialize",
                    ));
                }
            };
            match frame {
                Some(Frame::Message(message)) => {
                    let is_initialize_response =
                        message.get("method").is_none() && message.get("id") == Some(&json!(1));
                    if is_initialize_response {
                        if let Some(error) = message.get("error") {
                            return Err(io::Error::other(format!(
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
                        "python language server closed during initialize",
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn virtual_doc_flattens_blocks_and_injects_variables() {
        let source = "@property collection=\"学习\"\n# T\n\n@input greeting=\"hi\"\n@query todos = collection=\"学习\"\n\n@py\nprint(greeting)\n@end\n\nx\n";
        let doc = build_virtual(source);
        assert_eq!(doc.line_count, 11);
        assert_eq!(doc.code_lines, BTreeSet::from([7]));
        assert_eq!(doc.header_lines, 13);
        let lines: Vec<&str> = doc.text.split('\n').collect();
        assert_eq!(
            lines.len(),
            doc.header_lines as usize + doc.line_count as usize
        );
        assert_eq!(lines[9], "__name__: str = \"__main__\"");
        assert_eq!(lines[10], "__file__: str = \"\"");
        assert_eq!(lines[11], "greeting: str = str()");
        assert_eq!(lines[12], "todos: list[_NoteeQueryNote] = []");
        assert!(doc.text.contains("class _NoteeQueryNote(TypedDict):"));
        assert_eq!(lines[13 + 7], "print(greeting)");
        assert_eq!(lines[13 + 2], "");
        assert_eq!(lines[13 + 6], "");
        assert_eq!(lines[13 + 8], "");
    }

    #[test]
    fn virtual_doc_ignores_fences_and_includes_unclosed_py_block() {
        let source = "@py\nprint(greeting)\n@end\n\n```md\n@py\nprint('fenced')\n```\n\n@input greeting\n@py\nunclosed = greeting\n";
        let doc = build_virtual(source);
        assert_eq!(doc.code_lines, BTreeSet::from([1, 11]));
        let lines: Vec<&str> = doc.text.split('\n').collect();
        let offset = doc.header_lines as usize;
        assert_eq!(lines[offset + 1], "print(greeting)");
        assert_eq!(lines[offset + 6], "");
        assert_eq!(lines[offset + 11], "unclosed = greeting");
        // No TypedDict without @query declarations.
        assert!(!doc.text.contains("TypedDict"));
        assert!(doc.text.contains("greeting: str = str()"));
    }

    #[test]
    fn translations_map_positions_ranges_uris_and_diagnostics() {
        let source = "@py\nprint(greeting)\n@end\n";
        let virtual_doc = build_virtual(source);
        assert_eq!(virtual_doc.header_lines, 2);
        let map = DocMap::new("file:///v/doc.md", "file:///v/doc.md.py", &virtual_doc);
        assert_eq!(map.to_python_position(1, 5), Some((3, 5)));
        assert_eq!(map.to_python_position(0, 0), None);
        assert_eq!(map.to_python_position(2, 0), None);

        let hover = translate_hover(
            json!({
                "contents": {"kind": "markdown", "value": "str"},
                "range": {"start": {"line": 3, "character": 1}, "end": {"line": 3, "character": 4}}
            }),
            &map,
        );
        assert_eq!(
            hover["range"],
            json!({"start": {"line": 1, "character": 1}, "end": {"line": 1, "character": 4}})
        );
        // A range in the injected header is dropped.
        let header_hover = translate_hover(
            json!({
                "contents": {"kind": "markdown", "value": "str"},
                "range": {"start": {"line": 0, "character": 0}, "end": {"line": 0, "character": 3}}
            }),
            &map,
        );
        assert!(header_hover.get("range").is_none());

        let definition = translate_definition(
            json!([
                {"uri": "file:///v/doc.md.py", "range": {"start": {"line": 3, "character": 0}, "end": {"line": 3, "character": 2}}},
                {"uri": "file:///usr/lib/python3.14/builtins.pyi", "range": {"start": {"line": 9, "character": 0}, "end": {"line": 9, "character": 3}}}
            ]),
            &map,
        );
        assert_eq!(
            definition[0],
            json!({"uri": "file:///v/doc.md", "range": {"start": {"line": 1, "character": 0}, "end": {"line": 1, "character": 2}}})
        );
        assert_eq!(
            definition[1]["uri"],
            "file:///usr/lib/python3.14/builtins.pyi"
        );
        assert_eq!(definition[1]["range"]["start"]["line"], 9);

        let completion = translate_completion(
            json!({
                "isIncomplete": true,
                "items": [
                    {"label": "upper", "textEdit": {"range": {"start": {"line": 3, "character": 6}, "end": {"line": 3, "character": 10}}, "newText": "upper"}},
                    {"label": "imported", "textEdit": {"range": {"start": {"line": 3, "character": 6}, "end": {"line": 3, "character": 10}}, "newText": "imported"}, "additionalTextEdits": [{"range": {"start": {"line": 0, "character": 0}, "end": {"line": 0, "character": 0}}, "newText": "import x\n"}]}
                ]
            }),
            &map,
        );
        let items = completion["items"].as_array().unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0]["label"], "upper");
        assert_eq!(items[0]["textEdit"]["range"]["start"]["line"], 1);

        let resolved = translate_resolved_item(
            json!({
                "label": "imported",
                "additionalTextEdits": [{"range": {"start": {"line": 0, "character": 0}, "end": {"line": 0, "character": 0}}, "newText": "import x\n"}]
            }),
            &map,
        );
        assert!(resolved.get("additionalTextEdits").is_none());

        let diagnostics = translate_diagnostics(
            &[
                json!({"range": {"start": {"line": 0, "character": 0}, "end": {"line": 0, "character": 3}}, "message": "header", "severity": 1}),
                json!({"range": {"start": {"line": 3, "character": 0}, "end": {"line": 3, "character": 5}}, "message": "bad", "severity": 1, "source": "basedpyright", "code": "reportX"}),
            ],
            &map,
        );
        assert_eq!(diagnostics.len(), 1);
        assert_eq!(diagnostics[0]["message"], "bad");
        assert_eq!(diagnostics[0]["range"]["start"]["line"], 1);
        assert_eq!(diagnostics[0]["source"], "basedpyright");
    }

    #[test]
    fn header_targets_map_to_directives_and_drop_unmapped_header() {
        let source = "@input greeting=\"hi\"\n@query todos = collection=\"学习\"\n@py\nprint(greeting, todos)\n@end\n";
        let doc = build_virtual(source);
        assert_eq!(doc.header_lines, 13);
        assert_eq!(doc.header_to_note.get(&2), Some(&1));
        assert_eq!(doc.header_to_note.get(&3), Some(&1));
        assert_eq!(doc.header_to_note.get(&11), Some(&0));
        assert_eq!(doc.header_to_note.get(&12), Some(&1));
        assert_eq!(doc.header_to_note.get(&0), None);
        let map = DocMap::new("file:///v/doc.md", "file:///v/doc.md.py", &doc);
        let definition = translate_definition(
            json!([
                {"uri": "file:///v/doc.md.py", "range": {"start": {"line": 11, "character": 0}, "end": {"line": 11, "character": 8}}},
                {"uri": "file:///v/doc.md.py", "range": {"start": {"line": 0, "character": 0}, "end": {"line": 0, "character": 5}}}
            ]),
            &map,
        );
        let locations = definition.as_array().unwrap();
        assert_eq!(locations.len(), 1);
        assert_eq!(locations[0]["uri"], "file:///v/doc.md");
        assert_eq!(locations[0]["range"]["start"]["line"], 0);
        assert_eq!(locations[0]["range"]["end"]["line"], 0);
        let dropped = translate_definition(
            json!({"uri": "file:///v/doc.md.py", "range": {"start": {"line": 0, "character": 0}, "end": {"line": 0, "character": 3}}}),
            &map,
        );
        assert_eq!(dropped, Value::Null);
    }

    #[test]
    fn keyword_and_reserved_names_are_not_injected() {
        let source = "@input class\n@input __name__\n@input ok\n@py\nprint(ok)\n@end\n";
        let doc = build_virtual(source);
        assert_eq!(doc.header_lines, 3);
        assert!(!doc.text.contains("class: str"));
        assert!(doc.text.contains("ok: str = str()"));
    }

    #[test]
    fn diagnostics_only_stay_on_code_lines() {
        let source = "@py\nx = (\n@end\n\nprose line\n";
        let doc = build_virtual(source);
        assert_eq!(doc.code_lines, BTreeSet::from([1]));
        let offset = doc.header_lines;
        assert_eq!(offset, 2);
        let map = DocMap::new("file:///v/doc.md", "file:///v/doc.md.py", &doc);
        let diagnostics = translate_diagnostics(
            &[
                json!({"range": {"start": {"line": offset + 4, "character": 0}, "end": {"line": offset + 4, "character": 5}}, "message": "prose", "severity": 1}),
                json!({"range": {"start": {"line": offset + 1, "character": 4}, "end": {"line": offset + 4, "character": 1}}, "message": "span", "severity": 1}),
                json!({"range": {"start": {"line": offset + 1, "character": 0}, "end": {"line": offset + 1, "character": 1}}, "message": "paren", "severity": 1, "source": "basedpyright"}),
            ],
            &map,
        );
        assert_eq!(diagnostics.len(), 2);
        for diagnostic in &diagnostics {
            assert_eq!(diagnostic["range"]["start"]["line"], 1);
            assert_eq!(diagnostic["range"]["end"]["line"], 1);
        }
        assert_eq!(diagnostics[1]["message"], "paren");
    }

    #[test]
    fn virtual_doc_handles_bom_first_line() {
        let doc = build_virtual("\u{feff}@py\nx = 1\n@end\n");
        assert_eq!(doc.code_lines, BTreeSet::from([1]));
        assert!(doc.text.ends_with("\nx = 1\n"));
    }
}
