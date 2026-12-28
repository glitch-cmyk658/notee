use ratatui::style::{Color, Style};

use super::palette::{fg, is_type_name, st, word_in, PY_BUILTINS, PY_CONSTANTS, PY_WORDS};
use super::scan::{paint, space, HighlightState};

fn find_triple_close(line: &str, from: usize, q: char) -> Option<usize> {
    let mut i = from;
    while i < line.len() {
        let ch = line[i..].chars().next()?;
        if ch == '\\' {
            i += ch.len_utf8();
            if let Some(next) = line[i..].chars().next() {
                i += next.len_utf8();
            }
        } else if ch == q {
            let mut count = 0usize;
            let mut j = i;
            while j < line.len() && count < 3 && line[j..].starts_with(q) {
                j += q.len_utf8();
                count += 1;
            }
            if count == 3 {
                return Some(j);
            }
            i = j.max(i + ch.len_utf8());
        } else {
            i += ch.len_utf8();
        }
    }
    None
}

pub(super) fn python_line(
    line: &str,
    chars: &[(usize, char)],
    styles: &mut [Style],
    state: &mut HighlightState,
) {
    let len = line.len();
    if let Some(q) = state.triple {
        match find_triple_close(line, 0, q) {
            Some(end) => {
                paint(chars, styles, 0, end, fg(Color::Green));
                state.triple = None;
                python_lex(line, chars, styles, state, end);
            }
            None => paint(chars, styles, 0, len, fg(Color::Green)),
        }
        return;
    }
    python_lex(line, chars, styles, state, 0);
}

fn python_lex(
    line: &str,
    chars: &[(usize, char)],
    styles: &mut [Style],
    state: &mut HighlightState,
    from: usize,
) {
    let len = line.len();
    let mut pos = from;
    while pos < len {
        let ch = line[pos..].chars().next().expect("pos is within line");
        if ch.is_whitespace() {
            pos += ch.len_utf8();
        } else if ch == '#' {
            paint(
                chars,
                styles,
                pos,
                len,
                st(Color::DarkGray, false, true, false),
            );
            break;
        } else if ch == '"' || ch == '\'' {
            let quote_len = ch.len_utf8();
            let triple = line[pos + quote_len..].starts_with(ch)
                && line[pos + 2 * quote_len..].starts_with(ch);
            if triple {
                let start = pos;
                let body = pos + 3 * quote_len;
                match find_triple_close(line, body, ch) {
                    Some(end) => {
                        paint(chars, styles, start, end, fg(Color::Green));
                        pos = end;
                    }
                    None => {
                        paint(chars, styles, start, len, fg(Color::Green));
                        state.triple = Some(ch);
                        break;
                    }
                }
            } else {
                let mut i = pos + quote_len;
                let mut escaped = false;
                while let Some(c) = line[i..].chars().next() {
                    i += c.len_utf8();
                    if escaped {
                        escaped = false;
                    } else if c == '\\' {
                        escaped = true;
                    } else if c == ch {
                        break;
                    }
                }
                paint(chars, styles, pos, i, fg(Color::Green));
                pos = i;
            }
        } else if ch.is_ascii_digit() {
            let start = pos;
            let mut i = pos;
            while let Some(c) = line[i..].chars().next() {
                let exp_sign = matches!(c, '+' | '-')
                    && matches!(line[..i].chars().next_back(), Some('e' | 'E'));
                if c.is_ascii_alphanumeric() || c == '_' || c == '.' || exp_sign {
                    i += c.len_utf8();
                } else {
                    break;
                }
            }
            paint(chars, styles, start, i, fg(Color::Yellow));
            pos = i;
        } else if ch == '_' || ch.is_alphabetic() {
            let start = pos;
            let mut i = pos + ch.len_utf8();
            while let Some(c) = line[i..].chars().next() {
                if c == '_' || c.is_alphanumeric() {
                    i += c.len_utf8();
                } else {
                    break;
                }
            }
            let word = &line[start..i];
            if word_in(PY_WORDS, word) {
                paint(
                    chars,
                    styles,
                    start,
                    i,
                    st(Color::Magenta, true, false, false),
                );
            } else if word_in(PY_CONSTANTS, word) {
                paint(chars, styles, start, i, fg(Color::Yellow));
            } else if word_in(PY_BUILTINS, word)
                || word == "self"
                || word == "cls"
                || is_type_name(word)
            {
                paint(chars, styles, start, i, fg(Color::Blue));
            } else {
                let mut look = i;
                while let Some(c) = line[look..].chars().next() {
                    if space(Some(c)) {
                        look += c.len_utf8();
                    } else {
                        break;
                    }
                }
                if line[look..].starts_with('(') {
                    paint(chars, styles, start, i, fg(Color::Cyan));
                }
            }
            pos = i;
        } else {
            pos += ch.len_utf8();
        }
    }
}
