use ratatui::style::{Color, Style};

use super::markdown::markdown_line;
use super::palette::{directive_style, fg};
use super::python::python_line;
use super::scan::{fence_close, fence_open, is_py_end, is_py_open, paint, HighlightState};

pub(super) fn highlight_line(line: &str, state: &mut HighlightState) -> Vec<Style> {
    let chars: Vec<(usize, char)> = line.char_indices().collect();
    let mut styles = vec![Style::default(); chars.len()];
    let len = line.len();
    if chars.is_empty() {
        return styles;
    }
    let all = |s: &mut [Style], style| paint(&chars, s, 0, len, style);
    if let Some(f) = state.fence {
        if fence_close(line, f) {
            all(&mut styles, fg(Color::DarkGray));
            state.fence = None;
            state.triple = None;
        } else if f.python {
            python_line(line, &chars, &mut styles, state);
        } else {
            all(&mut styles, fg(Color::Gray));
        }
    } else if state.py {
        if is_py_end(line) {
            directive_line(line, &chars, &mut styles);
            state.py = false;
            state.triple = None;
        } else {
            python_line(line, &chars, &mut styles, state);
        }
    } else if let Some(f) = fence_open(line) {
        all(&mut styles, fg(Color::DarkGray));
        state.fence = Some(f);
        state.triple = None;
    } else if is_py_open(line) {
        directive_line(line, &chars, &mut styles);
        state.py = true;
        state.triple = None;
    } else if line.starts_with('@') {
        directive_line(line, &chars, &mut styles);
    } else {
        markdown_line(line, &chars, &mut styles);
    }
    styles
}

/// `@directive` lines: `@name` uses the keyword role, double-quoted values the
/// string role, bare numbers the number role, everything else stays default.
fn directive_line(line: &str, chars: &[(usize, char)], styles: &mut [Style]) {
    let len = line.len();
    let name_end = match line[1..].find(char::is_whitespace) {
        Some(i) => 1 + i,
        None => len,
    };
    paint(chars, styles, 0, name_end, directive_style());
    let mut pos = name_end;
    while pos < len {
        let ch = line[pos..].chars().next().expect("pos is within line");
        if ch == '"' {
            let start = pos;
            let mut i = pos + 1;
            let mut escaped = false;
            while let Some(c) = line[i..].chars().next() {
                i += c.len_utf8();
                if escaped {
                    escaped = false;
                } else if c == '\\' {
                    escaped = true;
                } else if c == '"' {
                    break;
                }
            }
            paint(chars, styles, start, i, fg(Color::Green));
            pos = i;
        } else if ch.is_ascii_digit() {
            let ident_prev = line[..pos]
                .chars()
                .next_back()
                .is_some_and(|c| c == '_' || c.is_alphanumeric());
            if ident_prev {
                pos += ch.len_utf8();
            } else {
                let start = pos;
                let mut i = pos;
                while let Some(c) = line[i..].chars().next() {
                    if c.is_ascii_digit() {
                        i += c.len_utf8();
                    } else {
                        break;
                    }
                }
                let ident_next = line[i..]
                    .chars()
                    .next()
                    .is_some_and(|c| c == '_' || c.is_alphanumeric());
                if ident_next {
                    pos = i;
                } else {
                    paint(chars, styles, start, i, fg(Color::Yellow));
                    pos = i;
                }
            }
        } else {
            pos += ch.len_utf8();
        }
    }
}
