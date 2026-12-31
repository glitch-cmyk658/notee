use std::collections::BTreeMap;

use notee_core::directive_lines;
use serde_json::{json, Map, Value};

use super::directives::{
    directive_keyword, DIRECTIVES, KIND_KEYWORD, KIND_PROPERTY, KIND_VALUE, PROPERTY_KEYS,
    QUERY_KEYS, SORTS,
};
use super::text::{floor_char_boundary, line_range_json, position_params, position_to_byte};
use super::Server;

impl Server {
    pub(super) fn completion(&mut self, params: &Value) -> Option<Value> {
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
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Suggestion {
    pub(super) edit_start: usize,
    pub(super) edit_end: usize,
    pub(super) label: String,
    pub(super) kind: u32,
    pub(super) detail: Option<String>,
    pub(super) documentation: Option<String>,
    pub(super) new_text: String,
}

#[derive(Debug, Clone, Default)]
pub(super) struct PropertyVocabulary {
    pub(super) keys: Vec<String>,
    pub(super) values: BTreeMap<String, Vec<String>>,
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
                    "collection" => tr!("合集名", "Collection name"),
                    "tag" => tr!("标签", "Tag"),
                    "sort" => tr!("排序方式", "Sort order"),
                    _ => tr!("属性", "Property"),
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
pub(super) fn completions(
    line: &str,
    col: usize,
    collections: &[String],
    tags: &[String],
) -> Vec<Suggestion> {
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

pub(super) fn completions_with(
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
                detail: Some(directive.summary().to_string()),
                documentation: Some(directive.help().to_string()),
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
        "collection" => tr!("合集", "Collection"),
        "tag" => tr!("标签", "Tag"),
        "sort" => tr!("排序", "Sort"),
        _ => tr!("属性", "Property"),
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
