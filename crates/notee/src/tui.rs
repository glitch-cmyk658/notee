use std::collections::BTreeSet;
use std::env;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crossterm::cursor::Show;
use crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use crossterm::execute;
use crossterm::terminal::{
    disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen,
};
use notee_core::vault::NoteRecord;
use notee_core::{parse_links, LinkOccurrence, NoteeError, ResolutionStatus, Vault};
use ratatui::backend::CrosstermBackend;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use ratatui::{Frame, Terminal};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

const CARD_HEIGHT: usize = 3;
const SELECTED_BG: Color = Color::Indexed(236);

#[derive(Debug, Clone, PartialEq, Eq)]
struct Tab {
    name: String,
    /// `None` is the 未收纳/Inbox tab.
    collection: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MessageKind {
    Info,
    Warn,
    Error,
}

#[derive(Debug, Clone)]
struct ReaderSnapshot {
    path: PathBuf,
    scroll: usize,
    selected_link: Option<usize>,
}

#[derive(Debug, Clone, Default)]
struct RowPiece {
    text: String,
    link: Option<usize>,
    heading: bool,
    directive: bool,
}

#[derive(Debug, Clone, Default)]
struct VisualRow {
    pieces: Vec<RowPiece>,
}

#[derive(Debug, Clone)]
struct ReaderLayout {
    width: usize,
    rows: Vec<VisualRow>,
    /// First visual row for each 0-based source line.
    line_rows: Vec<usize>,
    /// First visual row for each link occurrence.
    link_rows: Vec<usize>,
}

struct ReaderState {
    path: PathBuf,
    title: String,
    text: String,
    occurrences: Vec<LinkOccurrence>,
    selected_link: Option<usize>,
    scroll: usize,
    pending_line: Option<usize>,
    history: Vec<ReaderSnapshot>,
    layout: Option<ReaderLayout>,
}

impl ReaderState {
    fn new(path: PathBuf, title: String, text: String) -> Self {
        let occurrences = parse_links(&text);
        let selected_link = if occurrences.is_empty() {
            None
        } else {
            Some(0)
        };
        Self {
            path,
            title,
            text,
            occurrences,
            selected_link,
            scroll: 0,
            pending_line: None,
            history: Vec::new(),
            layout: None,
        }
    }

    fn ensure_layout(&mut self, width: usize) {
        if self.layout.as_ref().map(|layout| layout.width) != Some(width) {
            self.layout = Some(build_reader_layout(&self.text, width, &self.occurrences));
        }
        if let Some(line) = self.pending_line.take() {
            if let Some(layout) = &self.layout {
                if line >= 1 && line <= layout.line_rows.len() {
                    self.scroll = layout.line_rows[line - 1].saturating_sub(2);
                }
            }
        }
    }
}

enum Action {
    None,
    Edit(PathBuf),
    Quit,
}

struct App {
    root: PathBuf,
    vault: Vault,
    tabs: Vec<Tab>,
    tab: usize,
    visible: Vec<usize>,
    selected: usize,
    list_scroll: usize,
    search_query: String,
    search_input: Option<String>,
    reader: Option<ReaderState>,
    status: String,
    status_kind: MessageKind,
    body_height: usize,
    should_quit: bool,
}

impl App {
    fn new(root: PathBuf, vault: Vault) -> Self {
        let mut app = Self {
            root,
            vault,
            tabs: Vec::new(),
            tab: 0,
            visible: Vec::new(),
            selected: 0,
            list_scroll: 0,
            search_query: String::new(),
            search_input: None,
            reader: None,
            status: String::new(),
            status_kind: MessageKind::Info,
            body_height: 20,
            should_quit: false,
        };
        app.rebuild_tabs();
        app.refresh_visible(None);
        app
    }

    fn rebuild_tabs(&mut self) {
        let previous = self.tabs.get(self.tab).map(|tab| tab.collection.clone());
        let mut names = BTreeSet::new();
        for note in self.vault.notes() {
            if let Some(collection) = note_collection(note) {
                names.insert(collection.to_string());
            }
        }
        let mut tabs: Vec<Tab> = names
            .into_iter()
            .map(|name| {
                let collection = Some(name.clone());
                Tab { name, collection }
            })
            .collect();
        tabs.push(Tab {
            name: "未收纳".to_string(),
            collection: None,
        });
        self.tabs = tabs;
        self.tab = previous
            .and_then(|collection| {
                self.tabs
                    .iter()
                    .position(|tab| tab.collection == collection)
            })
            .unwrap_or(0);
    }

    fn refresh_visible(&mut self, preserve: Option<&Path>) {
        let query = self.search_query.to_lowercase();
        let active_tab = self.tabs.get(self.tab).cloned();
        let mut indices: Vec<usize> = self
            .vault
            .notes()
            .iter()
            .enumerate()
            .filter(|(_, note)| {
                let tab_ok = match &active_tab {
                    Some(tab) => note_collection(note) == tab.collection.as_deref(),
                    None => true,
                };
                if !tab_ok {
                    return false;
                }
                if query.is_empty() {
                    return true;
                }
                note.title.to_lowercase().contains(&query)
                    || note.text.to_lowercase().contains(&query)
                    || note
                        .rel_path
                        .to_string_lossy()
                        .to_lowercase()
                        .contains(&query)
            })
            .map(|(index, _)| index)
            .collect();
        indices.sort_by(|&a, &b| {
            let a_note = &self.vault.notes()[a];
            let b_note = &self.vault.notes()[b];
            b_note
                .mtime_ms
                .cmp(&a_note.mtime_ms)
                .then_with(|| a_note.rel_path.cmp(&b_note.rel_path))
        });
        self.visible = indices;
        if let Some(path) = preserve {
            if let Some(pos) = self
                .visible
                .iter()
                .position(|&index| self.vault.notes()[index].abs_path == path)
            {
                self.selected = pos;
            }
        }
        if self.visible.is_empty() {
            self.selected = 0;
        } else if self.selected >= self.visible.len() {
            self.selected = self.visible.len() - 1;
        }
    }

    fn selected_note(&self) -> Option<&NoteRecord> {
        self.visible
            .get(self.selected)
            .and_then(|&index| self.vault.notes().get(index))
    }

    fn set_status(&mut self, message: impl Into<String>, kind: MessageKind) {
        self.status = message.into();
        self.status_kind = kind;
    }

    fn clear_status(&mut self) {
        self.status.clear();
        self.status_kind = MessageKind::Info;
    }

    fn switch_tab(&mut self, delta: isize) {
        if self.tabs.is_empty() {
            return;
        }
        let len = self.tabs.len() as isize;
        let next = (self.tab as isize + delta).rem_euclid(len) as usize;
        if next == self.tab {
            return;
        }
        self.tab = next;
        self.search_query.clear();
        self.search_input = None;
        self.selected = 0;
        self.list_scroll = 0;
        self.clear_status();
        self.refresh_visible(None);
    }

    fn move_selection(&mut self, delta: isize) {
        if self.visible.is_empty() {
            return;
        }
        let max = self.visible.len() as isize - 1;
        self.selected = (self.selected as isize + delta).clamp(0, max) as usize;
        self.clear_status();
    }

    fn open_selected_reader(&mut self) {
        let Some(note) = self.selected_note() else {
            return;
        };
        let reader = ReaderState::new(note.abs_path.clone(), note.title.clone(), note.text.clone());
        self.reader = Some(reader);
        self.clear_status();
    }

    fn handle_key(&mut self, key: KeyEvent) -> Action {
        if key.modifiers.contains(KeyModifiers::CONTROL) && matches!(key.code, KeyCode::Char('c')) {
            self.should_quit = true;
            return Action::Quit;
        }
        if self.search_input.is_some() {
            return self.handle_search_key(key);
        }
        if self.reader.is_some() {
            return self.handle_reader_key(key);
        }
        match key.code {
            KeyCode::Char('q') => {
                self.should_quit = true;
                Action::Quit
            }
            KeyCode::Char('j') | KeyCode::Down => {
                self.move_selection(1);
                Action::None
            }
            KeyCode::Char('k') | KeyCode::Up => {
                self.move_selection(-1);
                Action::None
            }
            KeyCode::Char('g') => {
                self.selected = 0;
                self.list_scroll = 0;
                self.clear_status();
                Action::None
            }
            KeyCode::Char('G') => {
                self.selected = self.visible.len().saturating_sub(1);
                self.clear_status();
                Action::None
            }
            KeyCode::Char('h') | KeyCode::Left | KeyCode::BackTab => {
                self.switch_tab(-1);
                Action::None
            }
            KeyCode::Char('l') | KeyCode::Right | KeyCode::Tab => {
                self.switch_tab(1);
                Action::None
            }
            KeyCode::Enter => {
                self.open_selected_reader();
                Action::None
            }
            KeyCode::Char('e') => {
                let path = self.selected_note().map(|note| note.abs_path.clone());
                path.map(Action::Edit).unwrap_or(Action::None)
            }
            KeyCode::Char('/') => {
                self.search_input = Some(self.search_query.clone());
                self.clear_status();
                Action::None
            }
            _ => Action::None,
        }
    }

    fn handle_search_key(&mut self, key: KeyEvent) -> Action {
        let mut input = self.search_input.clone().unwrap_or_default();
        match key.code {
            KeyCode::Enter => {
                self.search_input = None;
                return Action::None;
            }
            KeyCode::Esc => {
                self.search_input = None;
                self.search_query.clear();
                self.selected = 0;
                self.list_scroll = 0;
                self.refresh_visible(None);
                return Action::None;
            }
            KeyCode::Backspace => {
                input.pop();
            }
            KeyCode::Char('u') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                input.clear();
            }
            KeyCode::Char(c)
                if !key.modifiers.contains(KeyModifiers::CONTROL)
                    && !key.modifiers.contains(KeyModifiers::ALT) =>
            {
                input.push(c);
            }
            _ => return Action::None,
        }
        self.search_query = input.clone();
        self.search_input = Some(input);
        self.selected = 0;
        self.list_scroll = 0;
        self.refresh_visible(None);
        Action::None
    }

    fn handle_reader_key(&mut self, key: KeyEvent) -> Action {
        match key.code {
            KeyCode::Char('q') | KeyCode::Esc => {
                self.close_reader_to_list();
                Action::None
            }
            KeyCode::Char('b') | KeyCode::Backspace => {
                self.reader_back();
                Action::None
            }
            KeyCode::Char('e') => self
                .reader
                .as_ref()
                .map(|reader| Action::Edit(reader.path.clone()))
                .unwrap_or(Action::None),
            KeyCode::Char('j') | KeyCode::Down => {
                self.scroll_reader(1);
                Action::None
            }
            KeyCode::Char('k') | KeyCode::Up => {
                self.scroll_reader(-1);
                Action::None
            }
            KeyCode::PageDown | KeyCode::Char('d') => {
                let page = self.body_height.saturating_sub(2).max(1) as isize;
                self.scroll_reader(page);
                Action::None
            }
            KeyCode::PageUp | KeyCode::Char('u') => {
                let page = self.body_height.saturating_sub(2).max(1) as isize;
                self.scroll_reader(-page);
                Action::None
            }
            KeyCode::Char('g') => {
                if let Some(reader) = &mut self.reader {
                    reader.scroll = 0;
                }
                self.clear_status();
                Action::None
            }
            KeyCode::Char('G') => {
                if let Some(reader) = &mut self.reader {
                    let rows = reader
                        .layout
                        .as_ref()
                        .map(|layout| layout.rows.len())
                        .unwrap_or(0);
                    reader.scroll = rows.saturating_sub(self.body_height);
                }
                self.clear_status();
                Action::None
            }
            KeyCode::Tab | KeyCode::Char(']') => {
                self.cycle_reader_link(1);
                Action::None
            }
            KeyCode::BackTab | KeyCode::Char('[') => {
                self.cycle_reader_link(-1);
                Action::None
            }
            KeyCode::Enter => {
                self.follow_selected_link();
                Action::None
            }
            _ => Action::None,
        }
    }

    fn scroll_reader(&mut self, delta: isize) {
        if let Some(reader) = &mut self.reader {
            let next = (reader.scroll as isize + delta).max(0) as usize;
            reader.scroll = next;
            self.clear_status();
        }
    }

    fn cycle_reader_link(&mut self, delta: isize) {
        let Some(reader) = &mut self.reader else {
            return;
        };
        if reader.occurrences.is_empty() {
            self.set_status("这篇笔记没有 [[链接]]", MessageKind::Info);
            return;
        }
        let len = reader.occurrences.len() as isize;
        let current = reader.selected_link.unwrap_or(0) as isize;
        let next = (current + delta).rem_euclid(len) as usize;
        reader.selected_link = Some(next);
        if let Some(layout) = &reader.layout {
            if let Some(&row) = layout.link_rows.get(next) {
                if row != usize::MAX {
                    reader.scroll = row.saturating_sub(2);
                }
            }
        }
        self.clear_status();
    }

    fn follow_selected_link(&mut self) {
        let Some(reader) = &self.reader else {
            return;
        };
        let Some(link_index) = reader.selected_link else {
            self.set_status("这篇笔记没有 [[链接]]", MessageKind::Info);
            return;
        };
        let Some(occurrence) = reader.occurrences.get(link_index).cloned() else {
            return;
        };
        let from_path = reader.path.clone();
        let from_scroll = reader.scroll;
        let from_selected = reader.selected_link;
        let resolution = self.vault.resolve_link(&from_path, &occurrence.link);
        let label = occurrence.link.label();
        match resolution.status {
            ResolutionStatus::Ambiguous => {
                let names: Vec<String> = resolution
                    .matches
                    .iter()
                    .take(3)
                    .map(|path| {
                        path.file_name()
                            .map(|name| name.to_string_lossy().into_owned())
                            .unwrap_or_else(|| path.display().to_string())
                    })
                    .collect();
                self.set_status(
                    format!("[[{label}]] 匹配到多篇笔记：{}", names.join("、")),
                    MessageKind::Warn,
                );
            }
            ResolutionStatus::Broken => {
                if resolution.heading_missing {
                    let anchor = occurrence.link.anchor.clone().unwrap_or_default();
                    self.set_status(
                        format!("[[{label}]] 找不到标题 #{anchor}"),
                        MessageKind::Warn,
                    );
                } else {
                    self.set_status(format!("[[{label}]] 目标不存在"), MessageKind::Error);
                }
            }
            ResolutionStatus::Ok => {
                let Some(target_path) = resolution.target.clone() else {
                    return;
                };
                if target_path == from_path {
                    if let Some(line) = resolution.heading_line {
                        if let Some(reader) = &mut self.reader {
                            reader.scroll = reader
                                .layout
                                .as_ref()
                                .and_then(|layout| {
                                    layout.line_rows.get(line.saturating_sub(1)).copied()
                                })
                                .unwrap_or(0)
                                .saturating_sub(2);
                        }
                        self.clear_status();
                    } else if resolution.heading_missing {
                        let anchor = occurrence.link.anchor.clone().unwrap_or_default();
                        self.set_status(format!("找不到标题 #{anchor}"), MessageKind::Warn);
                    }
                    return;
                }
                let Some(note) = self.vault.note(&target_path) else {
                    self.set_status(format!("[[{label}]] 目标不存在"), MessageKind::Error);
                    return;
                };
                let title = note.title.clone();
                let text = note.text.clone();
                let mut history = self
                    .reader
                    .as_ref()
                    .map(|reader| reader.history.clone())
                    .unwrap_or_default();
                history.push(ReaderSnapshot {
                    path: from_path,
                    scroll: from_scroll,
                    selected_link: from_selected,
                });
                let mut next = ReaderState::new(target_path, title.clone(), text);
                next.pending_line = resolution.heading_line;
                next.history = history;
                self.reader = Some(next);
                if resolution.heading_missing {
                    let anchor = occurrence.link.anchor.clone().unwrap_or_default();
                    self.set_status(
                        format!("已打开「{title}」，但找不到标题 #{anchor}"),
                        MessageKind::Warn,
                    );
                } else {
                    self.clear_status();
                }
            }
        }
    }

    fn reader_back(&mut self) {
        let Some(reader) = &mut self.reader else {
            return;
        };
        let Some(snapshot) = reader.history.pop() else {
            self.close_reader_to_list();
            return;
        };
        let Some(note) = self.vault.note(&snapshot.path) else {
            self.set_status(
                format!("返回目标不存在：{}", snapshot.path.display()),
                MessageKind::Error,
            );
            return;
        };
        let title = note.title.clone();
        let text = note.text.clone();
        let history = reader.history.clone();
        let mut restored = ReaderState::new(snapshot.path, title, text);
        restored.scroll = snapshot.scroll;
        restored.selected_link = snapshot
            .selected_link
            .filter(|&index| index < restored.occurrences.len());
        restored.history = history;
        self.reader = Some(restored);
        self.clear_status();
    }

    fn close_reader_to_list(&mut self) {
        let Some(reader) = self.reader.take() else {
            return;
        };
        if let Some(note_index) = self
            .vault
            .notes()
            .iter()
            .position(|note| note.abs_path == reader.path)
        {
            if !self.visible.contains(&note_index) {
                let collection =
                    note_collection(&self.vault.notes()[note_index]).map(str::to_string);
                if let Some(tab_pos) = self
                    .tabs
                    .iter()
                    .position(|tab| tab.collection == collection)
                {
                    self.tab = tab_pos;
                    self.search_query.clear();
                    self.search_input = None;
                    self.refresh_visible(None);
                }
            }
            if let Some(pos) = self.visible.iter().position(|&index| index == note_index) {
                self.selected = pos;
            }
        }
        self.clear_status();
    }

    fn reload_after_edit(&mut self) {
        let selected_path = self.selected_note().map(|note| note.abs_path.clone());
        let reader_snapshot = self.reader.as_ref().map(|reader| {
            (
                reader.path.clone(),
                reader.scroll,
                reader.selected_link,
                reader.history.clone(),
            )
        });
        match Vault::load(&self.root) {
            Ok(vault) => self.vault = vault,
            Err(error) => {
                self.set_status(format!("重新加载笔记库失败：{error}"), MessageKind::Error);
                return;
            }
        }
        self.rebuild_tabs();
        self.refresh_visible(selected_path.as_deref());
        if let Some((path, scroll, selected_link, history)) = reader_snapshot {
            if let Some(note) = self.vault.note(&path) {
                let title = note.title.clone();
                let text = note.text.clone();
                let mut reader = ReaderState::new(path, title, text);
                reader.scroll = scroll;
                reader.selected_link = selected_link
                    .filter(|&index| index < reader.occurrences.len())
                    .or_else(|| (!reader.occurrences.is_empty()).then_some(0));
                reader.history = history;
                self.reader = Some(reader);
            } else {
                self.reader = None;
                self.set_status("笔记已被删除，已返回列表", MessageKind::Warn);
            }
        }
    }

    fn render(&mut self, frame: &mut Frame) {
        let area = frame.area();
        let chunks = Layout::default()
            .direction(Direction::Vertical)
            .constraints([
                Constraint::Length(1),
                Constraint::Min(1),
                Constraint::Length(1),
                Constraint::Length(1),
            ])
            .split(area);
        let header_area = chunks[0];
        let body_area = chunks[1];
        let status_area = chunks[2];
        let footer_area = chunks[3];
        self.body_height = body_area.height.max(1) as usize;

        if self.reader.is_some() {
            self.render_reader(frame, header_area, body_area, status_area, footer_area);
        } else {
            self.render_list(frame, header_area, body_area, status_area, footer_area);
        }
    }

    fn render_list(
        &mut self,
        frame: &mut Frame,
        header_area: Rect,
        body_area: Rect,
        status_area: Rect,
        footer_area: Rect,
    ) {
        let mut tab_spans: Vec<Span> = vec![Span::raw(" ")];
        for (index, tab) in self.tabs.iter().enumerate() {
            let active = index == self.tab;
            let style = if active {
                Style::default()
                    .fg(Color::Cyan)
                    .add_modifier(Modifier::BOLD | Modifier::UNDERLINED)
            } else {
                Style::default()
                    .fg(Color::DarkGray)
                    .add_modifier(Modifier::UNDERLINED)
            };
            tab_spans.push(Span::styled(format!(" {} ", tab.name), style));
            tab_spans.push(Span::raw("  "));
        }
        frame.render_widget(Paragraph::new(Line::from(tab_spans)), header_area);

        let width = body_area.width as usize;
        let visible_count = (self.body_height / CARD_HEIGHT).max(1);
        if !self.visible.is_empty() {
            if self.selected < self.list_scroll {
                self.list_scroll = self.selected;
            }
            if self.selected >= self.list_scroll + visible_count {
                self.list_scroll = self.selected + 1 - visible_count;
            }
            let max_scroll = self.visible.len().saturating_sub(1);
            if self.list_scroll > max_scroll {
                self.list_scroll = max_scroll;
            }
        } else {
            self.list_scroll = 0;
        }

        let mut lines: Vec<Line> = Vec::new();
        if self.visible.is_empty() {
            let message = if self.search_query.is_empty() {
                "这个合集里还没有笔记"
            } else {
                "没有匹配的笔记"
            };
            lines.push(Line::from(""));
            lines.push(Line::from(Span::styled(
                format!("  {message}"),
                Style::default().fg(Color::DarkGray),
            )));
        } else {
            let now_ms = now_ms();
            for (offset, &note_index) in self
                .visible
                .iter()
                .skip(self.list_scroll)
                .take(visible_count)
                .enumerate()
            {
                let absolute = self.list_scroll + offset;
                let selected = absolute == self.selected;
                let note = &self.vault.notes()[note_index];
                let bg = if selected {
                    Style::default().bg(SELECTED_BG)
                } else {
                    Style::default()
                };
                let title_style = if selected {
                    bg.fg(Color::Cyan).add_modifier(Modifier::BOLD)
                } else {
                    Style::default().add_modifier(Modifier::BOLD)
                };
                let prefix = if selected { "▶ " } else { "  " };
                let meta = note_meta(note, now_ms);
                let meta_width = display_width(&meta);
                let title_avail = width.saturating_sub(2 + meta_width + 1);
                let title = fit_width(&note.title, title_avail);
                let gap = width.saturating_sub(2 + display_width(&title) + meta_width);
                lines.push(Line::from(vec![
                    Span::styled(
                        prefix,
                        bg.fg(if selected {
                            Color::Cyan
                        } else {
                            Color::DarkGray
                        }),
                    ),
                    Span::styled(title, title_style),
                    Span::styled(" ".repeat(gap), bg),
                    Span::styled(meta, bg.fg(Color::DarkGray)),
                ]));
                let preview = preview_for(&note.text, &note.title);
                let preview_text = fit_width(&format!("  {preview}"), width);
                let preview_style = if selected {
                    bg.fg(Color::Gray)
                } else {
                    Style::default().fg(Color::DarkGray)
                };
                lines.push(Line::from(Span::styled(preview_text, preview_style)));
                lines.push(Line::from(Span::styled(" ".repeat(width), bg)));
            }
        }
        frame.render_widget(Paragraph::new(lines), body_area);

        let (status_text, status_style) = if !self.status.is_empty() {
            (
                self.status.clone(),
                match self.status_kind {
                    MessageKind::Info => Style::default().fg(Color::Gray),
                    MessageKind::Warn => Style::default().fg(Color::Yellow),
                    MessageKind::Error => Style::default().fg(Color::Red),
                },
            )
        } else {
            (
                self.default_list_status(),
                Style::default().fg(Color::DarkGray),
            )
        };
        let status_text = fit_width(&status_text, width);
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(status_text, status_style))),
            status_area,
        );

        if let Some(input) = &self.search_input {
            let text = fit_width(&format!(" / {input}▏"), width);
            frame.render_widget(
                Paragraph::new(Line::from(Span::styled(
                    text,
                    Style::default()
                        .fg(Color::Yellow)
                        .add_modifier(Modifier::BOLD),
                ))),
                footer_area,
            );
        } else {
            let help = "←/→ 合集  j/k 选择  Enter 阅读  e 编辑  / 搜索  q 退出";
            frame.render_widget(
                Paragraph::new(Line::from(Span::styled(
                    fit_width(&format!(" {help}"), width),
                    Style::default().fg(Color::DarkGray),
                ))),
                footer_area,
            );
        }
    }

    fn default_list_status(&self) -> String {
        if !self.search_query.is_empty() {
            format!(" 搜索 “{}” · {} 篇", self.search_query, self.visible.len())
        } else {
            let tab_name = self
                .tabs
                .get(self.tab)
                .map(|tab| tab.name.as_str())
                .unwrap_or("");
            format!(
                " NoteE · {} · {} · {} 篇",
                shorten_home(&self.root),
                tab_name,
                self.visible.len()
            )
        }
    }

    fn render_reader(
        &mut self,
        frame: &mut Frame,
        header_area: Rect,
        body_area: Rect,
        status_area: Rect,
        footer_area: Rect,
    ) {
        let width = body_area.width.max(1) as usize;
        let height = body_area.height.max(1) as usize;
        let root = self.root.clone();
        let Some(reader) = self.reader.as_mut() else {
            return;
        };
        reader.ensure_layout(width);
        if let Some(layout) = &reader.layout {
            let max_scroll = layout.rows.len().saturating_sub(height);
            if reader.scroll > max_scroll {
                reader.scroll = max_scroll;
            }
        }
        let header_width = header_area.width as usize;
        let rel = relative_to(&root, &reader.path);
        let right = format!("{} 链接 ", reader.occurrences.len());
        let title = fit_width(
            &reader.title,
            header_width.saturating_sub(display_width(&right) + 12),
        );
        let left_width = 1 + display_width(&title) + 3 + display_width(&rel);
        let gap = header_width.saturating_sub(left_width + display_width(&right));
        let header_line = Line::from(vec![
            Span::raw(" "),
            Span::styled(
                title,
                Style::default()
                    .fg(Color::Cyan)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(format!(" · {rel}"), Style::default().fg(Color::DarkGray)),
            Span::raw(" ".repeat(gap)),
            Span::styled(right, Style::default().fg(Color::DarkGray)),
        ]);
        frame.render_widget(Paragraph::new(header_line), header_area);

        let mut lines: Vec<Line> = Vec::new();
        if let Some(layout) = &reader.layout {
            let selected = reader.selected_link;
            for row in layout.rows.iter().skip(reader.scroll).take(height) {
                let mut spans: Vec<Span> = Vec::new();
                for piece in &row.pieces {
                    let style = if let Some(link_index) = piece.link {
                        if selected == Some(link_index) {
                            Style::default()
                                .bg(Color::Yellow)
                                .fg(Color::Black)
                                .add_modifier(Modifier::BOLD)
                        } else {
                            Style::default()
                                .fg(Color::Cyan)
                                .add_modifier(Modifier::UNDERLINED)
                        }
                    } else if piece.heading {
                        Style::default().add_modifier(Modifier::BOLD)
                    } else if piece.directive {
                        Style::default().fg(Color::DarkGray)
                    } else {
                        Style::default()
                    };
                    spans.push(Span::styled(piece.text.clone(), style));
                }
                lines.push(Line::from(spans));
            }
        }
        frame.render_widget(Paragraph::new(lines), body_area);

        let status = if !self.status.is_empty() {
            Some((
                self.status.clone(),
                match self.status_kind {
                    MessageKind::Info => Style::default().fg(Color::Gray),
                    MessageKind::Warn => Style::default().fg(Color::Yellow),
                    MessageKind::Error => Style::default().fg(Color::Red),
                },
            ))
        } else {
            self.reader_link_status()
        };
        let (status_text, status_style) = match status {
            Some((text, style)) => (fit_width(&format!(" {text}"), width), style),
            None => (String::new(), Style::default().fg(Color::DarkGray)),
        };
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(status_text, status_style))),
            status_area,
        );
        let help = "j/k 滚动  PgUp/PgDn 翻页  Tab 选链接  Enter 跳转  b 返回  e 编辑  q 列表";
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(
                fit_width(&format!(" {help}"), width),
                Style::default().fg(Color::DarkGray),
            ))),
            footer_area,
        );
    }

    fn reader_link_status(&self) -> Option<(String, Style)> {
        let reader = self.reader.as_ref()?;
        let Some(link_index) = reader.selected_link else {
            return Some((
                "这篇笔记没有 [[链接]]".to_string(),
                Style::default().fg(Color::DarkGray),
            ));
        };
        let occurrence = reader.occurrences.get(link_index)?;
        let resolution = self.vault.resolve_link(&reader.path, &occurrence.link);
        let label = occurrence.link.label();
        let counter = format!("[{}/{}] ", link_index + 1, reader.occurrences.len());
        match resolution.status {
            ResolutionStatus::Ok => {
                let title = resolution
                    .target
                    .as_deref()
                    .and_then(|path| self.vault.note(path))
                    .map(|note| note.title.clone())
                    .unwrap_or_default();
                let mut text = format!("{counter}[[{label}]] → {title}");
                let mut style = Style::default().fg(Color::Gray);
                if resolution.heading_missing {
                    let anchor = occurrence.link.anchor.clone().unwrap_or_default();
                    text = format!("{text} · 找不到标题 #{anchor}");
                    style = Style::default().fg(Color::Yellow);
                }
                Some((text, style))
            }
            ResolutionStatus::Ambiguous => {
                let names: Vec<String> = resolution
                    .matches
                    .iter()
                    .take(3)
                    .map(|path| {
                        path.file_name()
                            .map(|name| name.to_string_lossy().into_owned())
                            .unwrap_or_default()
                    })
                    .collect();
                Some((
                    format!("{counter}[[{label}]] → 多义：{}", names.join("、")),
                    Style::default().fg(Color::Yellow),
                ))
            }
            ResolutionStatus::Broken => {
                if resolution.heading_missing {
                    Some((
                        format!("{counter}[[{label}]] → 已解析，但找不到标题"),
                        Style::default().fg(Color::Yellow),
                    ))
                } else {
                    Some((
                        format!("{counter}[[{label}]] → 目标不存在"),
                        Style::default().fg(Color::Red),
                    ))
                }
            }
        }
    }
}

fn note_collection(note: &NoteRecord) -> Option<&str> {
    note.collection
        .as_deref()
        .map(str::trim)
        .filter(|collection| !collection.is_empty())
}

fn now_ms() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis())
        .unwrap_or(0)
}

fn format_age(mtime_ms: u128, now_ms: u128) -> String {
    if now_ms <= mtime_ms {
        return "刚刚".to_string();
    }
    let secs = (now_ms - mtime_ms) / 1000;
    if secs < 60 {
        "刚刚".to_string()
    } else if secs < 3600 {
        format!("{}m", secs / 60)
    } else if secs < 86_400 {
        format!("{}h", secs / 3600)
    } else if secs < 30 * 86_400 {
        format!("{}d", secs / 86_400)
    } else if secs < 365 * 86_400 {
        format!("{}mo", secs / (30 * 86_400))
    } else {
        format!("{}y", secs / (365 * 86_400))
    }
}

fn note_meta(note: &NoteRecord, now_ms: u128) -> String {
    let mut parts: Vec<String> = Vec::new();
    if !note.tags.is_empty() {
        parts.push(
            note.tags
                .iter()
                .map(|tag| format!("#{tag}"))
                .collect::<Vec<_>>()
                .join(" "),
        );
    }
    parts.push(format_age(note.mtime_ms, now_ms));
    parts.join(" · ")
}

fn preview_for(text: &str, title: &str) -> String {
    let mut parts: Vec<String> = Vec::new();
    let mut in_code = false;
    let mut in_fence = false;
    let mut fence_char = '`';
    for raw in text.lines() {
        let trimmed = raw.trim();
        if in_code {
            if trimmed == "@end" {
                in_code = false;
            }
            continue;
        }
        if in_fence {
            let is_close = (fence_char == '`' && trimmed.starts_with("```"))
                || (fence_char == '~' && trimmed.starts_with("~~~"));
            if is_close {
                in_fence = false;
            }
            continue;
        }
        if trimmed.is_empty() {
            continue;
        }
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            in_fence = true;
            fence_char = trimmed.chars().next().unwrap_or('`');
            continue;
        }
        if trimmed == "@py" {
            in_code = true;
            continue;
        }
        if trimmed.starts_with('@') {
            continue;
        }
        let clean = trimmed.trim_start_matches('#').trim();
        if clean.is_empty() || clean == title {
            continue;
        }
        parts.push(clean.to_string());
        if parts.len() >= 2 {
            break;
        }
    }
    if parts.is_empty() {
        "(空笔记)".to_string()
    } else {
        parts.join(" · ")
    }
}

fn display_width(text: &str) -> usize {
    UnicodeWidthStr::width(text)
}

fn fit_width(text: &str, max_width: usize) -> String {
    if max_width == 0 {
        return String::new();
    }
    if display_width(text) <= max_width {
        return text.to_string();
    }
    if max_width == 1 {
        return "…".to_string();
    }
    let mut out = String::new();
    let mut width = 0usize;
    for ch in text.chars() {
        let width_ch = UnicodeWidthChar::width(ch).unwrap_or(0);
        if width + width_ch > max_width - 1 {
            break;
        }
        out.push(ch);
        width += width_ch;
    }
    out.push('…');
    out
}

fn shorten_home(path: &Path) -> String {
    if let Some(home) = env::var_os("HOME") {
        let home = PathBuf::from(home);
        if let Ok(stripped) = path.strip_prefix(&home) {
            if stripped.as_os_str().is_empty() {
                return "~".to_string();
            }
            return format!("~/{}", stripped.display());
        }
    }
    path.display().to_string()
}

fn relative_to(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .map(|rel| rel.display().to_string())
        .unwrap_or_else(|_| shorten_home(path))
}

fn push_styled_char(
    ch: char,
    attrs: (Option<usize>, bool, bool),
    width: usize,
    current: &mut Vec<RowPiece>,
    row_width: &mut usize,
    rows: &mut Vec<VisualRow>,
    link_rows: &mut [usize],
) {
    if ch == '\r' || ch == '\n' {
        return;
    }
    let expanded: Vec<char> = if ch == '\t' {
        let spaces = 4 - (*row_width % 4);
        vec![' '; spaces]
    } else {
        vec![ch]
    };
    for c in expanded {
        let char_width = UnicodeWidthChar::width(c).unwrap_or(0);
        if char_width == 0 {
            continue;
        }
        if *row_width > 0 && *row_width + char_width > width {
            rows.push(VisualRow {
                pieces: std::mem::take(current),
            });
            *row_width = 0;
        }
        if let Some(link_index) = attrs.0 {
            if link_index < link_rows.len() && link_rows[link_index] == usize::MAX {
                link_rows[link_index] = rows.len();
            }
        }
        let same_attrs = current
            .last()
            .map(|piece| {
                piece.link == attrs.0 && piece.heading == attrs.1 && piece.directive == attrs.2
            })
            .unwrap_or(false);
        if same_attrs {
            if let Some(piece) = current.last_mut() {
                piece.text.push(c);
            }
        } else {
            current.push(RowPiece {
                text: c.to_string(),
                link: attrs.0,
                heading: attrs.1,
                directive: attrs.2,
            });
        }
        *row_width += char_width;
    }
}

fn build_reader_layout(text: &str, width: usize, occurrences: &[LinkOccurrence]) -> ReaderLayout {
    let width = width.max(1);
    let lines: Vec<&str> = text.lines().collect();
    let mut by_line: Vec<Vec<(usize, &LinkOccurrence)>> = vec![Vec::new(); lines.len()];
    for (index, occurrence) in occurrences.iter().enumerate() {
        if occurrence.line < by_line.len() {
            by_line[occurrence.line].push((index, occurrence));
        }
    }
    let mut rows: Vec<VisualRow> = Vec::new();
    let mut line_rows = vec![0usize; lines.len()];
    let mut link_rows = vec![usize::MAX; occurrences.len()];
    for (line_index, line) in lines.iter().enumerate() {
        line_rows[line_index] = rows.len();
        let trimmed = line.trim_start();
        let heading = trimmed.starts_with('#');
        let directive = line.starts_with('@');
        let mut current: Vec<RowPiece> = Vec::new();
        let mut row_width = 0usize;
        let line_occurrences = &by_line[line_index];
        for (byte_index, ch) in line.char_indices() {
            let link_index = line_occurrences
                .iter()
                .find(|(_, occurrence)| {
                    byte_index >= occurrence.start && byte_index < occurrence.end
                })
                .map(|(index, _)| *index);
            push_styled_char(
                ch,
                (link_index, heading, directive),
                width,
                &mut current,
                &mut row_width,
                &mut rows,
                &mut link_rows,
            );
        }
        if !current.is_empty() {
            rows.push(VisualRow { pieces: current });
        } else if rows.len() == line_rows[line_index] {
            rows.push(VisualRow::default());
        }
    }
    if rows.is_empty() {
        rows.push(VisualRow::default());
    }
    ReaderLayout {
        width,
        rows,
        line_rows,
        link_rows,
    }
}

pub(crate) fn resolve_vault_root(explicit: Option<&Path>) -> Result<PathBuf, NoteeError> {
    if let Some(root) = explicit {
        let canonical = fs::canonicalize(root).map_err(|source| NoteeError::Io {
            path: root.display().to_string(),
            source,
        })?;
        if !canonical.is_dir() {
            return Err(NoteeError::Invalid(format!(
                "vault root is not a directory: {}",
                canonical.display()
            )));
        }
        return Ok(canonical);
    }
    if let Some(env_root) = env::var_os("NOTEE_ROOT") {
        let root = PathBuf::from(env_root);
        return resolve_vault_root(Some(&root));
    }
    let cwd = env::current_dir().map_err(|source| NoteeError::Io {
        path: ".".to_string(),
        source,
    })?;
    for ancestor in cwd.ancestors() {
        if ancestor.join(".notee").exists() {
            return Ok(ancestor.to_path_buf());
        }
    }
    Err(NoteeError::Invalid(format!(
        "not inside a NoteE vault (no .notee marker found from {}); pass --root DIR or set NOTEE_ROOT",
        cwd.display()
    )))
}

fn run_editor(
    terminal: &mut Terminal<CrosstermBackend<io::Stdout>>,
    path: &Path,
) -> io::Result<()> {
    disable_raw_mode()?;
    execute!(terminal.backend_mut(), LeaveAlternateScreen, Show)?;
    let editor = env::var("VISUAL")
        .ok()
        .filter(|value| !value.trim().is_empty())
        .or_else(|| {
            env::var("EDITOR")
                .ok()
                .filter(|value| !value.trim().is_empty())
        })
        .unwrap_or_else(|| "nvim".to_string());
    let status = Command::new("sh")
        .arg("-c")
        .arg("exec $NOTEE_EDITOR \"$1\"")
        .env("NOTEE_EDITOR", &editor)
        .arg("notee-editor")
        .arg(path)
        .status();
    enable_raw_mode()?;
    execute!(terminal.backend_mut(), EnterAlternateScreen)?;
    terminal.clear()?;
    match status {
        Ok(status) if status.success() => Ok(()),
        Ok(status) => Err(io::Error::other(format!("editor exited with {status}"))),
        Err(error) => Err(error),
    }
}

pub fn run(root: Option<&Path>) -> Result<(), NoteeError> {
    let root = resolve_vault_root(root)?;
    let vault = Vault::load(&root)?;
    let mut app = App::new(root, vault);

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

    let loop_result = run_loop(&mut terminal, &mut app);

    let _ = disable_raw_mode();
    let _ = execute!(terminal.backend_mut(), LeaveAlternateScreen, Show);
    let _ = terminal.show_cursor();

    loop_result.map_err(|source| NoteeError::Io {
        path: "tty".to_string(),
        source,
    })
}

fn run_loop(
    terminal: &mut Terminal<CrosstermBackend<io::Stdout>>,
    app: &mut App,
) -> io::Result<()> {
    loop {
        terminal.draw(|frame| app.render(frame))?;
        if app.should_quit {
            break;
        }
        if !event::poll(Duration::from_millis(200))? {
            continue;
        }
        let Event::Key(key) = event::read()? else {
            continue;
        };
        if key.kind != KeyEventKind::Press {
            continue;
        }
        match app.handle_key(key) {
            Action::None => {}
            Action::Quit => break,
            Action::Edit(path) => {
                let result = run_editor(terminal, &path);
                match result {
                    Ok(()) => app.reload_after_edit(),
                    Err(error) => {
                        app.set_status(format!("编辑器失败：{error}"), MessageKind::Error);
                    }
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fit_width_truncates_with_ellipsis() {
        assert_eq!(fit_width("hello", 5), "hello");
        assert_eq!(fit_width("hello world", 6), "hello…");
        assert_eq!(fit_width("中文内容", 5), "中文…");
        assert_eq!(fit_width("hello", 0), "");
    }

    #[test]
    fn preview_skips_directives_and_code() {
        let text = "@property collection=\"学习\"\n\n# 标题\n\n第一行\n\n```rust\ncode\n```\n@py\nprint(1)\n@end\n第二行\n第三行\n";
        assert_eq!(preview_for(text, "标题"), "第一行 · 第二行");
    }

    #[test]
    fn reader_layout_wraps_and_tracks_links_and_lines() {
        let text = "# 标题\n\n这里是 [[目标笔记|显示文本]] 后面还有内容\n下一行\n";
        let occurrences = parse_links(text);
        assert_eq!(occurrences.len(), 1);
        let layout = build_reader_layout(text, 8, &occurrences);
        assert_eq!(layout.line_rows[0], 0);
        assert!(layout.line_rows[1] > layout.line_rows[0]);
        let link_row = layout.link_rows[0];
        assert!(link_row != usize::MAX);
        let link_pieces: Vec<&RowPiece> = layout
            .rows
            .iter()
            .flat_map(|row| row.pieces.iter())
            .filter(|piece| piece.link == Some(0))
            .collect();
        let text_joined: String = link_pieces
            .iter()
            .map(|piece| piece.text.as_str())
            .collect();
        assert_eq!(text_joined, "[[目标笔记|显示文本]]");
        for row in &layout.rows {
            let width: usize = row
                .pieces
                .iter()
                .map(|piece| display_width(&piece.text))
                .sum();
            assert!(width <= 8, "row too wide: {width}");
        }
    }

    #[test]
    fn reader_pending_line_sets_scroll_after_layout() {
        let mut reader = ReaderState::new(
            PathBuf::from("/tmp/x.md"),
            "X".to_string(),
            "# X\n\na\nb\nc\nd\ne\n## Target\nrest\n".to_string(),
        );
        reader.pending_line = Some(8);
        reader.ensure_layout(80);
        let layout = reader.layout.as_ref().unwrap();
        assert_eq!(reader.scroll, layout.line_rows[7].saturating_sub(2));
    }
}
