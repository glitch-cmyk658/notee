use std::collections::{BTreeMap, BTreeSet};

use serde_json::{json, Value};

use super::virtual_doc::VirtualDoc;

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
