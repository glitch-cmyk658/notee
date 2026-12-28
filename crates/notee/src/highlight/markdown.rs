use ratatui::style::{Color, Modifier, Style};

use super::palette::{fg, heading_style, st};
use super::scan::{list_prefix, paint, space};

pub(super) fn markdown_line(line: &str, chars: &[(usize, char)], styles: &mut [Style]) {
    let total = line.len();
    let indent = total - line.trim_start().len();
    let t = &line[indent..];
    let hashes = t.bytes().take_while(|&b| b == b'#').count();
    if (1..=6).contains(&hashes) && (t.len() == hashes || space(t[hashes..].chars().next())) {
        let end = indent + hashes;
        paint(chars, styles, indent, end, fg(Color::DarkGray));
        let base = heading_style(hashes as u8);
        paint(chars, styles, end, total, base);
        inline(line, end, total, base, chars, styles);
    } else if t.starts_with('>') {
        let mut end = indent;
        while line[end..].starts_with('>') {
            end += 1;
            if space(line[end..].chars().next()) {
                end += 1;
            }
        }
        paint(chars, styles, indent, end, fg(Color::Cyan));
        let base = st(Color::DarkGray, false, true, false);
        paint(chars, styles, end, total, base);
        inline(line, end, total, base, chars, styles);
    } else if let Some(p) = list_prefix(line, indent) {
        paint(chars, styles, p.marker.0, p.marker.1, fg(Color::Yellow));
        if let Some((s, e, done)) = p.task {
            paint(
                chars,
                styles,
                s,
                e,
                st(
                    if done { Color::Green } else { Color::Yellow },
                    true,
                    false,
                    false,
                ),
            );
        }
        inline(line, p.content, total, Style::default(), chars, styles);
    } else {
        inline(line, 0, total, Style::default(), chars, styles);
    }
}

const EMPHASIS: [(&str, (bool, bool, bool)); 7] = [
    ("***", (true, true, false)),
    ("___", (true, true, false)),
    ("**", (true, false, false)),
    ("__", (true, false, false)),
    ("~~", (false, false, true)),
    ("*", (false, true, false)),
    ("_", (false, true, false)),
];

fn inline(
    line: &str,
    start: usize,
    end: usize,
    base: Style,
    chars: &[(usize, char)],
    styles: &mut [Style],
) {
    let mut pos = start;
    while pos < end {
        let rest = &line[pos..end];
        let ch = rest.chars().next().expect("pos is within line");
        if ch == '\\' && pos + 1 < end {
            pos += 1 + line[pos + 1..end]
                .chars()
                .next()
                .map(char::len_utf8)
                .unwrap_or(0);
        } else if ch == '`' {
            let n = rest.chars().take_while(|&c| c == '`').count();
            let ticks = "`".repeat(n);
            match line[pos + n..end].find(&ticks) {
                Some(rel) if rel > 0 => {
                    let close = pos + n + rel + n;
                    paint(chars, styles, pos, close, fg(Color::Green));
                    pos = close;
                }
                _ => pos += n,
            }
        } else if let Some(&(delim, (b, i, s))) = EMPHASIS.iter().find(|(d, _)| rest.starts_with(d))
        {
            match emphasis_end(line, pos, end, delim) {
                Some(span_end) => {
                    paint(
                        chars,
                        styles,
                        pos,
                        span_end,
                        base.add_modifier(mod_of(b, i, s)),
                    );
                    pos = span_end;
                }
                None => pos += ch.len_utf8(),
            }
        } else {
            pos += ch.len_utf8();
        }
    }
}

fn mod_of(bold: bool, italic: bool, strike: bool) -> Modifier {
    let mut m = Modifier::empty();
    if bold {
        m.insert(Modifier::BOLD);
    }
    if italic {
        m.insert(Modifier::ITALIC);
    }
    if strike {
        m.insert(Modifier::CROSSED_OUT);
    }
    m
}

fn emphasis_end(line: &str, pos: usize, end: usize, delim: &str) -> Option<usize> {
    let dlen = delim.len();
    let content = pos + dlen;
    if content >= end || line[content..end].chars().next()?.is_whitespace() {
        return None;
    }
    let underscore = delim.starts_with('_');
    if underscore
        && line[..pos]
            .chars()
            .next_back()
            .is_some_and(char::is_alphanumeric)
    {
        return None;
    }
    let mut search = content;
    while let Some(rel) = line[search..end].find(delim) {
        let close = search + rel;
        let after = close + dlen;
        let before_ok = close > content
            && !line[content..close]
                .chars()
                .next_back()
                .is_some_and(char::is_whitespace);
        let after_ok = !underscore
            || !line[after..end]
                .chars()
                .next()
                .is_some_and(char::is_alphanumeric);
        if before_ok && after_ok {
            return Some(after);
        }
        search = close + dlen;
    }
    None
}
