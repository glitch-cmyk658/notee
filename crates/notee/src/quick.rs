use std::env;
use std::ffi::OsString;
use std::fs;
use std::io::{self, IsTerminal};
use std::path::{Path, PathBuf};
use std::process::Command;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use notee_core::{NoteeError, Vault};
use ratatui::style::{Color, Style};
use ratatui::text::{Line, Span};
use ratatui::Frame;

use crate::tui::resolve_vault_root;
use crate::ui::{accent_bold, dim, draw_popup, edit_style, edit_text, fit};

const QUICK_INIT: &str = include_str!("../../../nvim/quick.lua");

fn draft_path(root: &Path) -> PathBuf {
    root.join(".state").join("quick-draft.md")
}

fn quick_init_path(root: &Path) -> PathBuf {
    root.join(".state").join("notee-quick-init.lua")
}

fn write_file(path: &Path, data: &str) -> Result<(), NoteeError> {
    fs::write(path, data).map_err(|source| NoteeError::io(path.display().to_string(), source))
}

fn escape_property_value(value: &str) -> String {
    value
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', "\\n")
        .replace('\t', "\\t")
}

/// Use the real (lenient) parser so directives/fences are skipped when naming
/// the note, e.g. a draft starting with `@property` uses its prose title.
fn draft_title(draft: &str) -> String {
    let title = notee_core::parse_note_lenient(draft)
        .title
        .unwrap_or_default();
    let title = title.trim();
    if title.is_empty() {
        "随手记".to_string()
    } else {
        title.to_string()
    }
}

fn sanitize_stem(title: &str) -> String {
    let mut out = String::new();
    let mut dash = false;
    for ch in title.chars() {
        if ch.is_alphanumeric() || matches!(ch, '-' | '_' | '.') {
            out.push(ch);
            dash = false;
        } else if !dash && !out.is_empty() {
            out.push('-');
            dash = true;
        }
    }
    let trim = |text: &str| {
        text.trim_matches(|ch: char| matches!(ch, '-' | '.') || ch.is_whitespace())
            .to_string()
    };
    let mut stem = trim(&out);
    if stem.chars().count() > 60 {
        stem = trim(&stem.chars().take(60).collect::<String>());
    }
    if stem.is_empty() {
        "随手记".to_string()
    } else {
        stem
    }
}

fn unique_note_path(root: &Path, stem: &str) -> PathBuf {
    let first = root.join(format!("{stem}.md"));
    if !first.exists() {
        return first;
    }
    (2u32..)
        .map(|n| root.join(format!("{stem}-{n}.md")))
        .find(|path| !path.exists())
        .expect("an unused filename exists")
}

/// Turn the draft into a real note (optionally filing it into a collection)
/// and clear the draft.
fn finalize_draft(
    root: &Path,
    draft_file: &Path,
    collection: Option<&str>,
) -> Result<PathBuf, NoteeError> {
    let draft = fs::read_to_string(draft_file)
        .map_err(|source| NoteeError::io(draft_file.display().to_string(), source))?;
    let body = draft.trim_end();
    if body.trim().is_empty() {
        return Err(NoteeError::Invalid("草稿是空的".to_string()));
    }
    let path = unique_note_path(root, &sanitize_stem(&draft_title(&draft)));
    let declared = notee_core::parse_note_lenient(&draft).property.collection;
    let mut content = String::new();
    if let (Some(collection), None) = (
        collection.map(str::trim).filter(|value| !value.is_empty()),
        declared,
    ) {
        content.push_str(&format!(
            "@property collection=\"{}\"\n\n",
            escape_property_value(collection)
        ));
    }
    content.push_str(body.trim_start_matches('\n'));
    content.push('\n');
    write_file(&path, &content)?;
    if fs::remove_file(draft_file).is_err() {
        let _ = fs::write(draft_file, "");
    }
    Ok(path)
}

fn existing_collections(root: &Path) -> Vec<String> {
    let mut names = std::collections::BTreeSet::new();
    if let Ok(vault) = Vault::load(root) {
        for c in vault.notes().iter().filter_map(|n| n.collection.as_deref()) {
            let c = c.trim();
            if !c.is_empty() {
                names.insert(c.to_string());
            }
        }
    }
    names.into_iter().collect()
}

pub fn run_quick(root: Option<&Path>) -> Result<(), NoteeError> {
    let root = resolve_vault_root(root)?;
    if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        return Err(NoteeError::Invalid(
            "`notee quick` must run in an interactive terminal; bind your desktop shortcut to your own terminal emulator (for example `<terminal> -e notee quick`)".to_string(),
        ));
    }
    let state_dir = root.join(".state");
    fs::create_dir_all(&state_dir)
        .map_err(|source| NoteeError::io(state_dir.display().to_string(), source))?;
    let draft = draft_path(&root);
    if !draft.exists() {
        write_file(&draft, "")?;
    }
    let init = quick_init_path(&root);
    write_file(&init, QUICK_INIT)?;
    let nvim = env::var_os("NOTEE_NVIM").unwrap_or_else(|| OsString::from("nvim"));
    Command::new(nvim)
        .arg("-c")
        .arg("lua vim.cmd('luafile ' .. vim.fn.fnameescape(vim.env.NOTEE_QUICK_INIT))")
        .arg(&draft)
        .env("NOTEE_QUICK_INIT", &init)
        .status()
        .map_err(|source| {
            NoteeError::Invalid(format!(
                "cannot launch nvim for quick note: {source} (set NOTEE_NVIM to override)"
            ))
        })?;
    let draft_text = fs::read_to_string(&draft).unwrap_or_default();
    if draft_text.trim().is_empty() {
        let _ = fs::remove_file(&draft);
        return Ok(());
    }
    run_pick_draft(Some(&root))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PickMode {
    List,
    Input,
}

struct Picker {
    collections: Vec<String>,
    selected: usize,
    mode: PickMode,
    input: String,
    message: String,
    draft_title: String,
    draft_lines: usize,
}

impl Picker {
    fn new(root: &Path, draft: &str) -> Self {
        Self {
            collections: existing_collections(root),
            selected: 0,
            mode: PickMode::List,
            input: String::new(),
            message: String::new(),
            draft_title: draft_title(draft),
            draft_lines: draft.lines().count(),
        }
    }

    fn option_count(&self) -> usize {
        self.collections.len() + 2
    }

    fn option_label(&self, index: usize) -> String {
        if index < self.collections.len() {
            self.collections[index].clone()
        } else if index == self.collections.len() {
            "＋ 新建合集…".to_string()
        } else {
            "（不归类，放未收纳）".to_string()
        }
    }
}

enum PickResult {
    Filed,
    Skipped,
    StillRunning,
}

fn render_picker(frame: &mut Frame, picker: &Picker) {
    let width = frame.area().width.saturating_sub(8).clamp(30, 60);
    let inner = width.saturating_sub(2) as usize;
    let mut lines = vec![
        Line::from(Span::styled(
            fit(
                &format!(
                    " 收纳随手记：{}（{} 行）",
                    picker.draft_title, picker.draft_lines
                ),
                inner,
            ),
            accent_bold(Color::Cyan),
        )),
        Line::from(Span::styled(" 选一个合集收纳；草稿选完后自动清空", dim())),
    ];
    if picker.mode == PickMode::Input {
        lines.push(Line::from(Span::styled(
            " 新合集名：",
            Style::default().fg(Color::Gray),
        )));
        lines.push(Line::from(Span::styled(
            format!("  {}▏", picker.input),
            edit_style(),
        )));
        lines.push(Line::from(Span::styled(
            " Enter 确认 · Esc 返回列表",
            dim(),
        )));
    } else {
        for index in 0..picker.option_count() {
            let selected = index == picker.selected;
            let style = if selected {
                accent_bold(Color::Cyan).bg(crate::ui::SELECTED_BG)
            } else {
                Style::default()
            };
            let prefix = if selected { " ▶  " } else { "    " };
            lines.push(Line::from(Span::styled(
                format!("{prefix}{}", picker.option_label(index)),
                style,
            )));
        }
        if !picker.message.is_empty() {
            lines.push(Line::from(Span::styled(
                fit(&format!(" {}", picker.message), inner),
                Style::default().fg(Color::Yellow),
            )));
        }
        lines.push(Line::from(Span::styled(
            " ↑/↓ 选择  Enter 确认  Esc 跳过（草稿保留）  q 跳过",
            dim(),
        )));
    }
    let height = (lines.len() as u16 + 2).min(frame.area().height);
    draw_popup(frame, width, height, " 随手记 ", lines);
}

fn handle_picker_key(
    key: KeyEvent,
    picker: &mut Picker,
    root: &Path,
    draft_file: &Path,
) -> PickResult {
    if key.modifiers.contains(KeyModifiers::CONTROL) && matches!(key.code, KeyCode::Char('c')) {
        return PickResult::Skipped;
    }
    if picker.mode == PickMode::Input {
        match key.code {
            KeyCode::Esc => {
                picker.mode = PickMode::List;
                picker.message.clear();
            }
            KeyCode::Enter => {
                let name = picker.input.trim().to_string();
                if name.is_empty() {
                    picker.message = "合集名不能为空".to_string();
                } else {
                    return finish_pick(Some(&name), picker, root, draft_file);
                }
            }
            _ => {
                edit_text(&key, &mut picker.input);
            }
        }
        return PickResult::StillRunning;
    }
    let count = picker.option_count();
    match key.code {
        KeyCode::Esc | KeyCode::Char('q') => PickResult::Skipped,
        KeyCode::Char('j') | KeyCode::Down | KeyCode::Char('k') | KeyCode::Up => {
            let delta = if matches!(key.code, KeyCode::Char('j') | KeyCode::Down) {
                1
            } else {
                count - 1
            };
            picker.selected = (picker.selected + delta) % count;
            picker.message.clear();
            PickResult::StillRunning
        }
        KeyCode::Enter => {
            let index = picker.selected;
            if index < picker.collections.len() {
                let collection = picker.collections[index].clone();
                finish_pick(Some(&collection), picker, root, draft_file)
            } else if index == picker.collections.len() {
                picker.mode = PickMode::Input;
                picker.input.clear();
                picker.message.clear();
                PickResult::StillRunning
            } else {
                finish_pick(None, picker, root, draft_file)
            }
        }
        _ => PickResult::StillRunning,
    }
}

fn finish_pick(
    collection: Option<&str>,
    picker: &mut Picker,
    root: &Path,
    draft_file: &Path,
) -> PickResult {
    match finalize_draft(root, draft_file, collection) {
        Ok(_) => PickResult::Filed,
        Err(error) => {
            picker.message = format!("收纳失败：{error}");
            picker.mode = PickMode::List;
            PickResult::StillRunning
        }
    }
}

pub fn run_pick_draft(root: Option<&Path>) -> Result<(), NoteeError> {
    let root = resolve_vault_root(root)?;
    let draft_file = draft_path(&root);
    let draft = fs::read_to_string(&draft_file).unwrap_or_default();
    if draft.trim().is_empty() {
        return Ok(());
    }
    let mut picker = Picker::new(&root, &draft);
    crate::ui::run_terminal(
        &mut picker,
        |picker, frame| render_picker(frame, picker),
        |picker, key| {
            matches!(
                handle_picker_key(key, picker, &root, &draft_file),
                PickResult::Filed | PickResult::Skipped
            )
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn title_and_stem_are_sanitized() {
        assert_eq!(draft_title("# 买牛奶 & 面包\nrest"), "买牛奶 & 面包");
        assert_eq!(
            draft_title("@property collection=\"计划\"\n去看一下电路实验吧\n@trigger at 20:00\n"),
            "去看一下电路实验吧"
        );
        assert_eq!(sanitize_stem("买牛奶 & 面包"), "买牛奶-面包");
        assert_eq!(sanitize_stem("a/b:c*d?"), "a-b-c-d");
        assert_eq!(sanitize_stem("???"), "随手记");
    }

    #[test]
    fn finalize_writes_collection_clears_draft_and_avoids_duplicate_property() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::create_dir_all(root.join(".state")).unwrap();
        let draft = draft_path(root);
        fs::write(&draft, "# 买牛奶\n\n- 两盒\n").unwrap();
        let path = finalize_draft(root, &draft, Some("生活")).unwrap();
        assert_eq!(path, root.join("买牛奶.md"));
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "@property collection=\"生活\"\n\n# 买牛奶\n\n- 两盒\n"
        );
        assert!(!draft.exists());

        fs::write(
            &draft,
            "@property collection=\"计划\"\n去看一下电路实验吧\n",
        )
        .unwrap();
        let path = finalize_draft(root, &draft, Some("待办事项")).unwrap();
        assert_eq!(path, root.join("去看一下电路实验吧.md"));
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "@property collection=\"计划\"\n去看一下电路实验吧\n"
        );
    }

    #[test]
    fn finalize_unfiled_unique_names_and_empty_draft() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::create_dir_all(root.join(".state")).unwrap();
        fs::write(root.join("重复.md"), "existing\n").unwrap();
        let draft = draft_path(root);
        fs::write(&draft, "重复\n第二行\n").unwrap();
        let path = finalize_draft(root, &draft, None).unwrap();
        assert_eq!(path, root.join("重复-2.md"));
        assert!(!draft.exists());
        fs::write(&draft, "  \n\n").unwrap();
        assert!(finalize_draft(root, &draft, None).is_err());
        assert!(draft.exists());
    }
}
