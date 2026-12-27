//! `notee lsp`: a small stdio language server for NoteE Markdown notes.
//!
//! Speaks a hand-written subset of LSP 3.17 over JSON-RPC on stdin/stdout (no
//! extra crates). It provides:
//!
//! - live syntax diagnostics from the NoteE parser on open/change/save (all
//!   directive errors, not just the first one);
//! - hover for directives and `[[wikilinks]]`;
//! - go-to-definition for `[[wikilinks]]`;
//! - completion for `@` directives and `@property`/`@query` arguments.
//!
//! Positions use LSP's default UTF-16 columns. Documents are synced in full
//! (`TextDocumentSyncKind::Full`); NoteE notes are small and full sync keeps
//! the server robust. Python syntax checking for `@py` blocks stays in
//! `notee check` / `:NoteeCheck`, not in the live path.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{self, BufRead, BufReader, ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use notee_core::markdown::content_lines;
use notee_core::{
    directive_lines, load_declared_collections, parse_line_links, parse_note_errors, IndexedLink,
    LinkIndex, NoteeError, ResolutionStatus,
};
use serde_json::{json, Map, Value};

const INDEX_TTL: Duration = Duration::from_secs(2);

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
        summary: "查询笔记库 @query var = collection=... tag=... sort=...",
        help: "`@query 变量 = [collection=...] [tag=...] [sort=...]` 查询库里其他可解析笔记，结果注入为 `list[dict]`（`title`/`text`/`collection`/`tags`/`path`）。`sort`：`-mtime`（默认）、`mtime`、`title`、`-title`、`path`、`-path`。",
    },
    DirectiveInfo {
        name: "property",
        summary: "笔记元数据 @property collection=... tag=...",
        help: "`@property collection=\"合集\" tag=\"标签1\",\"标签2\"` 设置当前笔记的合集与标签；`collection` 重复出现时后者覆盖，`tag` 累积去重；只支持 `collection`、`tag` 两个键。",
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
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut reader = BufReader::new(stdin.lock());
    let mut writer = stdout.lock();
    let code = server
        .serve(&mut reader, &mut writer)
        .map_err(|source| NoteeError::io("<lsp>", source))?;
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

struct Server {
    root: Option<PathBuf>,
    docs: BTreeMap<String, OpenDoc>,
    generation: u64,
    cache: Option<CachedIndex>,
    initialized: bool,
    shutdown_requested: bool,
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
        }
    }

    fn serve(&mut self, reader: &mut impl BufRead, writer: &mut impl Write) -> io::Result<i32> {
        loop {
            let message = match read_message(reader) {
                Ok(Some(Frame::Message(message))) => message,
                Ok(Some(Frame::ParseError)) => {
                    let response = json!({
                        "jsonrpc": "2.0",
                        "id": null,
                        "error": {"code": -32700, "message": "parse error"}
                    });
                    write_message(writer, &response)?;
                    continue;
                }
                Ok(None) => return Ok(0),
                Err(error) if error.kind() == ErrorKind::InvalidData => return Ok(1),
                Err(error) => return Err(error),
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
                let result = if self.shutdown_requested {
                    Err((-32600, "server is shutting down".to_string()))
                } else if !self.initialized && method != "initialize" {
                    Err((-32002, "server not initialized".to_string()))
                } else {
                    self.handle_request(&method, &params)
                };
                let response = match result {
                    Ok(result) => json!({"jsonrpc": "2.0", "id": id, "result": result}),
                    Err((code, message)) => {
                        json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}})
                    }
                };
                write_message(writer, &response)?;
            } else {
                if method == "exit" {
                    return Ok(if self.shutdown_requested { 0 } else { 1 });
                }
                if self.shutdown_requested {
                    continue;
                }
                for notification in self.handle_notification(&method, &params) {
                    write_message(writer, &notification)?;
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
                Ok(Value::Null)
            }
            "textDocument/hover" => Ok(self.hover(params).unwrap_or(Value::Null)),
            "textDocument/definition" => Ok(self.definition(params).unwrap_or(Value::Null)),
            "textDocument/completion" => Ok(self.completion(params).unwrap_or(Value::Null)),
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
            // initialized, exit, $/cancelRequest, $/setTrace, didChangeConfiguration, ...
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
                    "triggerCharacters": ["@", "=", "\"", ","]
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
        self.docs.insert(
            uri.to_string(),
            OpenDoc {
                path,
                text: text.to_string(),
                version,
            },
        );
        self.generation += 1;
        vec![diagnostic_notification(uri, version, text)]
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
        self.generation += 1;
        vec![diagnostic_notification(uri, version, text)]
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
        let Some(doc) = self.docs.get_mut(uri) else {
            return Vec::new();
        };
        if let Some(text) = text {
            doc.text = text.to_string();
        }
        let version = doc.version;
        let text = doc.text.clone();
        // The save may have changed links/headings seen by other notes.
        self.generation += 1;
        vec![diagnostic_notification(uri, version, &text)]
    }

    fn did_close(&mut self, params: &Value) -> Vec<Value> {
        let Some(uri) = params
            .get("textDocument")
            .and_then(|doc| doc.get("uri"))
            .and_then(Value::as_str)
        else {
            return Vec::new();
        };
        self.docs.remove(uri);
        self.generation += 1;
        vec![diagnostic_notification(uri, None, "")]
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
        let (collections, tags) = if self.doc_in_root(&path) {
            self.vocabulary()
        } else {
            (Vec::new(), Vec::new())
        };
        let suggestions = completions(&line, col, &collections, &tags);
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

fn diagnostic_notification(uri: &str, version: Option<i64>, text: &str) -> Value {
    let mut params = Map::new();
    params.insert("uri".to_string(), json!(uri));
    if let Some(version) = version {
        params.insert("version".to_string(), json!(version));
    }
    params.insert(
        "diagnostics".to_string(),
        Value::Array(diagnostics_for(text)),
    );
    json!({
        "jsonrpc": "2.0",
        "method": "textDocument/publishDiagnostics",
        "params": Value::Object(params)
    })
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

enum Frame {
    Message(Value),
    ParseError,
}

fn read_message(reader: &mut impl BufRead) -> io::Result<Option<Frame>> {
    let mut length: Option<usize> = None;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line)? == 0 {
            return Ok(None);
        }
        let header = line.trim_end_matches(['\r', '\n']);
        if header.is_empty() {
            break;
        }
        if let Some((name, value)) = header.split_once(':') {
            if name.eq_ignore_ascii_case("Content-Length") {
                length = value.trim().parse().ok();
            }
        }
    }
    let Some(length) = length else {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "missing Content-Length header",
        ));
    };
    let mut body = vec![0u8; length];
    reader.read_exact(&mut body)?;
    match serde_json::from_slice(&body) {
        Ok(message) => Ok(Some(Frame::Message(message))),
        Err(_) => Ok(Some(Frame::ParseError)),
    }
}

fn write_message(writer: &mut impl Write, message: &Value) -> io::Result<()> {
    let body = serde_json::to_vec(message)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
    write!(writer, "Content-Length: {}\r\n\r\n", body.len())?;
    writer.write_all(&body)?;
    writer.flush()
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

fn path_to_uri(path: &Path) -> String {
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

fn key_suggestions(
    keys: &[&str],
    prefix: &str,
    edit_start: usize,
    edit_end: usize,
) -> Vec<Suggestion> {
    keys.iter()
        .filter(|key| key.starts_with(prefix))
        .map(|key| Suggestion {
            edit_start,
            edit_end,
            label: (*key).to_string(),
            kind: KIND_PROPERTY,
            detail: Some(
                match *key {
                    "collection" => "合集名",
                    "tag" => "标签",
                    "sort" => "排序方式",
                    _ => "",
                }
                .to_string(),
            ),
            documentation: None,
            new_text: (*key).to_string(),
        })
        .collect()
}

fn escape_value(value: &str) -> String {
    value.replace('\\', "\\\\").replace('"', "\\\"")
}

fn completions(line: &str, col: usize, collections: &[String], tags: &[String]) -> Vec<Suggestion> {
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
    let keys = match keyword {
        "property" => PROPERTY_KEYS,
        "query" => QUERY_KEYS,
        _ => return Vec::new(),
    };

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
                key_suggestions(keys, "", col, col)
            } else {
                Vec::new()
            };
        }
        if before.ends_with('=') {
            return key_suggestions(keys, "", col, col);
        }
        return Vec::new();
    };
    let token = &line[token_start..col];
    let Some(eq) = token.find('=') else {
        if token.contains('"') {
            return Vec::new();
        }
        let mut token_end = col;
        while token_end < line.len() {
            let byte = bytes[token_end];
            if matches!(byte, b' ' | b'\t' | b'=' | b'"') {
                break;
            }
            token_end += 1;
        }
        return key_suggestions(keys, token, token_start, token_end);
    };

    let key = token[..eq].trim();
    let value_offset = token_start + eq + 1;
    let value_raw = &line[value_offset..col];
    let values: Vec<&str> = match (keyword, key) {
        (_, "collection") => collections.iter().map(String::as_str).collect(),
        (_, "tag") => tags.iter().map(String::as_str).collect(),
        ("query", "sort") => SORTS.to_vec(),
        _ => return Vec::new(),
    };
    let detail = match key {
        "collection" => "合集",
        "tag" => "标签",
        "sort" => "排序",
        _ => "",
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
                escape_value(value)
            } else if list_used_quotes
                || value.chars().any(char::is_whitespace)
                || value.contains('"')
                || value.contains(',')
            {
                format!("\"{}\"", escape_value(value))
            } else {
                value.to_string()
            };
            Suggestion {
                edit_start,
                edit_end,
                label: value.to_string(),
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
    fn completions_do_not_fire_in_prose_or_with_wrong_directive() {
        for line in ["hello @property ", "@trigger at 21:30", "  @property "] {
            assert!(completions(line, line.len(), &[], &[]).is_empty(), "{line}");
        }
    }

    #[test]
    fn directive_help_covers_known_stray_and_unknown() {
        assert!(directive_help("property").contains("@property"));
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
