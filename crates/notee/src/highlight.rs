//! TUI syntax highlighting, line wrapping and link-aware reader layout.

use notee_core::LinkOccurrence;
use ratatui::style::{Color, Modifier, Style};
use unicode_width::UnicodeWidthChar;

const PY_WORDS: &str = "False None True and as assert async await break class continue def del \
elif else except finally for from global if import in is lambda nonlocal not or pass raise \
return try while with yield";

#[derive(Debug, Clone, Default)]
pub struct RowPiece {
    pub text: String,
    pub link: Option<usize>,
    pub style: Style,
}

#[derive(Debug, Clone, Default)]
pub struct VisualRow {
    pub pieces: Vec<RowPiece>,
    /// 1-based source line this row belongs to (wrapped rows share a line).
    pub line: usize,
}

#[derive(Debug, Clone)]
pub struct ReaderLayout {
    pub width: usize,
    pub rows: Vec<VisualRow>,
}

fn fg(c: Color) -> Style {
    Style::default().fg(c)
}

fn st(c: Color, bold: bool, italic: bool, strike: bool) -> Style {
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
    fg(c).add_modifier(m)
}

fn heading_style(level: u8) -> Style {
    const COLORS: [Color; 6] = [
        Color::Cyan,
        Color::Yellow,
        Color::Green,
        Color::Blue,
        Color::Magenta,
        Color::DarkGray,
    ];
    st(
        COLORS[usize::from(level.clamp(1, 6)) - 1],
        true,
        false,
        false,
    )
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Fence {
    marker: char,
    len: usize,
    python: bool,
}

#[derive(Default, PartialEq, Eq)]
struct HighlightState {
    fence: Option<Fence>,
    py: bool,
}

struct ListPrefix {
    marker: (usize, usize),
    task: Option<(usize, usize, bool)>,
    content: usize,
}

fn space(ch: Option<char>) -> bool {
    matches!(ch, Some(' ' | '\t'))
}

fn fence_open(line: &str) -> Option<Fence> {
    let t = line.trim_start();
    let marker = t.chars().next().filter(|c| matches!(c, '`' | '~'))?;
    let len = t.chars().take_while(|&c| c == marker).count();
    if len < 3 {
        return None;
    }
    let info = t[len..].trim();
    if marker == '`' && info.contains('`') {
        return None;
    }
    let word = info
        .split(|c: char| c.is_whitespace() || c == ',' || c == '{')
        .next()
        .unwrap_or("")
        .to_lowercase();
    let python = matches!(word.as_str(), "py" | "py3" | "pycon") || word.starts_with("python");
    Some(Fence {
        marker,
        len,
        python,
    })
}

fn fence_close(line: &str, f: Fence) -> bool {
    let t = line.trim_start();
    let n = t.chars().take_while(|&c| c == f.marker).count();
    n >= f.len && t[n..].trim().is_empty()
}

fn list_prefix(line: &str, indent: usize) -> Option<ListPrefix> {
    let rest = &line[indent..];
    let first = rest.chars().next()?;
    let len = if matches!(first, '-' | '*' | '+') {
        1
    } else if first.is_ascii_digit() {
        let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
        if digits == 0 || digits > 9 || !matches!(rest.as_bytes().get(digits), Some(b'.' | b')')) {
            return None;
        }
        digits + 1
    } else {
        return None;
    };
    if !(rest.len() == len || space(rest[len..].chars().next())) {
        return None;
    }
    let skip = |from: usize| {
        from + line[from..].len() - line[from..].trim_start_matches([' ', '\t']).len()
    };
    let mut content = skip(indent + len);
    let mut task = None;
    if len == 1 && content < line.len() {
        let tail = &line[content..];
        let done = if tail.starts_with("[ ]") {
            Some(false)
        } else if tail.starts_with("[x]") || tail.starts_with("[X]") {
            Some(true)
        } else {
            None
        };
        if let Some(done) = done {
            let end = content + 3;
            if line.len() == end || space(line[end..].chars().next()) {
                task = Some((content, end, done));
                content = skip(end);
            }
        }
    }
    Some(ListPrefix {
        marker: (indent, indent + len),
        task,
        content,
    })
}

fn paint(chars: &[(usize, char)], styles: &mut [Style], start: usize, end: usize, style: Style) {
    for ((byte, ch), slot) in chars.iter().zip(styles) {
        if byte + ch.len_utf8() <= start {
            continue;
        }
        if *byte >= end {
            break;
        }
        *slot = style;
    }
}

fn highlight_line(line: &str, state: &mut HighlightState) -> Vec<Style> {
    let chars: Vec<(usize, char)> = line.char_indices().collect();
    let mut styles = vec![Style::default(); chars.len()];
    let len = line.len();
    if chars.is_empty() {
        return styles;
    }
    let all = |s: &mut [Style], style| paint(&chars, s, 0, len, style);
    let trimmed = line.trim();
    if let Some(f) = state.fence {
        if fence_close(line, f) {
            all(&mut styles, fg(Color::DarkGray));
            state.fence = None;
        } else if f.python {
            python_line(line, &chars, &mut styles);
        } else {
            all(&mut styles, fg(Color::Gray));
        }
    } else if state.py {
        if trimmed == "@end" {
            all(&mut styles, fg(Color::DarkGray));
            state.py = false;
        } else {
            python_line(line, &chars, &mut styles);
        }
    } else if let Some(f) = fence_open(line) {
        all(&mut styles, fg(Color::DarkGray));
        state.fence = Some(f);
    } else if trimmed == "@py" {
        all(&mut styles, fg(Color::DarkGray));
        state.py = true;
    } else if trimmed == "@end" || line.starts_with('@') {
        all(&mut styles, fg(Color::DarkGray));
    } else {
        markdown_line(line, &chars, &mut styles);
    }
    styles
}

fn markdown_line(line: &str, chars: &[(usize, char)], styles: &mut [Style]) {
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
        let base = st(Color::Gray, false, true, false);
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

fn python_line(line: &str, chars: &[(usize, char)], styles: &mut [Style]) {
    let len = line.len();
    paint(chars, styles, 0, len, fg(Color::Gray));
    let mut pos = 0;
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
            let mut i = pos + ch.len_utf8();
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
            if PY_WORDS.split_whitespace().any(|w| w == &line[start..i]) {
                paint(
                    chars,
                    styles,
                    start,
                    i,
                    st(Color::Magenta, true, false, false),
                );
            }
            pos = i;
        } else {
            pos += ch.len_utf8();
        }
    }
}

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

#[cfg(test)]
mod tests {
    use super::*;
    use notee_core::parse_links;

    fn style_at(line: &str, styles: &[Style], needle: &str) -> Style {
        let start = line.find(needle).unwrap();
        styles[line[..start].chars().count()]
    }

    #[test]
    fn markdown_and_python_highlighting() {
        let mut state = HighlightState::default();
        let line = "## 标题 text";
        let styles = highlight_line(line, &mut state);
        assert_eq!(styles[0], fg(Color::DarkGray));
        assert_eq!(style_at(line, &styles, "标题 text"), heading_style(2));

        let line = "a `code` **bold** *ital* _em_ ~~del~~ snake_case_name";
        let styles = highlight_line(line, &mut state);
        assert_eq!(style_at(line, &styles, "`code`"), fg(Color::Green));
        assert_eq!(
            style_at(line, &styles, "**bold**"),
            Style::default().add_modifier(Modifier::BOLD)
        );
        assert_eq!(
            style_at(line, &styles, "*ital*"),
            Style::default().add_modifier(Modifier::ITALIC)
        );
        assert_eq!(
            style_at(line, &styles, "~~del~~"),
            Style::default().add_modifier(Modifier::CROSSED_OUT)
        );
        assert_eq!(style_at(line, &styles, "snake_case_name"), Style::default());

        let line = "```python";
        assert!(highlight_line(line, &mut state)
            .iter()
            .all(|&s| s == fg(Color::DarkGray)));
        let line = "def greet(name): return \"hi\"  # note";
        let styles = highlight_line(line, &mut state);
        assert_eq!(
            style_at(line, &styles, "def"),
            st(Color::Magenta, true, false, false)
        );
        assert_eq!(style_at(line, &styles, "\"hi\""), fg(Color::Green));
        assert_eq!(
            style_at(line, &styles, "# note"),
            st(Color::DarkGray, false, true, false)
        );
        assert!(highlight_line("```", &mut state)
            .iter()
            .all(|&s| s == fg(Color::DarkGray)));

        assert!(highlight_line("@py", &mut state)
            .iter()
            .all(|&s| s == fg(Color::DarkGray)));
        let line = "if x == 1:  # c";
        let styles = highlight_line(line, &mut state);
        assert_eq!(
            style_at(line, &styles, "if"),
            st(Color::Magenta, true, false, false)
        );
        assert_eq!(style_at(line, &styles, "1"), fg(Color::Yellow));
        assert!(highlight_line("@end", &mut state)
            .iter()
            .all(|&s| s == fg(Color::DarkGray)));
    }

    #[test]
    fn reader_layout_wraps_links_and_lines() {
        let text = "# 标题 [[目标笔记|显示文本]]\n> 引用 **粗体** 与 `代码`\n- [x] [[链接|显示]]\n";
        let occurrences = parse_links(text);
        let layout = build_reader_layout(text, 7, &occurrences);
        for row in &layout.rows {
            let width: usize = row.pieces.iter().map(|p| crate::ui::width(&p.text)).sum();
            assert!(width <= 7, "row too wide: {width}");
        }
        for (index, expected) in ["[[目标笔记|显示文本]]", "[[链接|显示]]"]
            .iter()
            .enumerate()
        {
            let joined: String = layout
                .rows
                .iter()
                .flat_map(|r| r.pieces.iter())
                .filter(|p| p.link == Some(index))
                .map(|p| p.text.as_str())
                .collect();
            assert_eq!(&joined, expected);
        }
    }
}
