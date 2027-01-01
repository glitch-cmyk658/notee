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

use crate::language::Language;
use crate::note_file::{escape_property_value, sanitize_stem, write_new_note};
use crate::tui::render::search_line;
use crate::ui::{
    accent_bold, dim, draw_popup, edit_style, edit_text, fit, shorten_home, width as display_width,
};
use crate::workspace::{self, Registry, WorkspaceEntry};

const QUICK_INIT: &str = include_str!("../../../nvim/quick.lua");

fn draft_path(root: &Path) -> PathBuf {
    root.join(".state").join("quick-draft.md")
}

fn read_draft(path: &Path) -> Result<String, NoteeError> {
    fs::read_to_string(path).map_err(|source| NoteeError::io(path.display(), source))
}

/// Use the real (lenient) parser so directives/fences are skipped when naming
/// the note, e.g. a draft starting with `@property` uses its prose title.
fn draft_title(draft: &str, lang: Language) -> String {
    let title = notee_core::parse_note_lenient(draft)
        .title
        .unwrap_or_default();
    let title = title.trim();
    if title.is_empty() {
        lang.text("随手记", "Quick note").to_string()
    } else {
        title.to_string()
    }
}

/// Turn the draft into a real note (optionally filing it into a collection)
/// and clear the draft.
fn finalize_draft(
    root: &Path,
    draft_file: &Path,
    collection: Option<&str>,
) -> Result<PathBuf, NoteeError> {
    let draft = read_draft(draft_file)?;
    let body = draft.trim_end();
    if body.trim().is_empty() {
        return Err(NoteeError::Invalid(
            tr!("草稿是空的", "Draft is empty").to_string(),
        ));
    }
    let lang = crate::language::current();
    let stem = sanitize_stem(&draft_title(&draft, lang), lang);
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
    let path = write_new_note(root, &stem, &content)?;
    if let Err(error) = fs::remove_file(draft_file) {
        eprintln!(
            "{}",
            message!(
                "已收纳到 {}，但未能删除草稿：{error}",
                "Filed as {}, but could not remove draft: {error}",
                path.display()
            )
        );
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
    // Collections explicitly created from the TUI may have no notes yet.
    if let Ok(declared) = notee_core::load_declared_collections(root) {
        names.extend(declared);
    }
    names.into_iter().collect()
}

fn launch_editor(init: &Path, draft: &Path) -> Result<(), NoteeError> {
    let nvim = env::var_os("NOTEE_NVIM").unwrap_or_else(|| OsString::from("nvim"));
    let status = Command::new(nvim)
        .arg("-c")
        .arg("lua vim.cmd('luafile ' .. vim.fn.fnameescape(vim.env.NOTEE_QUICK_INIT))")
        .arg(draft)
        .env("NOTEE_QUICK_INIT", init)
        .env("NOTEE_QUICK_LANG", tr!("zh-CN", "en"))
        .status()
        .map_err(|source| {
            NoteeError::Invalid(message!(
                "无法启动 nvim 速记：{source}（可通过 NOTEE_NVIM 指定编辑器）",
                "cannot launch nvim for quick note: {source} (set NOTEE_NVIM to override)"
            ))
        })?;
    if !status.success() {
        return Err(NoteeError::Invalid(message!(
            "速记编辑器异常退出（{status}），草稿保留在 {}",
            "Quick note editor failed ({status}). Draft kept at {}",
            draft.display()
        )));
    }
    Ok(())
}

fn record_workspace_use(root: &Path) {
    if let Ok(mut registry) = Registry::load_default() {
        registry.mark_used(root);
        if let Err(error) = registry.save() {
            eprintln!(
                "{}",
                message!(
                    "notee: 警告: 保存工作区状态失败：{error}",
                    "notee: warning: could not save workspace state: {error}"
                )
            );
        }
    }
}

fn interactive_terminal_error() -> NoteeError {
    NoteeError::Invalid(
        tr!("`notee quick` 需要交互式终端，请将快捷键绑定到终端命令（例如 `<terminal> -e notee quick`）", "`notee quick` must run in an interactive terminal; bind your desktop shortcut to your own terminal emulator (for example `<terminal> -e notee quick`)").to_string(),
    )
}

fn lock_draft(path: &Path) -> Result<workspace::FileLock, NoteeError> {
    workspace::try_acquire_file_lock(&workspace::lock_path_for(path))?.ok_or_else(|| {
        NoteeError::Invalid(message!(
            "另一个随手记窗口正在使用草稿 {}",
            "Another quick note window is already using draft {}",
            path.display()
        ))
    })
}

pub fn run_quick(root: Option<&Path>) -> Result<(), NoteeError> {
    if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        return Err(interactive_terminal_error());
    }
    let explicit_root = root.is_some() || env::var_os("NOTEE_ROOT").is_some();
    let (root, workspaces, draft) = if explicit_root {
        let root = workspace::resolve_vault_root(root)?;
        let draft = draft_path(&root);
        (Some(root), Vec::new(), draft)
    } else {
        let registry = Registry::load_default()?;
        let workspaces: Vec<WorkspaceEntry> = registry
            .entries()
            .into_iter()
            .filter(|entry| entry.valid)
            .collect();
        if workspaces.is_empty() {
            return Err(NoteeError::Invalid(
                tr!(
                    "还没有可用的工作区；先用 `notee workspace add <路径>` 登记",
                    "No workspace available. Register one with `notee workspace add <path>`"
                )
                .to_string(),
            ));
        }
        (
            None,
            workspaces,
            workspace::default_state_dir()?.join("quick-draft.md"),
        )
    };
    // Keep ownership through both editing and filing, including the picker.
    let _lock = lock_draft(&draft)?;
    if let Err(error) = fs::File::create_new(&draft) {
        if error.kind() != io::ErrorKind::AlreadyExists {
            return Err(NoteeError::io(draft.display(), error));
        }
        read_draft(&draft)?;
    }
    let init = draft.with_file_name("notee-quick-init.lua");
    fs::write(&init, QUICK_INIT).map_err(|source| NoteeError::io(init.display(), source))?;
    launch_editor(&init, &draft)?;
    let draft_text = read_draft(&draft)?;
    if draft_text.trim().is_empty() {
        let _ = fs::remove_file(&draft);
        return Ok(());
    }
    let preferred = env::current_dir()
        .ok()
        .and_then(|cwd| workspace::vault_ancestor(&cwd));
    let mut picker = Picker::new(root, workspaces, preferred, &draft_text, draft);
    run_picker_loop(&mut picker)?;
    if let Some(root) = picker.filed_root.clone() {
        record_workspace_use(&root);
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PickMode {
    Workspace,
    Collection,
    Input,
}

struct Picker {
    root: Option<PathBuf>,
    workspaces: Vec<WorkspaceEntry>,
    ws_selected: usize,
    collections: Vec<String>,
    selected: usize,
    mode: PickMode,
    input: String,
    message: String,
    draft_title: String,
    draft_lines: usize,
    draft_file: PathBuf,
    filed_root: Option<PathBuf>,
}

impl Picker {
    fn new(
        root: Option<PathBuf>,
        workspaces: Vec<WorkspaceEntry>,
        preferred: Option<PathBuf>,
        draft: &str,
        draft_file: PathBuf,
    ) -> Self {
        let mode = if root.is_some() {
            PickMode::Collection
        } else {
            PickMode::Workspace
        };
        let collections = root
            .as_deref()
            .map(existing_collections)
            .unwrap_or_default();
        let ws_selected = preferred
            .and_then(|path| {
                let canonical = fs::canonicalize(&path).unwrap_or(path);
                workspaces.iter().position(|entry| {
                    fs::canonicalize(&entry.path).unwrap_or_else(|_| entry.path.clone())
                        == canonical
                })
            })
            .unwrap_or(0);
        Self {
            root,
            workspaces,
            ws_selected,
            collections,
            selected: 0,
            mode,
            input: String::new(),
            message: String::new(),
            draft_title: draft_title(draft, crate::language::current()),
            draft_lines: draft.lines().count(),
            draft_file,
            filed_root: None,
        }
    }

    fn option_count(&self) -> usize {
        self.collections.len() + 2
    }

    fn option_label(&self, index: usize) -> String {
        if index < self.collections.len() {
            self.collections[index].clone()
        } else if index == self.collections.len() {
            tr!("＋ 新建合集…", "+ New collection…").to_string()
        } else {
            tr!("（不归类，放未收纳）", "Unfiled (no collection)").to_string()
        }
    }
}

enum PickResult {
    Filed,
    Skipped,
    StillRunning,
}

fn move_wrapped(selected: &mut usize, len: usize, delta: isize) {
    if len == 0 {
        *selected = 0;
    } else {
        *selected = ((*selected as isize + delta).rem_euclid(len as isize)) as usize;
    }
}

fn render_picker(frame: &mut Frame, picker: &Picker) {
    let width = frame
        .area()
        .width
        .saturating_sub(8)
        .clamp(30, 72)
        .min(frame.area().width);
    let inner = width.saturating_sub(2) as usize;
    let line_word = if picker.draft_lines == 1 {
        "line"
    } else {
        "lines"
    };
    let mut lines = vec![Line::from(Span::styled(
        fit(
            &message!(
                " 收纳随手记：{}（{} 行）",
                " File quick note: {} ({} {line_word})",
                picker.draft_title,
                picker.draft_lines
            ),
            inner,
        ),
        accent_bold(Color::Cyan),
    ))];
    match picker.mode {
        PickMode::Workspace => {
            lines.push(Line::from(Span::styled(
                fit(
                    tr!(
                        " 先选放到哪个工作区，再选合集；草稿收纳后清空",
                        " Choose a workspace, then a collection. Filing clears the draft."
                    ),
                    inner,
                ),
                dim(),
            )));
            for (index, entry) in picker.workspaces.iter().enumerate() {
                let selected = index == picker.ws_selected;
                let style = if selected {
                    accent_bold(Color::Cyan).bg(crate::ui::SELECTED_BG)
                } else {
                    Style::default()
                };
                let prefix = if selected { " ▶  " } else { "    " };
                let mut label = shorten_home(&entry.path);
                if let Some(notes) = entry.notes {
                    label.push_str(&message!("  · {notes} 篇", "  · Notes: {notes}"));
                }
                lines.push(Line::from(Span::styled(
                    fit(&format!("{prefix}{label}"), inner),
                    style,
                )));
            }
            if !picker.message.is_empty() {
                lines.push(Line::from(Span::styled(
                    fit(&format!(" {}", picker.message), inner),
                    Style::default().fg(Color::Yellow),
                )));
            }
            let full = tr!(
                " ↑/↓ 选择  Enter 确认  Esc 跳过（草稿保留）  q 跳过",
                " ↑/↓ Select  Enter Confirm  Esc/q Keep draft"
            );
            let short = tr!(
                " ↑/↓ 选择  Enter 确认  Esc/q 保留草稿",
                " ↑/↓ Select  Enter Confirm  Esc/q Keep draft"
            );
            let help = if display_width(full) <= inner {
                full
            } else {
                short
            };
            lines.push(Line::from(Span::styled(fit(help, inner), dim())));
        }
        PickMode::Collection => {
            if let Some(root) = &picker.root {
                lines.push(Line::from(Span::styled(
                    fit(
                        &message!(" 工作区：{}", " Workspace: {}", shorten_home(root)),
                        inner,
                    ),
                    dim(),
                )));
            }
            lines.push(Line::from(Span::styled(
                fit(
                    tr!(
                        " 选一个合集收纳；草稿选完后自动清空",
                        " Choose a collection. Filing clears the draft."
                    ),
                    inner,
                ),
                dim(),
            )));
            for index in 0..picker.option_count() {
                let selected = index == picker.selected;
                let style = if selected {
                    accent_bold(Color::Cyan).bg(crate::ui::SELECTED_BG)
                } else {
                    Style::default()
                };
                let prefix = if selected { " ▶  " } else { "    " };
                lines.push(Line::from(Span::styled(
                    fit(&format!("{prefix}{}", picker.option_label(index)), inner),
                    style,
                )));
            }
            if !picker.message.is_empty() {
                lines.push(Line::from(Span::styled(
                    fit(&format!(" {}", picker.message), inner),
                    Style::default().fg(Color::Yellow),
                )));
            }
            let back = if picker.workspaces.is_empty() {
                ""
            } else {
                tr!("  ← 换工作区", "  ← Workspace")
            };
            let full = message!(
                " ↑/↓ 选择  Enter 确认  Esc 跳过（草稿保留）  q 跳过{back}",
                " ↑/↓ Select  Enter Confirm  Esc/q Keep draft{back}"
            );
            let short = message!(
                " ↑/↓ 选择  Enter 确认  Esc/q 保留{back}",
                " ↑/↓ Select  Enter Confirm  Esc/q Keep{back}"
            );
            let help = if display_width(&full) <= inner {
                full
            } else {
                short
            };
            lines.push(Line::from(Span::styled(fit(&help, inner), dim())));
        }
        PickMode::Input => {
            if let Some(root) = &picker.root {
                lines.push(Line::from(Span::styled(
                    fit(
                        &message!(" 工作区：{}", " Workspace: {}", shorten_home(root)),
                        inner,
                    ),
                    dim(),
                )));
            }
            lines.push(Line::from(Span::styled(
                fit(tr!(" 新合集名：", " New collection name:"), inner),
                Style::default().fg(Color::Gray),
            )));
            lines.push(Line::from(Span::styled(
                search_line(&picker.input, inner),
                edit_style(),
            )));
            if !picker.message.is_empty() {
                lines.push(Line::from(Span::styled(
                    fit(&format!(" {}", picker.message), inner),
                    Style::default().fg(Color::Yellow),
                )));
            }
            lines.push(Line::from(Span::styled(
                fit(
                    tr!(
                        " Enter 确认 · Esc 返回列表",
                        " Enter Confirm · Esc Back to list"
                    ),
                    inner,
                ),
                dim(),
            )));
        }
    }
    let height = (lines.len() as u16 + 2).min(frame.area().height);
    draw_popup(
        frame,
        crate::ui::POPUP_BG,
        width,
        height,
        tr!(" 随手记 ", " Quick note "),
        lines,
    );
}

fn handle_picker_key(key: KeyEvent, picker: &mut Picker) -> PickResult {
    if key.modifiers.contains(KeyModifiers::CONTROL) && matches!(key.code, KeyCode::Char('c')) {
        return PickResult::Skipped;
    }
    match picker.mode {
        PickMode::Input => match key.code {
            KeyCode::Esc => {
                picker.mode = PickMode::Collection;
                picker.message.clear();
            }
            KeyCode::Enter => {
                let name = picker.input.trim().to_string();
                if name.is_empty() {
                    picker.message =
                        tr!("合集名不能为空", "Collection name cannot be empty").to_string();
                } else {
                    return finish_pick(Some(&name), picker);
                }
            }
            _ => {
                edit_text(&key, &mut picker.input);
            }
        },
        PickMode::Workspace => match key.code {
            KeyCode::Esc | KeyCode::Char('q') => return PickResult::Skipped,
            KeyCode::Char('j') | KeyCode::Down => {
                move_wrapped(&mut picker.ws_selected, picker.workspaces.len(), 1);
                picker.message.clear();
            }
            KeyCode::Char('k') | KeyCode::Up => {
                move_wrapped(&mut picker.ws_selected, picker.workspaces.len(), -1);
                picker.message.clear();
            }
            KeyCode::Enter => {
                let Some(entry) = picker.workspaces.get(picker.ws_selected).cloned() else {
                    return PickResult::StillRunning;
                };
                let root = fs::canonicalize(&entry.path).unwrap_or(entry.path);
                if !root.is_dir() {
                    picker.message = message!(
                        "工作区目录不存在：{}",
                        "Workspace directory does not exist: {}",
                        root.display()
                    );
                    return PickResult::StillRunning;
                }
                picker.collections = existing_collections(&root);
                picker.root = Some(root);
                picker.selected = 0;
                picker.mode = PickMode::Collection;
                picker.message.clear();
            }
            _ => {}
        },
        PickMode::Collection => match key.code {
            KeyCode::Esc | KeyCode::Char('q') => return PickResult::Skipped,
            KeyCode::Char('h') | KeyCode::Left if !picker.workspaces.is_empty() => {
                picker.mode = PickMode::Workspace;
                picker.message.clear();
            }
            KeyCode::Char('j') | KeyCode::Down => {
                let count = picker.option_count();
                move_wrapped(&mut picker.selected, count, 1);
                picker.message.clear();
            }
            KeyCode::Char('k') | KeyCode::Up => {
                let count = picker.option_count();
                move_wrapped(&mut picker.selected, count, -1);
                picker.message.clear();
            }
            KeyCode::Enter => {
                let index = picker.selected;
                if index < picker.collections.len() {
                    let collection = picker.collections[index].clone();
                    return finish_pick(Some(&collection), picker);
                } else if index == picker.collections.len() {
                    picker.mode = PickMode::Input;
                    picker.input.clear();
                    picker.message.clear();
                } else {
                    return finish_pick(None, picker);
                }
            }
            _ => {}
        },
    }
    PickResult::StillRunning
}

fn finish_pick(collection: Option<&str>, picker: &mut Picker) -> PickResult {
    let Some(root) = picker.root.clone() else {
        picker.message = tr!("还没有选择工作区", "No workspace selected").to_string();
        return PickResult::StillRunning;
    };
    match finalize_draft(&root, &picker.draft_file, collection) {
        Ok(_) => {
            picker.filed_root = Some(root);
            PickResult::Filed
        }
        Err(error) => {
            picker.message = message!("收纳失败：{error}", "Could not file note: {error}");
            picker.mode = PickMode::Collection;
            PickResult::StillRunning
        }
    }
}

fn run_picker_loop(picker: &mut Picker) -> Result<(), NoteeError> {
    crate::ui::run_terminal(
        picker,
        None,
        |picker, frame| render_picker(frame, picker),
        |_| false,
        |picker, key| match handle_picker_key(key, picker) {
            PickResult::Filed | PickResult::Skipped => crate::ui::TerminalAction::Quit,
            PickResult::StillRunning => crate::ui::TerminalAction::Continue,
        },
        |picker| matches!(picker.mode, PickMode::Input).then_some(&mut picker.input),
        |_, _| {},
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crossterm::event::KeyCode;

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    #[cfg(unix)]
    #[test]
    fn draft_lock_is_exclusive_and_read_failure_preserves_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let path = draft_path(dir.path());
        let lock = lock_draft(&path).unwrap();
        assert!(lock_draft(&path).is_err());
        drop(lock);
        let _lock = lock_draft(&path).unwrap();
        fs::write(&path, b"draft\xff").unwrap();
        assert!(read_draft(&path).is_err());
        assert_eq!(fs::read(&path).unwrap(), b"draft\xff");
    }

    #[test]
    fn title_and_stem_are_sanitized() {
        assert_eq!(
            draft_title("# 买牛奶 & 面包\nrest", Language::Chinese),
            "买牛奶 & 面包"
        );
        assert_eq!(
            draft_title(
                "@property collection=\"计划\"\n去看一下电路实验吧\n@trigger at 20:00\n",
                Language::Chinese
            ),
            "去看一下电路实验吧"
        );
        assert_eq!(
            draft_title("@property collection=\"计划\"\n", Language::English),
            "Quick note"
        );
        assert_eq!(
            sanitize_stem("买牛奶 & 面包", Language::Chinese),
            "买牛奶-面包"
        );
        assert_eq!(sanitize_stem("a/b:c*d?", Language::Chinese), "a-b-c-d");
        assert_eq!(sanitize_stem("???", Language::Chinese), "随手记");
        assert_eq!(sanitize_stem("???", Language::English), "Quick-note");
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

    fn workspace_entry(path: &Path) -> WorkspaceEntry {
        WorkspaceEntry {
            path: path.to_path_buf(),
            last_opened_ms: 0,
            notes: Some(1),
            collections: Some(1),
            last_collection: None,
            valid: true,
        }
    }

    #[test]
    fn picker_walks_workspace_then_collection() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("a");
        let b = dir.path().join("b");
        for (root, collection) in [(&a, "学习"), (&b, "工作")] {
            fs::create_dir_all(root).unwrap();
            fs::write(root.join(".notee"), "").unwrap();
            fs::write(
                root.join("x.md"),
                format!("@property collection=\"{collection}\"\n\n# X\n"),
            )
            .unwrap();
        }
        notee_core::add_declared_collection(&b, "空合集").unwrap();
        let draft_file = dir.path().join("draft.md");
        fs::write(&draft_file, "# 新笔记\n正文\n").unwrap();
        let workspaces = vec![workspace_entry(&a), workspace_entry(&b)];
        let mut picker = Picker::new(
            None,
            workspaces,
            Some(b.clone()),
            "# 新笔记\n正文\n",
            draft_file.clone(),
        );
        assert_eq!(picker.mode, PickMode::Workspace);
        assert_eq!(picker.ws_selected, 1, "cwd vault should be preselected");
        assert!(matches!(
            handle_picker_key(key(KeyCode::Enter), &mut picker),
            PickResult::StillRunning
        ));
        assert_eq!(picker.mode, PickMode::Collection);
        assert_eq!(picker.root.as_deref(), Some(b.as_path()));
        assert_eq!(
            picker.collections,
            vec!["工作".to_string(), "空合集".to_string()]
        );
        assert!(matches!(
            handle_picker_key(key(KeyCode::Char('h')), &mut picker),
            PickResult::StillRunning
        ));
        assert_eq!(picker.mode, PickMode::Workspace);
        assert!(matches!(
            handle_picker_key(key(KeyCode::Char('k')), &mut picker),
            PickResult::StillRunning
        ));
        assert!(matches!(
            handle_picker_key(key(KeyCode::Enter), &mut picker),
            PickResult::StillRunning
        ));
        assert_eq!(picker.root.as_deref(), Some(a.as_path()));
        assert!(matches!(
            handle_picker_key(key(KeyCode::Enter), &mut picker),
            PickResult::Filed
        ));
        assert_eq!(picker.filed_root.as_deref(), Some(a.as_path()));
        assert!(a.join("新笔记.md").exists());
        assert!(!draft_file.exists());
    }

    #[test]
    fn picker_files_draft_into_declared_empty_collection() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("a");
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join(".notee"), "").unwrap();
        notee_core::add_declared_collection(&root, "空合集").unwrap();
        let draft_file = dir.path().join("draft.md");
        fs::write(&draft_file, "# 新笔记\n正文\n").unwrap();
        let mut picker = Picker::new(
            None,
            vec![workspace_entry(&root)],
            Some(root.clone()),
            "# 新笔记\n正文\n",
            draft_file.clone(),
        );
        assert_eq!(picker.mode, PickMode::Workspace);
        assert!(matches!(
            handle_picker_key(key(KeyCode::Enter), &mut picker),
            PickResult::StillRunning
        ));
        assert_eq!(picker.mode, PickMode::Collection);
        assert_eq!(picker.collections, vec!["空合集".to_string()]);
        assert_eq!(picker.selected, 0);
        assert!(matches!(
            handle_picker_key(key(KeyCode::Enter), &mut picker),
            PickResult::Filed
        ));
        assert_eq!(
            fs::read_to_string(root.join("新笔记.md")).unwrap(),
            "@property collection=\"空合集\"\n\n# 新笔记\n正文\n"
        );
        assert!(!draft_file.exists());
    }

    #[test]
    fn picker_render_clamps_to_tiny_terminal() {
        use ratatui::{backend::TestBackend, Terminal};
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("a");
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join(".notee"), "").unwrap();
        let draft_file = dir.path().join("draft.md");
        fs::write(&draft_file, "# 新笔记\n").unwrap();
        let mut picker = Picker::new(
            None,
            vec![workspace_entry(&root)],
            Some(root.clone()),
            "# 新笔记\n",
            draft_file,
        );
        picker.mode = PickMode::Collection;
        picker.root = Some(root);
        let mut terminal = Terminal::new(TestBackend::new(16, 16)).unwrap();
        terminal
            .draw(|frame| render_picker(frame, &picker))
            .unwrap();
        let buffer = terminal.backend().buffer();
        let width = buffer.area.width as usize;
        let has_top_border = buffer.content().chunks(width).any(|row| {
            let text: String = row.iter().map(|cell| cell.symbol()).collect();
            text.contains('┌') && text.contains('┐')
        });
        assert!(has_top_border);
    }

    #[test]
    fn picker_skip_keeps_draft() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("a");
        fs::create_dir_all(&a).unwrap();
        let draft_file = dir.path().join("draft.md");
        fs::write(&draft_file, "# 新笔记\n").unwrap();
        let mut picker = Picker::new(
            None,
            vec![workspace_entry(&a)],
            None,
            "# 新笔记\n",
            draft_file.clone(),
        );
        assert!(matches!(
            handle_picker_key(key(KeyCode::Esc), &mut picker),
            PickResult::Skipped
        ));
        assert!(draft_file.exists());
        assert!(picker.filed_root.is_none());
    }
}
