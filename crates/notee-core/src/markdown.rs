//! Minimal Markdown block scanner shared by directive parsing and link/heading
//! indexing. It understands fenced code blocks (backtick/tilde, CommonMark
//! indentation and closing-length rules), `@py ... @end` blocks, and indented
//! code lines, so directives and wikilinks inside code are never mistaken for
//! real metadata or links.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Fence {
    ch: char,
    len: usize,
}

fn leading_spaces(line: &str) -> usize {
    line.chars().take_while(|&c| c == ' ').count()
}

/// Detect an opening fence: up to 3 leading spaces, then at least 3 backticks
/// or tildes. Backtick info strings may not contain another backtick.
pub(crate) fn fence_open(line: &str) -> Option<Fence> {
    let indent = leading_spaces(line);
    if indent > 3 {
        return None;
    }
    let rest = &line[indent..];
    let ch = rest.chars().next()?;
    if ch != '`' && ch != '~' {
        return None;
    }
    let len = rest.chars().take_while(|&c| c == ch).count();
    if len < 3 {
        return None;
    }
    if ch == '`' && rest[len..].contains('`') {
        return None;
    }
    Some(Fence { ch, len })
}

/// A closing fence has the same character, at least the opening length, and
/// only trailing whitespace after it. Up to 3 leading spaces are allowed.
pub(crate) fn fence_close(line: &str, fence: Fence) -> bool {
    let indent = leading_spaces(line);
    if indent > 3 {
        return false;
    }
    let rest = &line[indent..];
    let count = rest.chars().take_while(|&c| c == fence.ch).count();
    count >= fence.len && rest[count..].trim().is_empty()
}

/// Bare `@py` line at column 0 (same rule as the strict parser).
pub(crate) fn is_py_open(line: &str) -> bool {
    let Some(body) = line.strip_prefix('@') else {
        return false;
    };
    let (keyword, rest) = match body.find(char::is_whitespace) {
        Some(i) => (&body[..i], &body[i..]),
        None => (body, ""),
    };
    keyword == "py" && rest.trim().is_empty()
}

/// Per-line flags (0-based) marking lines that are Python code inside an
/// `@py ... @end` block. Lines holding `@py`/`@end`, Markdown fences and prose
/// are false; an unclosed `@py` block runs to the end of the file so editing
/// completions keep working before `@end` is typed. Used by the language
/// server to build a virtual Python document whose line numbers line up with
/// the note.
pub fn py_code_flags(source: &str) -> Vec<bool> {
    let mut flags = Vec::new();
    let mut fence: Option<Fence> = None;
    let mut in_py = false;
    for (idx, raw_line) in source.lines().enumerate() {
        let line = if idx == 0 {
            raw_line.strip_prefix('\u{feff}').unwrap_or(raw_line)
        } else {
            raw_line
        };
        if in_py {
            if line.trim_end() == "@end" {
                in_py = false;
                flags.push(false);
            } else {
                flags.push(true);
            }
            continue;
        }
        if let Some(open) = fence {
            if fence_close(line, open) {
                fence = None;
            }
            flags.push(false);
            continue;
        }
        if let Some(open) = fence_open(line) {
            fence = Some(open);
            flags.push(false);
            continue;
        }
        if is_py_open(line) {
            in_py = true;
        }
        flags.push(false);
    }
    flags
}

pub(crate) fn is_indented_code(line: &str) -> bool {
    line.starts_with("    ") || line.starts_with('\t')
}

fn indent_width(line: &str) -> usize {
    let mut col = 0usize;
    for ch in line.chars() {
        match ch {
            ' ' => col += 1,
            '\t' => col += 4 - (col % 4),
            _ => break,
        }
    }
    col
}

/// If `line` starts a list item, return the column where item content begins
/// (marker indent + marker + following whitespace); used to keep list
/// continuation lines (including after a blank line) from becoming indented
/// code blocks.
fn list_content_indent(line: &str) -> Option<usize> {
    let spaces = leading_spaces(line);
    if spaces > 3 {
        return None;
    }
    let rest = &line[spaces..];
    let first = rest.chars().next()?;
    let (marker_len, after) = if matches!(first, '-' | '+' | '*') {
        (1usize, &rest[1..])
    } else if first.is_ascii_digit() {
        let digits = rest.chars().take_while(|c| c.is_ascii_digit()).count();
        if digits == 0 || digits > 9 {
            return None;
        }
        let after_digits = &rest[digits..];
        let delimiter = after_digits.chars().next()?;
        if delimiter != '.' && delimiter != ')' {
            return None;
        }
        (digits + 1, &after_digits[1..])
    } else {
        return None;
    };
    if !after.is_empty() && !after.starts_with(' ') && !after.starts_with('\t') {
        return None;
    }
    let mut col = spaces + marker_len;
    for ch in after.chars() {
        match ch {
            ' ' => col += 1,
            '\t' => col += 4 - (col % 4),
            _ => break,
        }
    }
    Some(col)
}

fn atx_heading(line: &str) -> bool {
    let indent = leading_spaces(line);
    if indent > 3 {
        return false;
    }
    let rest = &line[indent..];
    let hashes = rest.chars().take_while(|&c| c == '#').count();
    if hashes == 0 || hashes > 6 {
        return false;
    }
    let after = &rest[hashes..];
    after.is_empty() || after.starts_with(' ') || after.starts_with('\t')
}

fn thematic_break(line: &str) -> bool {
    let indent = leading_spaces(line);
    if indent > 3 {
        return false;
    }
    let mut marker: Option<char> = None;
    let mut count = 0usize;
    for ch in line[indent..].chars() {
        if ch == ' ' || ch == '\t' {
            continue;
        }
        if !matches!(ch, '-' | '*' | '_') {
            return false;
        }
        match marker {
            None => marker = Some(ch),
            Some(existing) if existing == ch => {}
            _ => return false,
        }
        count += 1;
    }
    count >= 3
}

enum State {
    Normal,
    Fence(Fence),
    PyBlock,
}

/// Iterate `(0-based line index, line)` for ordinary Markdown content lines,
/// skipping fenced code, `@py ... @end`, and indented code blocks. A leading
/// UTF-8 BOM is stripped from the first line. Indented lines only count as an
/// indented code block at the start of the document, after a blank line or a
/// closed fence/`@py` block, or as a continuation of another indented code
/// line; list/paragraph continuation lines stay content.
pub fn content_lines(text: &str) -> impl Iterator<Item = (usize, &str)> {
    let mut state = State::Normal;
    let mut prev_can_start_code = true;
    let mut in_indented = false;
    let mut list_indent: Option<usize> = None;
    text.lines().enumerate().filter_map(move |(idx, raw_line)| {
        let line = if idx == 0 {
            raw_line.strip_prefix('\u{feff}').unwrap_or(raw_line)
        } else {
            raw_line
        };
        match state {
            State::Fence(fence) => {
                if fence_close(line, fence) {
                    state = State::Normal;
                    prev_can_start_code = true;
                    in_indented = false;
                    list_indent = None;
                }
                None
            }
            State::PyBlock => {
                if line.trim_end() == "@end" {
                    state = State::Normal;
                    prev_can_start_code = true;
                    in_indented = false;
                    list_indent = None;
                }
                None
            }
            State::Normal => {
                if let Some(fence) = fence_open(line) {
                    state = State::Fence(fence);
                    prev_can_start_code = false;
                    in_indented = false;
                    list_indent = None;
                    return None;
                }
                if is_py_open(line) {
                    state = State::PyBlock;
                    prev_can_start_code = false;
                    in_indented = false;
                    list_indent = None;
                    return None;
                }
                if line.trim().is_empty() {
                    prev_can_start_code = true;
                    in_indented = false;
                    return Some((idx, line));
                }
                let indent = indent_width(line);
                if let Some(content_indent) = list_indent {
                    if indent >= content_indent {
                        in_indented = false;
                        prev_can_start_code = false;
                        return Some((idx, line));
                    }
                    list_indent = None;
                }
                if is_indented_code(line) && (prev_can_start_code || in_indented) {
                    in_indented = true;
                    prev_can_start_code = false;
                    return None;
                }
                if let Some(content_indent) = list_content_indent(line) {
                    list_indent = Some(content_indent);
                    in_indented = false;
                    prev_can_start_code = false;
                    return Some((idx, line));
                }
                in_indented = false;
                // ATX headings and thematic breaks end the previous paragraph,
                // so a following 4-space-indented line starts an indented code block.
                prev_can_start_code = atx_heading(line) || thematic_break(line);
                Some((idx, line))
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fence_detection_honors_indent_and_length() {
        assert!(fence_open("```").is_some());
        assert!(fence_open("   ```rust").is_some());
        assert!(fence_open("    ```").is_none());
        assert!(fence_open("``").is_none());
        assert!(fence_open("``` foo`bar").is_none());
        assert!(fence_open("~~~ info `ok`").is_some());

        let fence = fence_open("````").unwrap();
        assert!(!fence_close("```", fence));
        assert!(!fence_close("    ````", fence));
        assert!(fence_close("`````  ", fence));
        assert!(fence_close("  ````", fence));
    }

    #[test]
    fn content_lines_handles_bom_and_indented_code_context() {
        let text = "\u{feff}```md\n[[ghost]]\n```\n    [[code]]\n- item\n    [[nested]]\n\n    [[later]]\n";
        let lines: Vec<(usize, &str)> = content_lines(text).collect();
        assert_eq!(
            lines,
            vec![
                (4, "- item"),
                (5, "    [[nested]]"),
                (6, ""),
                (7, "    [[later]]")
            ]
        );
    }

    #[test]
    fn indented_code_starts_after_heading_and_thematic_break() {
        let text = "# Head\n    [[after_heading]]\n---\n    [[after_break]]\npara\n    [[lazy]]\n";
        let lines: Vec<(usize, &str)> = content_lines(text).collect();
        assert_eq!(
            lines,
            vec![(0, "# Head"), (2, "---"), (4, "para"), (5, "    [[lazy]]")]
        );
    }

    #[test]
    fn py_code_flags_handle_bom_fences_and_unclosed_blocks() {
        let text = "\u{feff}@py\nx = 1\n@end\n```md\n@py\nnot code\n```\n@py\ny = 2\n";
        assert_eq!(
            py_code_flags(text),
            vec![false, true, false, false, false, false, false, false, true]
        );
    }

    #[test]
    fn py_code_flags_match_parser_end_rules() {
        let text = "@py\n  @end\nz = 1\n@end  \nw\n";
        assert_eq!(py_code_flags(text), vec![false, true, true, false, false]);
    }
}
