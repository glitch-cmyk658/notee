//! TUI syntax highlighting, line wrapping and link-aware reader layout.

use notee_core::LinkOccurrence;
use ratatui::style::{Color, Modifier, Style};
use unicode_width::UnicodeWidthChar;

const PY_WORDS: &str = "and as assert async await break class continue def del \
elif else except finally for from global if import in is lambda nonlocal not or pass raise \
return try while with yield";

const PY_CONSTANTS: &str = "False None True";

const PY_BUILTINS: &str = "abs aiter all anext any ascii bin bool breakpoint bytearray bytes \
callable chr classmethod compile complex delattr dict dir divmod enumerate eval exec filter \
float format frozenset getattr globals hasattr hash help hex id input int isinstance issubclass \
iter len list locals map max memoryview min next object oct open ord pow print property range \
repr reversed round set setattr slice sorted staticmethod str sum super tuple type vars zip \
BaseException Exception ArithmeticError AttributeError BufferError EOFError FileNotFoundError \
ImportError IndexError KeyError KeyboardInterrupt LookupError MemoryError NameError \
NotImplementedError OSError OverflowError PermissionError RecursionError RuntimeError \
StopIteration SyntaxError SystemExit TimeoutError TypeError UnicodeError ValueError \
ZeroDivisionError";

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

fn word_in(list: &str, word: &str) -> bool {
    list.split_whitespace().any(|w| w == word)
}

/// Matches tree-sitter python's `@type` heuristic: `^[A-Z].*[a-z]`.
fn is_type_name(word: &str) -> bool {
    let mut chars = word.chars();
    matches!(chars.next(), Some(c) if c.is_ascii_uppercase())
        && chars.any(|c| c.is_ascii_lowercase())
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

fn heading_style(_level: u8) -> Style {
    st(Color::Cyan, true, false, false)
}

fn directive_style() -> Style {
    st(Color::Magenta, true, false, false)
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
    /// Delimiter of an open Python triple-quoted string (`"` or `'`).
    triple: Option<char>,
}

struct ListPrefix {
    marker: (usize, usize),
    task: Option<(usize, usize, bool)>,
    content: usize,
}

fn space(ch: Option<char>) -> bool {
    matches!(ch, Some(' ' | '\t'))
}

/// CommonMark / `crates/notee-core/src/markdown.rs`: only spaces count for
/// fence indentation (up to 3).
fn leading_spaces(line: &str) -> usize {
    line.chars().take_while(|&c| c == ' ').count()
}

fn fence_open(line: &str) -> Option<Fence> {
    let indent = leading_spaces(line);
    if indent > 3 {
        return None;
    }
    let rest = &line[indent..];
    let marker = rest.chars().next().filter(|c| matches!(c, '`' | '~'))?;
    let len = rest.chars().take_while(|&c| c == marker).count();
    if len < 3 {
        return None;
    }
    if marker == '`' && rest[len..].contains('`') {
        return None;
    }
    let info = rest[len..].trim();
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
    let indent = leading_spaces(line);
    if indent > 3 {
        return false;
    }
    let rest = &line[indent..];
    let n = rest.chars().take_while(|&c| c == f.marker).count();
    n >= f.len && rest[n..].trim().is_empty()
}

fn is_py_open(line: &str) -> bool {
    let Some(body) = line.strip_prefix('@') else {
        return false;
    };
    let (keyword, rest) = match body.find(char::is_whitespace) {
        Some(i) => (&body[..i], &body[i..]),
        None => (body, ""),
    };
    keyword == "py" && rest.trim().is_empty()
}

fn is_py_end(line: &str) -> bool {
    line.trim_end() == "@end"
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

fn python_line(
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

    fn keyword_style() -> Style {
        st(Color::Magenta, true, false, false)
    }

    #[test]
    fn markdown_and_python_highlighting() {
        let mut state = HighlightState::default();
        let line = "## 标题 text";
        let styles = highlight_line(line, &mut state);
        assert_eq!(styles[0], fg(Color::DarkGray));
        assert_eq!(style_at(line, &styles, "标题 text"), heading_style(2));
        assert_eq!(heading_style(1), heading_style(6));
        assert_eq!(heading_style(3), st(Color::Cyan, true, false, false));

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

        let line = "> 引用 **粗体** `代码`";
        let styles = highlight_line(line, &mut state);
        assert_eq!(styles[0], fg(Color::Cyan));
        assert_eq!(
            style_at(line, &styles, "引用"),
            st(Color::DarkGray, false, true, false)
        );
        assert_eq!(
            style_at(line, &styles, "**粗体**"),
            st(Color::DarkGray, false, true, false).add_modifier(Modifier::BOLD)
        );
        assert_eq!(style_at(line, &styles, "`代码`"), fg(Color::Green));

        let line = r#"@property collection="AI笔记" tag="自动化","示例""#;
        let styles = highlight_line(line, &mut state);
        assert_eq!(style_at(line, &styles, "@property"), keyword_style());
        assert_eq!(style_at(line, &styles, "\"AI笔记\""), fg(Color::Green));
        assert_eq!(style_at(line, &styles, "collection"), Style::default());

        let line = "@trigger every day 09:00";
        let styles = highlight_line(line, &mut state);
        assert_eq!(style_at(line, &styles, "@trigger"), keyword_style());
        assert_eq!(style_at(line, &styles, "09"), fg(Color::Yellow));
        assert_eq!(style_at(line, &styles, ":00"), Style::default());

        let escaped = r#"\@property not="directive""#;
        let styles = highlight_line(escaped, &mut state);
        assert_eq!(style_at(escaped, &styles, "@property"), Style::default());

        // Only up to 3 leading spaces open/close a fence (matches Rust parser).
        highlight_line("   ```python", &mut state);
        assert!(state.fence.is_some());
        let styles = highlight_line("    ```", &mut state);
        assert!(state.fence.is_some());
        assert!(styles.iter().all(|&s| s == Style::default()));
        let line = "def greet(name): return \"hi\"  # note";
        let styles = highlight_line(line, &mut state);
        assert_eq!(style_at(line, &styles, "def"), keyword_style());
        assert_eq!(style_at(line, &styles, "greet"), fg(Color::Cyan));
        assert_eq!(style_at(line, &styles, "\"hi\""), fg(Color::Green));
        assert_eq!(
            style_at(line, &styles, "# note"),
            st(Color::DarkGray, false, true, false)
        );
        assert!(highlight_line("   ```   ", &mut state)
            .iter()
            .all(|&s| s == fg(Color::DarkGray)));
        assert!(state.fence.is_none());

        let line = "@py";
        assert!(highlight_line(line, &mut state)
            .iter()
            .all(|&s| s == keyword_style()));
        let line = "if x == 1:  # c";
        let styles = highlight_line(line, &mut state);
        assert_eq!(style_at(line, &styles, "if"), keyword_style());
        assert_eq!(style_at(line, &styles, "1"), fg(Color::Yellow));
        // Indented `@end` is Python code, not the block terminator.
        let line = "  @end";
        let styles = highlight_line(line, &mut state);
        assert!(state.py);
        assert_eq!(style_at(line, &styles, "@end"), Style::default());
        // Trailing whitespace after a column-0 `@end` still closes the block.
        let line = "@end  ";
        let styles = highlight_line(line, &mut state);
        assert!(!state.py);
        assert_eq!(style_at(line, &styles, "@end"), keyword_style());
        // Indented `@py` is not a directive at all.
        let line = "  @py";
        let styles = highlight_line(line, &mut state);
        assert!(!state.py);
        assert_eq!(style_at(line, &styles, "@py"), Style::default());

        // Python roles: keywords/constants/builtins/function calls/strings.
        assert_eq!(highlight_line("@py", &mut state), vec![keyword_style(); 3]);
        let line = "result = print(str(health))";
        let styles = highlight_line(line, &mut state);
        assert_eq!(style_at(line, &styles, "print"), fg(Color::Blue));
        assert_eq!(style_at(line, &styles, "str"), fg(Color::Blue));
        assert_eq!(style_at(line, &styles, "result"), Style::default());
        let line = "if ok and not done: greet( x )";
        let styles = highlight_line(line, &mut state);
        assert_eq!(style_at(line, &styles, "if"), keyword_style());
        assert_eq!(style_at(line, &styles, "greet"), fg(Color::Cyan));
        assert_eq!(style_at(line, &styles, "done"), Style::default());
        let line = "path = Path.home() / self.dir";
        let styles = highlight_line(line, &mut state);
        assert_eq!(style_at(line, &styles, "Path"), fg(Color::Blue));
        assert_eq!(style_at(line, &styles, "home"), fg(Color::Cyan));
        assert_eq!(style_at(line, &styles, "self"), fg(Color::Blue));
        let line = "flag = True; n = None; m = 25";
        let styles = highlight_line(line, &mut state);
        assert_eq!(style_at(line, &styles, "True"), fg(Color::Yellow));
        assert_eq!(style_at(line, &styles, "None"), fg(Color::Yellow));
        assert_eq!(style_at(line, &styles, "25"), fg(Color::Yellow));

        // Triple-quoted strings continue across lines.
        let line = "s = \"\"\"多行";
        let styles = highlight_line(line, &mut state);
        assert_eq!(style_at(line, &styles, "\"\"\"多行"), fg(Color::Green));
        assert_eq!(state.triple, Some('"'));
        let line = "字符串\"\"\" + x";
        let styles = highlight_line(line, &mut state);
        assert_eq!(style_at(line, &styles, "字符串\"\"\""), fg(Color::Green));
        assert_eq!(style_at(line, &styles, "x"), Style::default());
        assert_eq!(state.triple, None);

        // An unclosed @py block runs to the end of the text.
        let mut state = HighlightState::default();
        highlight_line("@py", &mut state);
        highlight_line("x = 1", &mut state);
        assert!(state.py);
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
