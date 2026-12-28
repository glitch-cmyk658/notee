use ratatui::style::Style;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct Fence {
    pub(super) marker: char,
    pub(super) len: usize,
    pub(super) python: bool,
}

#[derive(Default, PartialEq, Eq)]
pub(super) struct HighlightState {
    pub(super) fence: Option<Fence>,
    pub(super) py: bool,
    /// Delimiter of an open Python triple-quoted string (`"` or `'`).
    pub(super) triple: Option<char>,
}

pub(super) struct ListPrefix {
    pub(super) marker: (usize, usize),
    pub(super) task: Option<(usize, usize, bool)>,
    pub(super) content: usize,
}

pub(super) fn space(ch: Option<char>) -> bool {
    matches!(ch, Some(' ' | '\t'))
}

/// CommonMark / `crates/notee-core/src/markdown.rs`: only spaces count for
/// fence indentation (up to 3).
pub(super) fn leading_spaces(line: &str) -> usize {
    line.chars().take_while(|&c| c == ' ').count()
}

pub(super) fn fence_open(line: &str) -> Option<Fence> {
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

pub(super) fn fence_close(line: &str, f: Fence) -> bool {
    let indent = leading_spaces(line);
    if indent > 3 {
        return false;
    }
    let rest = &line[indent..];
    let n = rest.chars().take_while(|&c| c == f.marker).count();
    n >= f.len && rest[n..].trim().is_empty()
}

pub(super) fn is_py_open(line: &str) -> bool {
    let Some(body) = line.strip_prefix('@') else {
        return false;
    };
    let (keyword, rest) = match body.find(char::is_whitespace) {
        Some(i) => (&body[..i], &body[i..]),
        None => (body, ""),
    };
    keyword == "py" && rest.trim().is_empty()
}

pub(super) fn is_py_end(line: &str) -> bool {
    line.trim_end() == "@end"
}

pub(super) fn list_prefix(line: &str, indent: usize) -> Option<ListPrefix> {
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

pub(super) fn paint(
    chars: &[(usize, char)],
    styles: &mut [Style],
    start: usize,
    end: usize,
    style: Style,
) {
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
