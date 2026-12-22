use std::env;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use crossterm::cursor::Show;
use crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use crossterm::execute;
use crossterm::terminal::{
    disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen,
};
use notee_core::{NoteeError, Vault};
use ratatui::backend::CrosstermBackend;
use ratatui::layout::{Constraint, Direction, Layout};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use ratatui::{Frame, Terminal};

use crate::tui::resolve_vault_root;

const QUICK_INIT: &str = include_str!("../../../nvim/quick.lua");

fn draft_path(root: &Path) -> PathBuf {
    root.join(".state").join("quick-draft.md")
}

fn quick_init_path(root: &Path) -> PathBuf {
    root.join(".state").join("notee-quick-init.lua")
}

fn escape_property_value(value: &str) -> String {
    value
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', "\\n")
        .replace('\t', "\\t")
}

fn draft_title(draft: &str) -> String {
    let first = draft
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("");
    let title = first.trim_start_matches('#').trim();
    if title.is_empty() {
        "随手记".to_string()
    } else {
        title.to_string()
    }
}

fn sanitize_stem(title: &str) -> String {
    let mut out = String::new();
    let mut last_dash = false;
    for ch in title.chars() {
        let keep = ch.is_alphanumeric() || matches!(ch, '-' | '_' | '.');
        if keep {
            out.push(ch);
            last_dash = false;
        } else if !last_dash && !out.is_empty() {
            out.push('-');
            last_dash = true;
        }
    }
    let mut stem = out
        .trim_matches(|ch: char| ch == '-' || ch == '.' || ch.is_whitespace())
        .to_string();
    if stem.chars().count() > 60 {
        stem = stem.chars().take(60).collect();
        stem = stem
            .trim_end_matches(|ch: char| ch == '-' || ch == '.' || ch.is_whitespace())
            .to_string();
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
    let mut counter = 2u32;
    loop {
        let candidate = root.join(format!("{stem}-{counter}.md"));
        if !candidate.exists() {
            return candidate;
        }
        counter += 1;
    }
}

/// Turn the draft file into a real NoteE note in `root`, optionally tagged with
/// a collection, then clear the draft. Returns the created note path.
fn finalize_draft(
    root: &Path,
    draft_file: &Path,
    collection: Option<&str>,
) -> Result<PathBuf, NoteeError> {
    let draft = fs::read_to_string(draft_file).map_err(|source| NoteeError::Io {
        path: draft_file.display().to_string(),
        source,
    })?;
    let body = draft.trim_end();
    if body.trim().is_empty() {
        return Err(NoteeError::Invalid("草稿是空的".to_string()));
    }
    let title = draft_title(&draft);
    let stem = sanitize_stem(&title);
    let path = unique_note_path(root, &stem);
    let collection = collection.map(str::trim).filter(|value| !value.is_empty());
    let mut content = String::new();
    if let Some(collection) = collection {
        content.push_str(&format!(
            "@property collection=\"{}\"\n\n",
            escape_property_value(collection)
        ));
    }
    content.push_str(body.trim_start_matches('\n'));
    content.push('\n');
    fs::write(&path, content).map_err(|source| NoteeError::Io {
        path: path.display().to_string(),
        source,
    })?;
    if fs::remove_file(draft_file).is_err() {
        let _ = fs::write(draft_file, "");
    }
    Ok(path)
}

fn existing_collections(root: &Path) -> Vec<String> {
    let mut collections: Vec<String> = Vec::new();
    if let Ok(vault) = Vault::load(root) {
        for note in vault.notes() {
            if let Some(collection) = note
                .collection
                .as_deref()
                .map(str::trim)
                .filter(|collection| !collection.is_empty())
            {
                if !collections.iter().any(|name| name == collection) {
                    collections.push(collection.to_string());
                }
            }
        }
    }
    collections.sort();
    collections
}

fn spawn_kitty(
    app_id: &str,
    title: &str,
    args: &[OsString],
    envs: &[(&str, &OsStr)],
) -> io::Result<std::process::ExitStatus> {
    let kitty = env::var_os("NOTEE_KITTY").unwrap_or_else(|| OsString::from("kitty"));
    let mut command = Command::new(kitty);
    command
        .arg("--class")
        .arg(app_id)
        .arg("--title")
        .arg(title)
        .arg("-e")
        .args(args);
    for (key, value) in envs {
        command.env(key, value);
    }
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
}

pub fn run_quick(root: Option<&Path>) -> Result<(), NoteeError> {
    let root = resolve_vault_root(root)?;
    let state_dir = root.join(".state");
    fs::create_dir_all(&state_dir).map_err(|source| NoteeError::Io {
        path: state_dir.display().to_string(),
        source,
    })?;
    let draft = draft_path(&root);
    if !draft.exists() {
        fs::write(&draft, "").map_err(|source| NoteeError::Io {
            path: draft.display().to_string(),
            source,
        })?;
    }
    let init = quick_init_path(&root);
    fs::write(&init, QUICK_INIT).map_err(|source| NoteeError::Io {
        path: init.display().to_string(),
        source,
    })?;
    let nvim = env::var_os("NOTEE_NVIM").unwrap_or_else(|| OsString::from("nvim"));
    let editor_args = vec![
        nvim,
        OsString::from("-c"),
        OsString::from("lua vim.cmd('luafile ' .. vim.fn.fnameescape(vim.env.NOTEE_QUICK_INIT))"),
        draft.clone().into_os_string(),
    ];
    let editor_envs = [("NOTEE_QUICK_INIT", init.as_os_str())];
    spawn_kitty("notee-quick", "NoteE · 随手记", &editor_args, &editor_envs).map_err(|source| {
        NoteeError::Invalid(format!(
            "cannot launch kitty for quick note: {source} (set NOTEE_KITTY to override)"
        ))
    })?;

    let draft_text = fs::read_to_string(&draft).unwrap_or_default();
    if draft_text.trim().is_empty() {
        let _ = fs::remove_file(&draft);
        return Ok(());
    }
    let exe = env::current_exe().map_err(|source| NoteeError::Io {
        path: "notee".to_string(),
        source,
    })?;
    let picker_args = vec![
        exe.into_os_string(),
        OsString::from("pick-draft"),
        OsString::from("--root"),
        root.clone().into_os_string(),
    ];
    spawn_kitty("notee-quick-pick", "NoteE · 收纳随手记", &picker_args, &[]).map_err(|source| {
        NoteeError::Invalid(format!(
            "cannot launch kitty for collection picker: {source}"
        ))
    })?;
    Ok(())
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
    let area = frame.area();
    let width = area.width as usize;
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Min(1),
            Constraint::Length(1),
            Constraint::Length(1),
        ])
        .split(area);
    let header = format!(
        " 收纳随手记：{}（{} 行）",
        picker.draft_title, picker.draft_lines
    );
    frame.render_widget(
        Paragraph::new(Line::from(Span::styled(
            fit_width(&header, width),
            Style::default()
                .fg(Color::Cyan)
                .add_modifier(Modifier::BOLD),
        ))),
        chunks[0],
    );
    frame.render_widget(
        Paragraph::new(Line::from(Span::styled(
            " 选一个合集收纳这篇随手记；草稿选完后自动清空",
            Style::default().fg(Color::DarkGray),
        ))),
        chunks[1],
    );

    let mut lines: Vec<Line> = Vec::new();
    if picker.mode == PickMode::Input {
        lines.push(Line::from(Span::styled(
            " 新合集名：",
            Style::default().fg(Color::Gray),
        )));
        lines.push(Line::from(vec![
            Span::raw("  "),
            Span::styled(
                format!("{}▏", picker.input),
                Style::default()
                    .fg(Color::Yellow)
                    .add_modifier(Modifier::BOLD),
            ),
        ]));
        lines.push(Line::from(""));
        lines.push(Line::from(Span::styled(
            " Enter 确认 · Esc 返回列表",
            Style::default().fg(Color::DarkGray),
        )));
    } else {
        for index in 0..picker.option_count() {
            let selected = index == picker.selected;
            let style = if selected {
                Style::default()
                    .bg(Color::Indexed(236))
                    .fg(Color::Cyan)
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default()
            };
            let prefix = if selected { " ▶  " } else { "    " };
            lines.push(Line::from(Span::styled(
                format!("{prefix}{}", picker.option_label(index)),
                style,
            )));
        }
    }
    frame.render_widget(Paragraph::new(lines), chunks[2]);

    let status = if picker.message.is_empty() {
        " ".to_string()
    } else {
        format!(" {}", picker.message)
    };
    frame.render_widget(
        Paragraph::new(Line::from(Span::styled(
            fit_width(&status, width),
            Style::default().fg(Color::Yellow),
        ))),
        chunks[3],
    );
    let help = if picker.mode == PickMode::Input {
        " Enter 确认  Esc 返回"
    } else {
        " ↑/↓ 选择  Enter 确认  Esc 跳过（草稿保留）  q 跳过"
    };
    frame.render_widget(
        Paragraph::new(Line::from(Span::styled(
            fit_width(help, width),
            Style::default().fg(Color::DarkGray),
        ))),
        chunks[4],
    );
}

fn fit_width(text: &str, max_width: usize) -> String {
    use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};
    if UnicodeWidthStr::width(text) <= max_width {
        return text.to_string();
    }
    if max_width <= 1 {
        return "…".to_string();
    }
    let mut out = String::new();
    let mut width = 0usize;
    for ch in text.chars() {
        let char_width = UnicodeWidthChar::width(ch).unwrap_or(0);
        if width + char_width > max_width - 1 {
            break;
        }
        out.push(ch);
        width += char_width;
    }
    out.push('…');
    out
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
                    return PickResult::StillRunning;
                }
                return finish_pick(Some(&name), picker, root, draft_file);
            }
            KeyCode::Backspace => {
                picker.input.pop();
            }
            KeyCode::Char('u') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                picker.input.clear();
            }
            KeyCode::Char(ch)
                if !key.modifiers.contains(KeyModifiers::CONTROL)
                    && !key.modifiers.contains(KeyModifiers::ALT) =>
            {
                picker.input.push(ch);
            }
            _ => {}
        }
        return PickResult::StillRunning;
    }
    match key.code {
        KeyCode::Esc | KeyCode::Char('q') => PickResult::Skipped,
        KeyCode::Char('j') | KeyCode::Down => {
            let count = picker.option_count();
            picker.selected = (picker.selected + 1) % count;
            picker.message.clear();
            PickResult::StillRunning
        }
        KeyCode::Char('k') | KeyCode::Up => {
            let count = picker.option_count();
            picker.selected = (picker.selected + count - 1) % count;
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
        Ok(path) => {
            let _ = path;
            PickResult::Filed
        }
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

    enable_raw_mode().map_err(|source| NoteeError::Io {
        path: "tty".to_string(),
        source,
    })?;
    let mut stdout = io::stdout();
    if let Err(source) = execute!(stdout, EnterAlternateScreen) {
        let _ = disable_raw_mode();
        return Err(NoteeError::Io {
            path: "tty".to_string(),
            source,
        });
    }
    let backend = CrosstermBackend::new(stdout);
    let mut terminal = match Terminal::new(backend) {
        Ok(terminal) => terminal,
        Err(source) => {
            let _ = disable_raw_mode();
            return Err(NoteeError::Io {
                path: "tty".to_string(),
                source,
            });
        }
    };

    let result = (|| -> io::Result<()> {
        loop {
            terminal.draw(|frame| render_picker(frame, &picker))?;
            if !event::poll(Duration::from_millis(200))? {
                continue;
            }
            let Event::Key(key) = event::read()? else {
                continue;
            };
            if key.kind != KeyEventKind::Press {
                continue;
            }
            match handle_picker_key(key, &mut picker, &root, &draft_file) {
                PickResult::StillRunning => {}
                PickResult::Filed => break,
                PickResult::Skipped => break,
            }
        }
        Ok(())
    })();

    let _ = disable_raw_mode();
    let _ = execute!(terminal.backend_mut(), LeaveAlternateScreen, Show);
    let _ = terminal.show_cursor();
    result.map_err(|source| NoteeError::Io {
        path: "tty".to_string(),
        source,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn title_and_stem_are_sanitized() {
        assert_eq!(draft_title("# 买牛奶 & 面包\nrest"), "买牛奶 & 面包");
        let stem = sanitize_stem("买牛奶 & 面包");
        assert_eq!(stem, "买牛奶-面包");
        assert_eq!(sanitize_stem("a/b:c*d?"), "a-b-c-d");
        assert_eq!(sanitize_stem("???"), "随手记");
    }

    #[test]
    fn finalize_writes_collection_and_clears_draft() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let draft = draft_path(root);
        fs::create_dir_all(root.join(".state")).unwrap();
        fs::write(&draft, "# 买牛奶\n\n- 两盒\n").unwrap();
        let path = finalize_draft(root, &draft, Some("生活")).unwrap();
        assert_eq!(path, root.join("买牛奶.md"));
        let content = fs::read_to_string(&path).unwrap();
        assert_eq!(
            content,
            "@property collection=\"生活\"\n\n# 买牛奶\n\n- 两盒\n"
        );
        assert!(!draft.exists());
    }

    #[test]
    fn finalize_unfiled_and_unique_names() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::create_dir_all(root.join(".state")).unwrap();
        fs::write(root.join("重复.md"), "existing\n").unwrap();
        let draft = draft_path(root);
        fs::write(&draft, "重复\n第二行\n").unwrap();
        let path = finalize_draft(root, &draft, None).unwrap();
        assert_eq!(path, root.join("重复-2.md"));
        assert_eq!(fs::read_to_string(&path).unwrap(), "重复\n第二行\n");
        assert!(!draft.exists());
    }

    #[test]
    fn finalize_rejects_empty_draft() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::create_dir_all(root.join(".state")).unwrap();
        let draft = draft_path(root);
        fs::write(&draft, "  \n\n").unwrap();
        assert!(finalize_draft(root, &draft, None).is_err());
        assert!(draft.exists());
    }
}
