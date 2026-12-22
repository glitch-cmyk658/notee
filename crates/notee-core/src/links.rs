//! Wikilink parsing and resolution shared by Rust-side UIs (TUI, future CLI).
//!
//! Resolution follows NoteE's scheme A, matching the nvim plugin:
//! file name (stem, case-insensitive) first; if no stem matches, note title
//! (case-insensitive); multiple candidates are ambiguous; a `#anchor` must
//! match a Markdown heading in the target note (exact text after trimming).

use std::path::{Path, PathBuf};

use crate::vault::Vault;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WikiLink {
    /// Trimmed inner text before `|display` (e.g. `guide#键位速查`).
    pub raw: String,
    /// Target note name (empty for a same-note heading link like `[[#标题]]`).
    pub target: String,
    pub anchor: Option<String>,
    pub display: Option<String>,
}

impl WikiLink {
    pub fn label(&self) -> String {
        if self.target.is_empty() {
            match &self.anchor {
                Some(anchor) => format!("#{anchor}"),
                None => String::new(),
            }
        } else {
            self.target.clone()
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkSpan {
    /// Byte offset of the opening `[[` within the line.
    pub start: usize,
    /// Byte offset just past the closing `]]`.
    pub end: usize,
    pub link: WikiLink,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkOccurrence {
    /// 0-based line index.
    pub line: usize,
    pub start: usize,
    pub end: usize,
    pub link: WikiLink,
}

fn trim(s: &str) -> &str {
    s.trim()
}

pub fn parse_wikilink(inner: &str) -> WikiLink {
    let raw = trim(inner).to_string();
    let (target_part, display) = match raw.split_once('|') {
        Some((before, after)) => {
            let display = trim(after);
            (
                trim(before),
                if display.is_empty() {
                    None
                } else {
                    Some(display.to_string())
                },
            )
        }
        None => (raw.as_str(), None),
    };
    let (name, anchor) = match target_part.split_once('#') {
        Some((before, after)) => {
            let anchor = trim(after);
            (
                trim(before),
                if anchor.is_empty() {
                    None
                } else {
                    Some(anchor.to_string())
                },
            )
        }
        None => (target_part, None),
    };
    let target = name.to_string();
    WikiLink {
        raw,
        target,
        anchor,
        display,
    }
}

/// Find all `[[...]]` spans on one line. Does not look inside fenced code
/// blocks; callers that care about fences can skip those lines themselves.
pub fn parse_line_links(line: &str) -> Vec<LinkSpan> {
    let mut spans = Vec::new();
    let mut from = 0;
    while let Some(rel_start) = line[from..].find("[[") {
        let start = from + rel_start;
        let inner_start = start + 2;
        let Some(rel_end) = line[inner_start..].find("]]") else {
            break;
        };
        let inner_end = inner_start + rel_end;
        let end = inner_end + 2;
        spans.push(LinkSpan {
            start,
            end,
            link: parse_wikilink(&line[inner_start..inner_end]),
        });
        from = end;
    }
    spans
}

pub fn parse_links(text: &str) -> Vec<LinkOccurrence> {
    let mut out = Vec::new();
    for (line_idx, line) in text.lines().enumerate() {
        for span in parse_line_links(line) {
            out.push(LinkOccurrence {
                line: line_idx,
                start: span.start,
                end: span.end,
                link: span.link,
            });
        }
    }
    out
}

/// Markdown heading text (without leading `#`s or trailing `#`s), matching the
/// nvim plugin's permissive `^\s*#+\s+(.*?)\s*#*\s*$` rule.
fn heading_text(line: &str) -> Option<String> {
    let trimmed = line.trim();
    let hashes = trimmed.chars().take_while(|c| *c == '#').count();
    if hashes == 0 {
        return None;
    }
    let rest = &trimmed[hashes..];
    let mut chars = rest.chars();
    match chars.next() {
        Some(c) if c.is_whitespace() => {}
        _ => return None,
    }
    let text = rest
        .trim()
        .trim_end_matches(|c: char| c == '#' || c.is_whitespace());
    let text = text.trim();
    if text.is_empty() {
        None
    } else {
        Some(text.to_string())
    }
}

/// All headings in document order as `(1-based line number, text)`.
pub fn headings(text: &str) -> Vec<(usize, String)> {
    let mut out = Vec::new();
    for (idx, line) in text.lines().enumerate() {
        if let Some(text) = heading_text(line) {
            out.push((idx + 1, text));
        }
    }
    out
}

/// 1-based line number of the first heading whose text equals `anchor`.
pub fn find_heading(text: &str, anchor: &str) -> Option<usize> {
    let anchor = trim(anchor);
    if anchor.is_empty() {
        return None;
    }
    for (idx, line) in text.lines().enumerate() {
        if heading_text(line).as_deref() == Some(anchor) {
            return Some(idx + 1);
        }
    }
    None
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ResolutionStatus {
    #[default]
    Broken,
    Ok,
    Ambiguous,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LinkResolution {
    pub status: ResolutionStatus,
    /// Canonical target note path (for `Ok`).
    pub target: Option<PathBuf>,
    pub heading: Option<String>,
    /// 1-based line number of the heading in the target note.
    pub heading_line: Option<usize>,
    /// True when the target note exists but the heading was not found.
    pub heading_missing: bool,
    /// Candidate paths when `status` is `Ambiguous`.
    pub matches: Vec<PathBuf>,
}

fn find_by_stem<'a>(vault: &'a Vault, target: &str) -> Vec<&'a Path> {
    let wanted = target.to_lowercase();
    vault
        .notes()
        .iter()
        .filter(|note| {
            note.abs_path
                .file_stem()
                .map(|stem| stem.to_string_lossy().to_lowercase() == wanted)
                .unwrap_or(false)
        })
        .map(|note| note.abs_path.as_path())
        .collect()
}

fn find_by_title<'a>(vault: &'a Vault, target: &str) -> Vec<&'a Path> {
    let wanted = target.to_lowercase();
    vault
        .notes()
        .iter()
        .filter(|note| note.title.to_lowercase() == wanted)
        .map(|note| note.abs_path.as_path())
        .collect()
}

impl Vault {
    pub fn note(&self, abs_path: &Path) -> Option<&crate::vault::NoteRecord> {
        self.notes().iter().find(|note| note.abs_path == abs_path)
    }

    pub fn resolve_link(&self, from: &Path, link: &WikiLink) -> LinkResolution {
        if link.target.is_empty() {
            let Some(note) = self.note(from) else {
                return LinkResolution::default();
            };
            let Some(anchor) = &link.anchor else {
                return LinkResolution::default();
            };
            return match find_heading(&note.text, anchor) {
                Some(line) => LinkResolution {
                    status: ResolutionStatus::Ok,
                    target: Some(from.to_path_buf()),
                    heading: Some(anchor.clone()),
                    heading_line: Some(line),
                    heading_missing: false,
                    matches: Vec::new(),
                },
                None => LinkResolution {
                    status: ResolutionStatus::Broken,
                    heading: Some(anchor.clone()),
                    heading_missing: true,
                    ..Default::default()
                },
            };
        }

        let mut candidates = find_by_stem(self, &link.target);
        if candidates.is_empty() {
            candidates = find_by_title(self, &link.target);
        }
        if candidates.is_empty() {
            return LinkResolution::default();
        }
        if candidates.len() > 1 {
            return LinkResolution {
                status: ResolutionStatus::Ambiguous,
                matches: candidates.into_iter().map(Path::to_path_buf).collect(),
                ..Default::default()
            };
        }
        let target_path = candidates[0].to_path_buf();
        let mut resolution = LinkResolution {
            status: ResolutionStatus::Ok,
            target: Some(target_path.clone()),
            ..Default::default()
        };
        if let Some(anchor) = &link.anchor {
            resolution.heading = Some(anchor.clone());
            if let Some(note) = self.note(&target_path) {
                resolution.heading_line = find_heading(&note.text, anchor);
                resolution.heading_missing = resolution.heading_line.is_none();
            }
        }
        resolution
    }

    /// Every link in the vault that resolves to `target` (excluding self-links
    /// and ambiguous/broken links), sorted by source path and line.
    pub fn backlinks(&self, target: &Path) -> Vec<Backlink> {
        let target = std::fs::canonicalize(target).unwrap_or_else(|_| target.to_path_buf());
        let mut out = Vec::new();
        for note in self.notes() {
            if note.abs_path == target {
                continue;
            }
            for occ in parse_links(&note.text) {
                let res = self.resolve_link(&note.abs_path, &occ.link);
                if res.status == ResolutionStatus::Ok
                    && res.target.as_deref() == Some(target.as_path())
                {
                    out.push(Backlink {
                        source: note.abs_path.clone(),
                        line: occ.line + 1,
                        text: note
                            .text
                            .lines()
                            .nth(occ.line)
                            .unwrap_or_default()
                            .trim()
                            .to_string(),
                    });
                }
            }
        }
        out.sort_by(|a, b| a.source.cmp(&b.source).then(a.line.cmp(&b.line)));
        out
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Backlink {
    pub source: PathBuf,
    /// 1-based line number.
    pub line: usize,
    pub text: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_target_anchor_display() {
        let link = parse_wikilink(" guide #键位速查 | 看这里 ");
        assert_eq!(link.target, "guide");
        assert_eq!(link.anchor.as_deref(), Some("键位速查"));
        assert_eq!(link.display.as_deref(), Some("看这里"));

        let local = parse_wikilink("#当前标题");
        assert_eq!(local.target, "");
        assert_eq!(local.anchor.as_deref(), Some("当前标题"));
        assert_eq!(local.label(), "#当前标题");
    }

    #[test]
    fn parses_multiple_spans_on_a_line() {
        let spans = parse_line_links("a [[one]] b [[two|2]] c");
        assert_eq!(spans.len(), 2);
        assert_eq!(spans[0].link.target, "one");
        assert_eq!(spans[1].link.display.as_deref(), Some("2"));
        assert_eq!(
            &"a [[one]] b [[two|2]] c"[spans[0].start..spans[0].end],
            "[[one]]"
        );
        assert_eq!(
            &"a [[one]] b [[two|2]] c"[spans[1].start..spans[1].end],
            "[[two|2]]"
        );
    }

    #[test]
    fn finds_headings() {
        let text = "# Title\n## Sub # tail\n#not-heading\n###\n";
        let hs = headings(text);
        assert_eq!(
            hs,
            vec![(1, "Title".to_string()), (2, "Sub # tail".to_string())]
        );
        assert_eq!(find_heading(text, "Title"), Some(1));
        assert_eq!(find_heading(text, "Sub # tail"), Some(2));
        assert_eq!(find_heading(text, "missing"), None);
    }
}
