use std::fs;
use std::path::{Path, PathBuf};

use notee_core::parse_note_errors_in;
use serde_json::{json, Value};

pub(super) fn initialize_root(params: &Value) -> Option<PathBuf> {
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

pub(super) fn position_params(params: &Value) -> Option<(String, u32, u32)> {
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
pub(super) fn diagnostics_for(text: &str) -> Vec<Value> {
    line_diagnostics(
        text,
        parse_note_errors_in(text, crate::language::current()),
        "parse",
    )
}

pub(super) fn line_diagnostics(
    text: &str,
    mut errors: Vec<notee_core::ParseError>,
    code: &str,
) -> Vec<Value> {
    if errors.is_empty() {
        return Vec::new();
    }
    errors.sort_by_key(|error| error.line);
    let lines: Vec<_> = text.lines().collect();
    errors
        .into_iter()
        .filter_map(|error| {
            let line_text = lines.get(error.line.checked_sub(1)?)?;
            let end = utf16_len(line_text);
            Some(json!({
                "range": {
                    "start": {"line": error.line - 1, "character": 0},
                    "end": {"line": error.line - 1, "character": end}
                },
                "severity": 1,
                "code": code,
                "source": "notee",
                "message": error.message
            }))
        })
        .collect()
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

pub(super) fn uri_to_path(uri: &str) -> Option<PathBuf> {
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

pub(super) fn normalize_doc_path(path: &Path) -> PathBuf {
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

pub(super) fn detect_vault_root(path: &Path) -> Option<PathBuf> {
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

pub(super) fn floor_char_boundary(text: &str, byte: usize) -> usize {
    let mut byte = byte.min(text.len());
    while byte > 0 && !text.is_char_boundary(byte) {
        byte -= 1;
    }
    byte
}

pub(super) fn position_to_byte(line: &str, character: u32) -> usize {
    let mut units = 0u32;
    for (idx, ch) in line.char_indices() {
        if units >= character {
            return idx;
        }
        units += ch.len_utf16() as u32;
    }
    line.len()
}

pub(super) fn byte_to_utf16(line: &str, byte: usize) -> u32 {
    let byte = floor_char_boundary(line, byte);
    line[..byte].encode_utf16().count() as u32
}

fn utf16_len(text: &str) -> u32 {
    text.encode_utf16().count() as u32
}

pub(super) fn line_range_json(line0: u32, line: &str, start: usize, end: usize) -> Value {
    json!({
        "start": {"line": line0, "character": byte_to_utf16(line, start)},
        "end": {"line": line0, "character": byte_to_utf16(line, end)}
    })
}
