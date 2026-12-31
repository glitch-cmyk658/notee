use std::path::{Path, PathBuf};

use notee_core::markdown::content_lines;
use notee_core::{directive_lines, parse_line_links, IndexedLink, LinkIndex, ResolutionStatus};
use serde_json::{json, Value};

use super::directives::{directive_help, directive_keyword};
use super::text::{
    line_range_json, normalize_doc_path, path_to_uri, position_params, position_to_byte,
};
use super::Server;

impl Server {
    pub(super) fn hover(&mut self, params: &Value) -> Option<Value> {
        let (uri, line0, character) = position_params(params)?;
        let (text, path) = self.doc_text_and_path(&uri)?;
        let line = text.lines().nth(line0 as usize)?.to_string();
        let col = position_to_byte(&line, character);
        let directive_line = directive_lines(&text)
            .get(line0 as usize)
            .copied()
            .unwrap_or(false);

        if directive_line && line.starts_with('@') {
            if let Some((name, end)) = directive_keyword(&line) {
                if col < end {
                    return Some(json!({
                        "contents": {"kind": "markdown", "value": directive_help(name)},
                        "range": line_range_json(line0, &line, 0, end)
                    }));
                }
            }
        }

        if !content_lines(&text).any(|(idx, _)| idx == line0 as usize) {
            return None;
        }
        let span = parse_line_links(&line)
            .into_iter()
            .find(|span| col >= span.start && col < span.end)?;
        let range = line_range_json(line0, &line, span.start, span.end);
        let canon = normalize_doc_path(&path);
        let in_root = self.doc_in_root(&path);
        let value = {
            if !in_root {
                message!(
                    "**`[[{}]]`**（当前笔记不在 NoteE 库内）",
                    "**`[[{}]]`** (This note is outside the NoteE vault.)",
                    span.link.label()
                )
            } else {
                let index = self.current_index();
                match index {
                    Some(index) => {
                        let in_index = index
                            .notes
                            .iter()
                            .any(|note| Path::new(&note.path) == canon.as_path());
                        if in_index {
                            // The note is indexed but this `[[...]]` is not one of
                            // its links (for example it sits inside a code block).
                            find_indexed_link(index, &canon, line0, span.start)
                                .map(|link| link_hover_markdown(index, link))?
                        } else {
                            message!(
                                "**`[[{}]]`**（当前没有可用的笔记库索引）",
                                "**`[[{}]]`** (Vault index unavailable.)",
                                span.link.label()
                            )
                        }
                    }
                    None => message!(
                        "**`[[{}]]`**（当前没有可用的笔记库索引）",
                        "**`[[{}]]`** (Vault index unavailable.)",
                        span.link.label()
                    ),
                }
            }
        };
        Some(json!({
            "contents": {"kind": "markdown", "value": value},
            "range": range
        }))
    }

    pub(super) fn definition(&mut self, params: &Value) -> Option<Value> {
        let (uri, line0, character) = position_params(params)?;
        let (text, path) = self.doc_text_and_path(&uri)?;
        let line = text.lines().nth(line0 as usize)?;
        let col = position_to_byte(line, character);
        if !content_lines(&text).any(|(idx, _)| idx == line0 as usize) {
            return None;
        }
        let span = parse_line_links(line)
            .into_iter()
            .find(|span| col >= span.start && col < span.end)?;
        let canon = normalize_doc_path(&path);
        let index = self.current_index()?;
        let link = find_indexed_link(index, &canon, line0, span.start)?;
        if link.status != ResolutionStatus::Ok || link.heading_missing {
            return None;
        }
        let target = PathBuf::from(link.target_path.as_deref()?);
        let target_line = link.heading_line.unwrap_or(1).saturating_sub(1);
        Some(json!({
            "uri": path_to_uri(&target),
            "range": {
                "start": {"line": target_line, "character": 0},
                "end": {"line": target_line, "character": 0}
            }
        }))
    }
}

fn find_indexed_link<'a>(
    index: &'a LinkIndex,
    canon: &Path,
    line0: u32,
    start_col: usize,
) -> Option<&'a IndexedLink> {
    let entry = index
        .notes
        .iter()
        .find(|note| Path::new(&note.path) == canon)?;
    entry
        .links
        .iter()
        .find(|link| link.line == line0 as usize + 1 && link.start_col == start_col)
}

fn link_hover_markdown(index: &LinkIndex, link: &IndexedLink) -> String {
    let root = Path::new(&index.root);
    let relative = |path: &str| -> String {
        Path::new(path)
            .strip_prefix(root)
            .map(|path| path.display().to_string())
            .unwrap_or_else(|_| path.to_string())
    };
    match link.status {
        ResolutionStatus::Ok => {
            let target_path = link.target_path.as_deref().unwrap_or("");
            let target = index.notes.iter().find(|note| note.path == target_path);
            let mut out = format!("**`[[{}]]`** → `{}`", link.label, relative(target_path));
            if let Some(target) = target {
                out.push_str(&message!("\n\n标题：{}", "\n\nTitle: {}", target.title));
                if let Some(collection) = &target.collection {
                    out.push_str(&message!(
                        "　·　合集：{collection}",
                        " · Collection: {collection}"
                    ));
                }
            }
            if let Some(anchor) = &link.anchor {
                match link.heading_line {
                    Some(line) => out.push_str(&message!(
                        "\n\n标题锚点 `#{anchor}` → 第 {line} 行",
                        "\n\nHeading `#{anchor}` → line {line}"
                    )),
                    None if link.heading_missing => {
                        out.push_str(&message!(
                            "\n\n⚠ 找不到标题 `#{anchor}`",
                            "\n\n⚠ Heading not found: `#{anchor}`"
                        ));
                    }
                    None => {}
                }
            }
            out
        }
        ResolutionStatus::Ambiguous => {
            let mut out = message!(
                "**`[[{}]]`** 匹配到多篇笔记：",
                "**`[[{}]]`** matches multiple notes:",
                link.label
            );
            for path in &link.matches {
                out.push_str(&format!("\n- `{}`", relative(path)));
            }
            out
        }
        ResolutionStatus::Broken => {
            if link.heading_missing {
                message!(
                    "⚠ 找不到标题 `#{}`（当前笔记或目标笔记里没有这个标题）",
                    "⚠ Heading not found: `#{}` (missing from the current or target note)",
                    link.anchor.clone().unwrap_or_default()
                )
            } else if link.target.is_empty() {
                message!(
                    "⚠ 当前笔记里找不到标题 `#{}`",
                    "⚠ This note has no heading `#{}`",
                    link.anchor.clone().unwrap_or_default()
                )
            } else {
                message!(
                    "**`[[{}]]`**：目标笔记不存在",
                    "**`[[{}]]`**: Target note does not exist",
                    link.label
                )
            }
        }
    }
}
