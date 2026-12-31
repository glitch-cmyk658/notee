use std::collections::{BTreeMap, BTreeSet};

use notee_core::markdown::py_code_flags;
use notee_core::parse_note_lenient;
use notee_core::parser::is_python_keyword;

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
    header.push("from typing import TypedDict".to_string());
    header.push(String::new());
    header.push("class _NoteeNote(TypedDict):".to_string());
    for field in [
        "    title: str",
        "    collection: str | None",
        "    tags: list[str]",
        "    properties: dict[str, str]",
        "    path: str",
    ] {
        header.push(field.to_string());
    }
    header.push(String::new());
    if let Some(first) = doc
        .queries
        .iter()
        .map(|q| q.line)
        .chain(doc.depends.iter().map(|d| d.line))
        .min()
    {
        let query_line = first.saturating_sub(1) as u32;
        // Blank lines are not mapped; the class and its field definitions
        // belong to the first @query or @depends.
        let class_line = header.len() as u32;
        header.push("class _NoteeQueryNote(TypedDict):".to_string());
        for field in [
            "    title: str",
            "    text: str",
            "    collection: str | None",
            "    tags: list[str]",
            "    properties: dict[str, str]",
            "    path: str",
        ] {
            header.push(field.to_string());
        }
        header.push(String::new());
        for line in class_line..class_line + 7 {
            header_to_note.insert(line, query_line);
        }
    }
    header.push("__name__: str = \"__main__\"".to_string());
    header.push("__file__: str = \"\"".to_string());
    header.push(
        "__note__: _NoteeNote = {\"title\": \"\", \"collection\": None, \"tags\": [], \"properties\": {}, \"path\": \"\"}"
            .to_string(),
    );
    let mut injected = BTreeSet::new();
    injected.insert("__name__".to_string());
    injected.insert("__file__".to_string());
    injected.insert("__note__".to_string());
    injected.insert("_NoteeNote".to_string());
    injected.insert("_NoteeQueryNote".to_string());
    for input in &doc.inputs {
        if is_python_keyword(&input.name) || !injected.insert(input.name.clone()) {
            continue;
        }
        header_to_note.insert(header.len() as u32, input.line.saturating_sub(1) as u32);
        header.push(format!("{}: str = str()", input.name));
    }
    for query in &doc.queries {
        if is_python_keyword(&query.var) || !injected.insert(query.var.clone()) {
            continue;
        }
        header_to_note.insert(header.len() as u32, query.line.saturating_sub(1) as u32);
        header.push(format!("{}: list[_NoteeQueryNote] = []", query.var));
    }
    for dep in &doc.depends {
        if !injected.insert(dep.var.clone()) {
            continue;
        }
        header_to_note.insert(header.len() as u32, dep.line.saturating_sub(1) as u32);
        header.push(format!(r#"{}: _NoteeQueryNote = {{"title": "", "text": "", "collection": None, "tags": [], "properties": {{}}, "path": ""}}"#, dep.var));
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
