use notee_core::LinkOccurrence;
use ratatui::style::Style;
use unicode_width::UnicodeWidthChar;

use super::line::highlight_line;
use super::scan::HighlightState;
use super::{ReaderLayout, RowPiece, VisualRow};

#[allow(clippy::too_many_arguments)]
fn push_char(
    ch: char,
    link: Option<usize>,
    style: Style,
    width: usize,
    line: usize,
    current: &mut Vec<RowPiece>,
    row_width: &mut usize,
    rows: &mut Vec<VisualRow>,
) {
    if ch == '\r' || ch == '\n' {
        return;
    }
    let count = if ch == '\t' { 4 - (*row_width % 4) } else { 1 };
    for _ in 0..count {
        let c = if ch == '\t' { ' ' } else { ch };
        let w = UnicodeWidthChar::width(c).unwrap_or(0);
        if w == 0 {
            continue;
        }
        if *row_width > 0 && *row_width + w > width {
            rows.push(VisualRow {
                pieces: std::mem::take(current),
                line,
            });
            *row_width = 0;
        }
        match current.last_mut() {
            Some(piece) if piece.link == link && piece.style == style => piece.text.push(c),
            _ => current.push(RowPiece {
                text: c.to_string(),
                link,
                style,
            }),
        }
        *row_width += w;
    }
}

pub fn build_reader_layout(
    text: &str,
    width: usize,
    occurrences: &[LinkOccurrence],
) -> ReaderLayout {
    let width = width.max(1);
    let lines: Vec<&str> = text.lines().collect();
    let mut by_line: Vec<Vec<(usize, &LinkOccurrence)>> = vec![Vec::new(); lines.len()];
    for (index, occurrence) in occurrences.iter().enumerate() {
        if occurrence.line < by_line.len() {
            by_line[occurrence.line].push((index, occurrence));
        }
    }
    let mut rows = Vec::new();
    let mut state = HighlightState::default();
    for (index, line) in lines.iter().enumerate() {
        let before = rows.len();
        let styles = highlight_line(line, &mut state);
        let (mut current, mut row_width) = (Vec::new(), 0usize);
        for ((byte, ch), style) in line.char_indices().zip(styles) {
            let link = by_line[index]
                .iter()
                .find(|(_, o)| byte >= o.start && byte < o.end)
                .map(|(i, _)| *i);
            push_char(
                ch,
                link,
                style,
                width,
                index + 1,
                &mut current,
                &mut row_width,
                &mut rows,
            );
        }
        if !current.is_empty() {
            rows.push(VisualRow {
                pieces: current,
                line: index + 1,
            });
        } else if rows.len() == before && index + 1 == lines.len() {
            rows.push(VisualRow::default());
        }
    }
    if rows.is_empty() {
        rows.push(VisualRow::default());
    }
    ReaderLayout { width, rows }
}
