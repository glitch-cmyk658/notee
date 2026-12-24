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
use notee_core::{
    list_triggers, parse_links, LinkOccurrence, NoteeError, ResolutionStatus, TriggerInfo, Vault,
};
use ratatui::backend::CrosstermBackend;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Clear, Paragraph};
use ratatui::{Frame, Terminal};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use crate::workspace::{self, Registry, WorkspaceEntry};

const CARD_HEIGHT: usize = 3;
const SELECTED_BG: Color = Color::Indexed(236);
const POPUP_BG: Color = Color::Indexed(235);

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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum StyleKind {
    #[default]
    Normal,
    HeadingMarker,
    Heading(u8),
    Fence,
    Code,
    InlineCode,
    QuoteMarker,
    Quote,
    ListMarker,
    TaskTodo,
    TaskDone,
    Directive,
    Keyword,
    StringLit,
    Comment,
    Number,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
struct RowStyle {
    kind: StyleKind,
    bold: bool,
    italic: bool,
    strike: bool,
}

impl RowStyle {
    fn kind(kind: StyleKind) -> Self {
        Self {
            kind,
            ..Self::default()
        }
    }

    fn with_bold(mut self) -> Self {
        self.bold = true;
        self
    }

    fn with_italic(mut self) -> Self {
        self.italic = true;
        self
    }

    fn with_strike(mut self) -> Self {
        self.strike = true;
        self
    }

    fn to_ratatui(self) -> Style {
        let mut style = match self.kind {
            StyleKind::Normal => Style::default(),
            StyleKind::HeadingMarker => Style::default().fg(Color::DarkGray),
            StyleKind::Heading(1) => Style::default().fg(Color::Cyan),
            StyleKind::Heading(2) => Style::default().fg(Color::Yellow),
            StyleKind::Heading(3) => Style::default().fg(Color::Green),
            StyleKind::Heading(4) => Style::default().fg(Color::Blue),
            StyleKind::Heading(5) => Style::default().fg(Color::Magenta),
            StyleKind::Heading(_) => Style::default().fg(Color::DarkGray),
            StyleKind::Fence => Style::default().fg(Color::DarkGray),
            StyleKind::Code => Style::default().fg(Color::Gray),
            StyleKind::InlineCode => Style::default().fg(Color::Green),
            StyleKind::QuoteMarker => Style::default().fg(Color::Cyan),
            StyleKind::Quote => Style::default()
                .fg(Color::Gray)
                .add_modifier(Modifier::ITALIC),
            StyleKind::ListMarker => Style::default().fg(Color::Yellow),
            StyleKind::TaskTodo => Style::default().fg(Color::Yellow),
            StyleKind::TaskDone => Style::default().fg(Color::Green),
            StyleKind::Directive => Style::default().fg(Color::DarkGray),
            StyleKind::Keyword => Style::default()
                .fg(Color::Magenta)
                .add_modifier(Modifier::BOLD),
            StyleKind::StringLit => Style::default().fg(Color::Green),
            StyleKind::Comment => Style::default()
                .fg(Color::DarkGray)
                .add_modifier(Modifier::ITALIC),
            StyleKind::Number => Style::default().fg(Color::Yellow),
        };
        if self.bold {
            style = style.add_modifier(Modifier::BOLD);
        }
        if self.italic {
            style = style.add_modifier(Modifier::ITALIC);
        }
        if self.strike {
            style = style.add_modifier(Modifier::CROSSED_OUT);
        }
        style
    }
}

#[derive(Debug, Clone, Default)]
struct RowPiece {
    text: String,
    link: Option<usize>,
    style: RowStyle,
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
    SwitchWorkspace,
}

#[derive(Debug, Default)]
struct CollectionPicker {
    query: String,
    selected: usize,
}

#[derive(Debug)]
struct TriggerPicker {
    entries: Vec<TriggerInfo>,
    selected: usize,
}

impl TriggerPicker {
    fn new(entries: Vec<TriggerInfo>) -> Self {
        Self {
            entries,
            selected: 0,
        }
    }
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
    collection_picker: Option<CollectionPicker>,
    trigger_picker: Option<TriggerPicker>,
    status: String,
    status_kind: MessageKind,
    body_height: usize,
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
            collection_picker: None,
            trigger_picker: None,
            status: String::new(),
            status_kind: MessageKind::Info,
            body_height: 20,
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
        self.select_tab(next);
    }

    fn select_tab(&mut self, next: usize) {
        if next >= self.tabs.len() {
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

    fn notes_count(&self) -> usize {
        self.vault.notes().len()
    }

    fn collections_count(&self) -> usize {
        self.tabs.len().saturating_sub(1)
    }

    /// Stable key for persistence: the collection name, or `""` for 未收纳.
    fn current_collection_key(&self) -> String {
        self.tabs
            .get(self.tab)
            .and_then(|tab| tab.collection.clone())
            .unwrap_or_default()
    }

    /// Restore the previously active tab. `""` means 未收纳; unknown names fall back.
    fn restore_collection(&mut self, key: Option<&str>) {
        let Some(key) = key else {
            return;
        };
        let target = if key.is_empty() { None } else { Some(key) };
        if let Some(index) = self
            .tabs
            .iter()
            .position(|tab| tab.collection.as_deref() == target)
        {
            self.tab = index;
            self.refresh_visible(None);
        }
    }

    fn collection_matches(&self, query: &str) -> Vec<usize> {
        let query = query.trim().to_lowercase();
        self.tabs
            .iter()
            .enumerate()
            .filter(|(_, tab)| query.is_empty() || tab.name.to_lowercase().contains(&query))
            .map(|(index, _)| index)
            .collect()
    }

    fn handle_collection_picker_key(&mut self, key: KeyEvent) -> Action {
        match key.code {
            KeyCode::Esc => {
                self.collection_picker = None;
            }
            KeyCode::Enter => {
                let Some(picker) = &self.collection_picker else {
                    return Action::None;
                };
                let matches = self.collection_matches(&picker.query);
                let selected = picker.selected;
                if let Some(&tab_index) = matches.get(selected) {
                    self.collection_picker = None;
                    self.reader = None;
                    self.select_tab(tab_index);
                }
            }
            KeyCode::Up => {
                let query = self
                    .collection_picker
                    .as_ref()
                    .map(|picker| picker.query.clone())
                    .unwrap_or_default();
                let len = self.collection_matches(&query).len();
                if let Some(picker) = &mut self.collection_picker {
                    picker.selected = picker.selected.saturating_sub(1).min(len.saturating_sub(1));
                }
            }
            KeyCode::Down => {
                let query = self
                    .collection_picker
                    .as_ref()
                    .map(|picker| picker.query.clone())
                    .unwrap_or_default();
                let len = self.collection_matches(&query).len();
                if let Some(picker) = &mut self.collection_picker {
                    if len > 0 {
                        picker.selected = (picker.selected + 1).min(len - 1);
                    }
                }
            }
            KeyCode::Backspace => {
                if let Some(picker) = &mut self.collection_picker {
                    picker.query.pop();
                    picker.selected = 0;
                }
            }
            KeyCode::Char('u') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                if let Some(picker) = &mut self.collection_picker {
                    picker.query.clear();
                    picker.selected = 0;
                }
            }
            KeyCode::Char(c)
                if !key.modifiers.contains(KeyModifiers::CONTROL)
                    && !key.modifiers.contains(KeyModifiers::ALT) =>
            {
                if let Some(picker) = &mut self.collection_picker {
                    picker.query.push(c);
                    picker.selected = 0;
                }
            }
            _ => {}
        }
        Action::None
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
            return Action::Quit;
        }
        if self.trigger_picker.is_some() {
            return self.handle_trigger_picker_key(key);
        }
        if self.collection_picker.is_some() {
            return self.handle_collection_picker_key(key);
        }
        if self.search_input.is_some() {
            return self.handle_search_key(key);
        }
        if !key.modifiers.contains(KeyModifiers::CONTROL)
            && !key.modifiers.contains(KeyModifiers::ALT)
        {
            match key.code {
                KeyCode::Char('w') => return Action::SwitchWorkspace,
                KeyCode::Char('c') => {
                    self.collection_picker = Some(CollectionPicker::default());
                    self.clear_status();
                    return Action::None;
                }
                KeyCode::Char('t') => {
                    self.open_trigger_picker();
                    return Action::None;
                }
                _ => {}
            }
        }
        if self.reader.is_some() {
            return self.handle_reader_key(key);
        }
        match key.code {
            KeyCode::Char('q') => Action::Quit,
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

    fn open_trigger_picker(&mut self) {
        match list_triggers(&self.root, notee_core::now_ms()) {
            Ok(list) => {
                self.trigger_picker = Some(TriggerPicker::new(list.triggers));
                self.show_trigger_warning(&list.warnings);
            }
            Err(error) => {
                self.set_status(format!("读取触发器失败：{error}"), MessageKind::Error);
            }
        }
    }

    fn refresh_trigger_picker(&mut self) {
        let previous = self
            .trigger_picker
            .as_ref()
            .map(|picker| picker.selected)
            .unwrap_or(0);
        match list_triggers(&self.root, notee_core::now_ms()) {
            Ok(list) => {
                if let Some(picker) = &mut self.trigger_picker {
                    let last = list.triggers.len().saturating_sub(1);
                    picker.selected = previous.min(last);
                    picker.entries = list.triggers;
                }
                self.show_trigger_warning(&list.warnings);
            }
            Err(error) => {
                self.set_status(format!("读取触发器失败：{error}"), MessageKind::Error);
            }
        }
    }

    fn show_trigger_warning(&mut self, warnings: &[String]) {
        if let Some(warning) = warnings.first() {
            self.set_status(format!("触发器警告：{warning}"), MessageKind::Warn);
        } else {
            self.clear_status();
        }
    }

    fn handle_trigger_picker_key(&mut self, key: KeyEvent) -> Action {
        match key.code {
            KeyCode::Esc | KeyCode::Char('q') => {
                self.trigger_picker = None;
                self.clear_status();
                Action::None
            }
            KeyCode::Char('j') | KeyCode::Down => {
                if let Some(picker) = &mut self.trigger_picker {
                    let last = picker.entries.len().saturating_sub(1);
                    picker.selected = (picker.selected + 1).min(last);
                }
                Action::None
            }
            KeyCode::Char('k') | KeyCode::Up => {
                if let Some(picker) = &mut self.trigger_picker {
                    picker.selected = picker.selected.saturating_sub(1);
                }
                Action::None
            }
            KeyCode::Char('g') => {
                if let Some(picker) = &mut self.trigger_picker {
                    picker.selected = 0;
                }
                Action::None
            }
            KeyCode::Char('G') => {
                if let Some(picker) = &mut self.trigger_picker {
                    picker.selected = picker.entries.len().saturating_sub(1);
                }
                Action::None
            }
            KeyCode::Char('r') => {
                self.refresh_trigger_picker();
                Action::None
            }
            KeyCode::Enter => {
                self.open_selected_trigger_note();
                Action::None
            }
            _ => Action::None,
        }
    }

    fn open_selected_trigger_note(&mut self) {
        let Some(info) = self
            .trigger_picker
            .as_ref()
            .and_then(|picker| picker.entries.get(picker.selected))
            .cloned()
        else {
            return;
        };
        let mut target = self.note_by_rel_path(&info.note);
        if target.is_none() {
            // The picker reads the vault fresh; the TUI list may have missed a
            // note created or renamed on disk since it was loaded.
            if let Ok(vault) = Vault::load(&self.root) {
                let selected_path = self.selected_note().map(|note| note.abs_path.clone());
                self.vault = vault;
                self.rebuild_tabs();
                self.refresh_visible(selected_path.as_deref());
                target = self.note_by_rel_path(&info.note);
            }
        }
        self.trigger_picker = None;
        match target {
            Some(note) => {
                self.reader = Some(ReaderState::new(
                    note.abs_path.clone(),
                    note.title.clone(),
                    note.text.clone(),
                ));
                self.clear_status();
            }
            None => {
                self.set_status(format!("笔记不存在：{}", info.note), MessageKind::Error);
            }
        }
    }

    fn note_by_rel_path(&self, rel: &str) -> Option<NoteRecord> {
        self.vault
            .notes()
            .iter()
            .find(|note| note.rel_path.to_string_lossy() == rel)
            .cloned()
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
        let (rows, current) = match &self.reader {
            Some(reader) => (
                reader
                    .layout
                    .as_ref()
                    .map(|layout| layout.rows.len())
                    .unwrap_or(0),
                reader.scroll,
            ),
            None => return,
        };
        let max_scroll = rows.saturating_sub(self.body_height);
        if max_scroll == 0 {
            self.set_status("整篇笔记已全部显示，无需滚动", MessageKind::Info);
            return;
        }
        let current = current.min(max_scroll);
        let next = (current as isize + delta).clamp(0, max_scroll as isize) as usize;
        if next == current {
            let message = if delta > 0 {
                "已到底部"
            } else {
                "已在顶部"
            };
            self.set_status(message, MessageKind::Info);
            return;
        }
        if let Some(reader) = self.reader.as_mut() {
            reader.scroll = next;
        }
        self.clear_status();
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
        if self.collection_picker.is_some() {
            self.render_collection_picker(frame);
        }
        if self.trigger_picker.is_some() {
            self.render_trigger_picker(frame);
        }
    }

    fn render_collection_picker(&self, frame: &mut Frame) {
        let Some(picker) = &self.collection_picker else {
            return;
        };
        let matches = self.collection_matches(&picker.query);
        let area = frame.area();
        let width = area.width.saturating_sub(8).clamp(24, 56).min(area.width);
        let height = (matches.len() as u16 + 3).clamp(4, 16).min(area.height);
        let x = area.x + area.width.saturating_sub(width) / 2;
        let y = area.y + area.height.saturating_sub(height) / 2;
        let popup = Rect::new(x, y, width, height);
        frame.render_widget(Clear, popup);

        let content_height = height.saturating_sub(2).max(2) as usize;
        let max_rows = content_height.saturating_sub(1).max(1);
        let selected = picker.selected.min(matches.len().saturating_sub(1));
        let start = if selected >= max_rows {
            selected + 1 - max_rows
        } else {
            0
        };
        let mut lines: Vec<Line> = Vec::new();
        lines.push(Line::from(Span::styled(
            format!(" / {}▏", picker.query),
            Style::default()
                .fg(Color::Yellow)
                .add_modifier(Modifier::BOLD),
        )));
        if matches.is_empty() {
            lines.push(Line::from(Span::styled(
                "  没有匹配的合集",
                Style::default().fg(Color::DarkGray),
            )));
        }
        for (position, &tab_index) in matches.iter().enumerate().skip(start).take(max_rows) {
            let tab = &self.tabs[tab_index];
            let active = position == selected;
            let prefix = if active { "▶ " } else { "  " };
            let style = if active {
                Style::default()
                    .fg(Color::Cyan)
                    .bg(SELECTED_BG)
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default()
            };
            lines.push(Line::from(Span::styled(
                format!("{prefix}{}", tab.name),
                style,
            )));
        }
        let block = Block::bordered()
            .title(" 合集跳转 · Enter 切换 · Esc 取消 ")
            .style(Style::default().bg(POPUP_BG));
        frame.render_widget(Paragraph::new(lines).block(block), popup);
    }

    fn render_trigger_picker(&self, frame: &mut Frame) {
        let Some(picker) = &self.trigger_picker else {
            return;
        };
        let area = frame.area();
        let width = area.width.saturating_sub(6).clamp(48, 96).min(area.width);
        let height = (picker.entries.len() as u16 + 3)
            .clamp(5, 18)
            .min(area.height);
        let x = area.x + area.width.saturating_sub(width) / 2;
        let y = area.y + area.height.saturating_sub(height) / 2;
        let popup = Rect::new(x, y, width, height);
        frame.render_widget(Clear, popup);

        let inner_width = width.saturating_sub(2) as usize;
        let max_rows = height.saturating_sub(3).max(1) as usize;
        let selected = picker.selected.min(picker.entries.len().saturating_sub(1));
        let start = if selected >= max_rows {
            selected + 1 - max_rows
        } else {
            0
        };
        let mut lines: Vec<Line> = Vec::new();
        if picker.entries.is_empty() {
            lines.push(Line::from(Span::styled(
                "  （暂无 @trigger）",
                Style::default().fg(Color::DarkGray),
            )));
        }
        for (position, info) in picker.entries.iter().enumerate().skip(start).take(max_rows) {
            let active = position == selected;
            let base = if active {
                Style::default().bg(SELECTED_BG)
            } else {
                Style::default()
            };
            let with_bg = |style: Style| if active { style.bg(SELECTED_BG) } else { style };
            let prefix = if active { "▶ " } else { "  " };
            let when = format!(
                "{:<16}",
                fit_width(info.next_run.as_deref().unwrap_or("—"), 16)
            );
            let status = format!("{:<8}", info.status);
            let fixed = 2 + 16 + 2 + 8 + 2;
            let remaining = inner_width.saturating_sub(fixed);
            let expr = format!("[{}]", info.trigger);
            let expr_width = display_width(&expr);
            let (title_max, expr_max) = if remaining > expr_width + 2 {
                (remaining - expr_width - 2, expr_width)
            } else {
                let expr_max = (remaining / 2).min(expr_width);
                (remaining.saturating_sub(expr_max + 2), expr_max)
            };
            let raw_title = if info.title.trim().is_empty() {
                info.note.as_str()
            } else {
                info.title.as_str()
            };
            let title = fit_width(raw_title, title_max);
            let expr_text = fit_width(&expr, expr_max);
            let gap_after_title = title_max.saturating_sub(display_width(&title)) + 2;
            let trailing = inner_width.saturating_sub(
                fixed + display_width(&title) + gap_after_title + display_width(&expr_text),
            );
            let title_style = if active {
                base.fg(Color::Cyan).add_modifier(Modifier::BOLD)
            } else {
                Style::default().add_modifier(Modifier::BOLD)
            };
            let status_style = match info.status.as_str() {
                "armed" => Style::default().fg(Color::Cyan),
                "fired" => Style::default().fg(Color::Green),
                "disabled" => Style::default().fg(Color::Yellow),
                "never" => Style::default().fg(Color::Red),
                _ => Style::default(),
            };
            lines.push(Line::from(vec![
                Span::styled(
                    prefix,
                    if active {
                        base.fg(Color::Cyan)
                    } else {
                        Style::default().fg(Color::DarkGray)
                    },
                ),
                Span::styled(when, with_bg(Style::default().fg(Color::Gray))),
                Span::styled("  ", base),
                Span::styled(status, with_bg(status_style)),
                Span::styled("  ", base),
                Span::styled(title, title_style),
                Span::styled(" ".repeat(gap_after_title), base),
                Span::styled(expr_text, with_bg(Style::default().fg(Color::DarkGray))),
                Span::styled(" ".repeat(trailing), base),
            ]));
        }
        if let Some(info) = picker.entries.get(selected) {
            let mut detail = format!(" 笔记：{}", info.note);
            if let Some(message) = &info.message {
                detail.push_str(" · ");
                detail.push_str(message);
            }
            let style = if info.message.is_some() {
                Style::default().fg(Color::Yellow)
            } else {
                Style::default().fg(Color::DarkGray)
            };
            lines.push(Line::from(Span::styled(
                fit_width(&detail, inner_width),
                style,
            )));
        } else {
            lines.push(Line::from(""));
        }
        let block = Block::bordered()
            .title(" 触发器 · j/k 选择 · Enter 打开 · r 刷新 · Esc 关闭 ")
            .style(Style::default().bg(POPUP_BG));
        frame.render_widget(Paragraph::new(lines).block(block), popup);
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
            let help =
                "←/→ 合集 j/k 选择 Enter 阅读 e 编辑 / 搜索 c 合集跳转 t 触发器 w 工作区 q 退出";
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
                    let style = piece_style(piece, selected);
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
        let help = "j/k 滚动 PgUp/PgDn 翻页 Tab 选链接 Enter 跳转 t 触发器 b 返回 e 编辑 q 列表";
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

fn selected_link_style() -> Style {
    Style::default()
        .bg(Color::Yellow)
        .fg(Color::Black)
        .add_modifier(Modifier::BOLD)
}

fn link_style() -> Style {
    Style::default()
        .fg(Color::Cyan)
        .add_modifier(Modifier::UNDERLINED)
}

fn piece_style(piece: &RowPiece, selected_link: Option<usize>) -> Style {
    if let Some(link_index) = piece.link {
        if selected_link == Some(link_index) {
            selected_link_style()
        } else {
            link_style()
        }
    } else {
        piece.style.to_ratatui()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Fence {
    marker: char,
    len: usize,
    python: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TripleQuote {
    Double,
    Single,
}

impl TripleQuote {
    fn delimiter(self) -> &'static str {
        match self {
            TripleQuote::Double => "\"\"\"",
            TripleQuote::Single => "'''",
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct HighlightState {
    fence: Option<Fence>,
    py_block: bool,
    triple: Option<TripleQuote>,
}

struct ListPrefix {
    marker_start: usize,
    marker_end: usize,
    task: Option<(usize, usize, StyleKind)>,
    content_start: usize,
}

fn starts_with_list_space(text: &str) -> bool {
    matches!(text.chars().next(), Some(' ' | '\t'))
}

fn is_python_info(info: &str) -> bool {
    let token = info
        .split(|c: char| c.is_whitespace() || c == ',' || c == '{')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    token == "py" || token.starts_with("python") || token == "py3" || token == "pycon"
}

fn parse_fence_open(line: &str) -> Option<Fence> {
    let trimmed = line.trim_start();
    let marker = trimmed.chars().next()?;
    if marker != '`' && marker != '~' {
        return None;
    }
    let len = trimmed.chars().take_while(|&c| c == marker).count();
    if len < 3 {
        return None;
    }
    let info = trimmed[len..].trim();
    if marker == '`' && info.contains('`') {
        return None;
    }
    Some(Fence {
        marker,
        len,
        python: is_python_info(info),
    })
}

fn is_fence_close(line: &str, fence: Fence) -> bool {
    let trimmed = line.trim_start();
    let len = trimmed.chars().take_while(|&c| c == fence.marker).count();
    len >= fence.len && trimmed[len..].trim().is_empty()
}

fn parse_heading_prefix(trimmed: &str) -> Option<(u8, usize)> {
    let hashes = trimmed.bytes().take_while(|&b| b == b'#').count();
    if hashes == 0 || hashes > 6 {
        return None;
    }
    let rest = &trimmed[hashes..];
    if rest.chars().next().map(char::is_whitespace).unwrap_or(true) {
        Some((hashes as u8, hashes))
    } else {
        None
    }
}

fn parse_list_prefix(line: &str, indent: usize) -> Option<ListPrefix> {
    let trimmed = &line[indent..];
    let first = trimmed.chars().next()?;
    let unordered = matches!(first, '-' | '*' | '+');
    let marker_len = if unordered {
        let after = &trimmed[1..];
        if !(after.is_empty() || starts_with_list_space(after)) {
            return None;
        }
        1
    } else if first.is_ascii_digit() {
        let digits = trimmed.chars().take_while(|c| c.is_ascii_digit()).count();
        if digits == 0 || digits > 9 {
            return None;
        }
        let rest = &trimmed[digits..];
        let delimiter = rest.chars().next()?;
        if delimiter != '.' && delimiter != ')' {
            return None;
        }
        let after = &rest[1..];
        if !(after.is_empty() || starts_with_list_space(after)) {
            return None;
        }
        digits + 1
    } else {
        return None;
    };
    let marker_start = indent;
    let marker_end = indent + marker_len;
    let bytes = line.as_bytes();
    let mut content_start = marker_end;
    while content_start < line.len() && matches!(bytes[content_start], b' ' | b'\t') {
        content_start += 1;
    }
    let mut task = None;
    if unordered && content_start < line.len() {
        let rest = &line[content_start..];
        if rest.starts_with("[ ]") || rest.starts_with("[x]") || rest.starts_with("[X]") {
            let token_end = content_start + 3;
            let after = &line[token_end..];
            if after.is_empty() || starts_with_list_space(after) {
                let kind = if rest.starts_with("[ ]") {
                    StyleKind::TaskTodo
                } else {
                    StyleKind::TaskDone
                };
                task = Some((content_start, token_end, kind));
                let mut next = token_end;
                while next < line.len() && matches!(bytes[next], b' ' | b'\t') {
                    next += 1;
                }
                content_start = next;
            }
        }
    }
    Some(ListPrefix {
        marker_start,
        marker_end,
        task,
        content_start,
    })
}

fn paint_range(
    chars: &[(usize, char)],
    styles: &mut [RowStyle],
    start: usize,
    end: usize,
    style: RowStyle,
) {
    if start >= end {
        return;
    }
    for ((byte, ch), slot) in chars.iter().zip(styles.iter_mut()) {
        let char_end = byte + ch.len_utf8();
        if char_end <= start {
            continue;
        }
        if *byte >= end {
            break;
        }
        *slot = style;
    }
}

fn highlight_line(line: &str, state: &mut HighlightState) -> Vec<RowStyle> {
    let chars: Vec<(usize, char)> = line.char_indices().collect();
    let mut styles = vec![RowStyle::default(); chars.len()];
    if chars.is_empty() {
        return styles;
    }
    let total = line.len();

    if let Some(fence) = state.fence {
        if is_fence_close(line, fence) {
            paint_range(
                &chars,
                &mut styles,
                0,
                total,
                RowStyle::kind(StyleKind::Fence),
            );
            state.fence = None;
            state.triple = None;
            return styles;
        }
        if fence.python {
            highlight_python_line(line, &chars, &mut styles, &mut state.triple);
        } else {
            paint_range(
                &chars,
                &mut styles,
                0,
                total,
                RowStyle::kind(StyleKind::Code),
            );
        }
        return styles;
    }

    if state.py_block {
        if line.trim() == "@end" {
            paint_range(
                &chars,
                &mut styles,
                0,
                total,
                RowStyle::kind(StyleKind::Directive),
            );
            state.py_block = false;
            state.triple = None;
            return styles;
        }
        highlight_python_line(line, &chars, &mut styles, &mut state.triple);
        return styles;
    }

    let trimmed = line.trim();
    if let Some(fence) = parse_fence_open(line) {
        paint_range(
            &chars,
            &mut styles,
            0,
            total,
            RowStyle::kind(StyleKind::Fence),
        );
        state.fence = Some(fence);
        state.triple = None;
        return styles;
    }
    if trimmed == "@py" {
        paint_range(
            &chars,
            &mut styles,
            0,
            total,
            RowStyle::kind(StyleKind::Directive),
        );
        state.py_block = true;
        state.triple = None;
        return styles;
    }
    if trimmed == "@end" || line.starts_with('@') {
        paint_range(
            &chars,
            &mut styles,
            0,
            total,
            RowStyle::kind(StyleKind::Directive),
        );
        return styles;
    }

    highlight_markdown_line(line, &chars, &mut styles);
    styles
}

fn highlight_markdown_line(line: &str, chars: &[(usize, char)], styles: &mut [RowStyle]) {
    let total = line.len();
    let indent = total - line.trim_start().len();
    let trimmed = &line[indent..];

    if let Some((level, hashes)) = parse_heading_prefix(trimmed) {
        let marker_end = indent + hashes;
        paint_range(
            chars,
            styles,
            indent,
            marker_end,
            RowStyle::kind(StyleKind::HeadingMarker),
        );
        let base = RowStyle::kind(StyleKind::Heading(level)).with_bold();
        paint_range(chars, styles, marker_end, total, base);
        parse_inline(line, marker_end, total, base, chars, styles);
        return;
    }

    if trimmed.starts_with('>') {
        let mut marker_end = indent;
        loop {
            if !line[marker_end..].starts_with('>') {
                break;
            }
            marker_end += 1;
            if starts_with_list_space(&line[marker_end..]) {
                marker_end += 1;
            }
        }
        paint_range(
            chars,
            styles,
            indent,
            marker_end,
            RowStyle::kind(StyleKind::QuoteMarker),
        );
        let base = RowStyle::kind(StyleKind::Quote);
        paint_range(chars, styles, marker_end, total, base);
        parse_inline(line, marker_end, total, base, chars, styles);
        return;
    }

    if let Some(prefix) = parse_list_prefix(line, indent) {
        paint_range(
            chars,
            styles,
            prefix.marker_start,
            prefix.marker_end,
            RowStyle::kind(StyleKind::ListMarker),
        );
        if let Some((start, end, kind)) = prefix.task {
            paint_range(chars, styles, start, end, RowStyle::kind(kind));
        }
        let base = RowStyle::default();
        paint_range(chars, styles, prefix.content_start, total, base);
        parse_inline(line, prefix.content_start, total, base, chars, styles);
        return;
    }

    parse_inline(line, 0, total, RowStyle::default(), chars, styles);
}

fn parse_inline(
    line: &str,
    start: usize,
    end: usize,
    base: RowStyle,
    chars: &[(usize, char)],
    styles: &mut [RowStyle],
) {
    let mut pos = start;
    while pos < end {
        let rest = &line[pos..end];
        let Some(ch) = rest.chars().next() else {
            break;
        };
        if ch == '\\' && pos + 1 < end {
            let next = line[pos + 1..end].chars().next();
            pos += 1 + next.map(char::len_utf8).unwrap_or(0);
            continue;
        }
        if ch == '`' {
            let tick_len = rest.chars().take_while(|&c| c == '`').count();
            let open_end = pos + tick_len;
            let ticks = "`".repeat(tick_len);
            if let Some(rel) = line[open_end..end].find(&ticks) {
                let close_start = open_end + rel;
                let span_end = close_start + tick_len;
                if close_start > open_end {
                    paint_range(
                        chars,
                        styles,
                        pos,
                        span_end,
                        RowStyle::kind(StyleKind::InlineCode),
                    );
                    pos = span_end;
                    continue;
                }
            }
            pos = open_end;
            continue;
        }
        let (delim, style) = if rest.starts_with("***") {
            ("***", base.with_bold().with_italic())
        } else if rest.starts_with("___") {
            ("___", base.with_bold().with_italic())
        } else if rest.starts_with("**") {
            ("**", base.with_bold())
        } else if rest.starts_with("__") {
            ("__", base.with_bold())
        } else if rest.starts_with("~~") {
            ("~~", base.with_strike())
        } else if ch == '*' {
            ("*", base.with_italic())
        } else if ch == '_' {
            ("_", base.with_italic())
        } else {
            ("", base)
        };
        if delim.is_empty() {
            pos += ch.len_utf8();
            continue;
        }
        if let Some(span_end) = match_emphasis(line, pos, end, delim) {
            paint_range(chars, styles, pos, span_end, style);
            pos = span_end;
        } else {
            pos += ch.len_utf8();
        }
    }
}

fn match_emphasis(line: &str, pos: usize, end: usize, delim: &str) -> Option<usize> {
    let delim_len = delim.len();
    let content_start = pos + delim_len;
    if content_start >= end || !line[pos..end].starts_with(delim) {
        return None;
    }
    let first = line[content_start..end].chars().next()?;
    if first.is_whitespace() {
        return None;
    }
    let underscore = delim.starts_with('_');
    if underscore {
        if let Some(prev) = line[..pos].chars().next_back() {
            if prev.is_alphanumeric() {
                return None;
            }
        }
    }
    let mut search = content_start;
    while let Some(rel) = line[search..end].find(delim) {
        let close_start = search + rel;
        if close_start == content_start {
            search = close_start + delim_len;
            continue;
        }
        let before_close = line[content_start..close_start].chars().next_back();
        if before_close.map(char::is_whitespace).unwrap_or(true) {
            search = close_start + delim_len;
            continue;
        }
        let after_close = close_start + delim_len;
        if underscore {
            if let Some(next) = line[after_close..end].chars().next() {
                if next.is_alphanumeric() {
                    search = close_start + delim_len;
                    continue;
                }
            }
        }
        return Some(after_close);
    }
    None
}

fn find_unescaped(haystack: &str, needle: &str) -> Option<usize> {
    let mut from = 0;
    while let Some(rel) = haystack[from..].find(needle) {
        let idx = from + rel;
        let backslashes = haystack[..idx]
            .chars()
            .rev()
            .take_while(|&c| c == '\\')
            .count();
        if backslashes % 2 == 0 {
            return Some(idx);
        }
        from = idx + needle.len();
    }
    None
}

fn is_python_keyword(word: &str) -> bool {
    matches!(
        word,
        "False"
            | "None"
            | "True"
            | "and"
            | "as"
            | "assert"
            | "async"
            | "await"
            | "break"
            | "class"
            | "continue"
            | "def"
            | "del"
            | "elif"
            | "else"
            | "except"
            | "finally"
            | "for"
            | "from"
            | "global"
            | "if"
            | "import"
            | "in"
            | "is"
            | "lambda"
            | "nonlocal"
            | "not"
            | "or"
            | "pass"
            | "raise"
            | "return"
            | "try"
            | "while"
            | "with"
            | "yield"
    )
}

fn is_python_ident_start(ch: char) -> bool {
    ch == '_' || ch.is_alphabetic()
}

fn is_python_ident_continue(ch: char) -> bool {
    ch == '_' || ch.is_alphanumeric()
}

fn highlight_python_line(
    line: &str,
    chars: &[(usize, char)],
    styles: &mut [RowStyle],
    triple: &mut Option<TripleQuote>,
) {
    let len = line.len();
    paint_range(chars, styles, 0, len, RowStyle::kind(StyleKind::Code));
    let mut pos = 0usize;
    while pos < len {
        if let Some(active) = *triple {
            let delim = active.delimiter();
            if let Some(rel) = find_unescaped(&line[pos..], delim) {
                let end = pos + rel + delim.len();
                paint_range(
                    chars,
                    styles,
                    pos,
                    end,
                    RowStyle::kind(StyleKind::StringLit),
                );
                pos = end;
                *triple = None;
                continue;
            }
            paint_range(
                chars,
                styles,
                pos,
                len,
                RowStyle::kind(StyleKind::StringLit),
            );
            return;
        }

        let Some(ch) = line[pos..].chars().next() else {
            break;
        };
        if ch.is_whitespace() {
            pos += ch.len_utf8();
            continue;
        }
        if ch == '#' {
            paint_range(
                chars,
                styles,
                pos,
                len,
                RowStyle::kind(StyleKind::Comment).with_italic(),
            );
            break;
        }
        if line[pos..].starts_with("\"\"\"") || line[pos..].starts_with("'''") {
            let active = if line[pos..].starts_with("\"\"\"") {
                TripleQuote::Double
            } else {
                TripleQuote::Single
            };
            let delim = active.delimiter();
            let after_open = pos + delim.len();
            if let Some(rel) = find_unescaped(&line[after_open..], delim) {
                let end = after_open + rel + delim.len();
                paint_range(
                    chars,
                    styles,
                    pos,
                    end,
                    RowStyle::kind(StyleKind::StringLit),
                );
                pos = end;
            } else {
                paint_range(
                    chars,
                    styles,
                    pos,
                    len,
                    RowStyle::kind(StyleKind::StringLit),
                );
                *triple = Some(active);
                return;
            }
            continue;
        }
        if ch == '"' || ch == '\'' {
            let quote = ch;
            let mut i = pos + 1;
            let mut escaped = false;
            while i < len {
                let Some(c) = line[i..].chars().next() else {
                    break;
                };
                if escaped {
                    escaped = false;
                    i += c.len_utf8();
                    continue;
                }
                if c == '\\' {
                    escaped = true;
                    i += c.len_utf8();
                    continue;
                }
                i += c.len_utf8();
                if c == quote {
                    break;
                }
            }
            paint_range(chars, styles, pos, i, RowStyle::kind(StyleKind::StringLit));
            pos = i;
            continue;
        }
        if ch.is_ascii_digit() {
            let mut i = pos;
            while i < len {
                let Some(c) = line[i..].chars().next() else {
                    break;
                };
                let is_exponent_sign = matches!(c, '+' | '-')
                    && matches!(line[..i].chars().next_back(), Some('e' | 'E'));
                if c.is_ascii_alphanumeric() || c == '_' || c == '.' || is_exponent_sign {
                    i += c.len_utf8();
                } else {
                    break;
                }
            }
            paint_range(chars, styles, pos, i, RowStyle::kind(StyleKind::Number));
            pos = i;
            continue;
        }
        if is_python_ident_start(ch) {
            let start = pos;
            let mut i = pos + ch.len_utf8();
            while i < len {
                let Some(c) = line[i..].chars().next() else {
                    break;
                };
                if is_python_ident_continue(c) {
                    i += c.len_utf8();
                } else {
                    break;
                }
            }
            if is_python_keyword(&line[start..i]) {
                paint_range(
                    chars,
                    styles,
                    start,
                    i,
                    RowStyle::kind(StyleKind::Keyword).with_bold(),
                );
            }
            pos = i;
            continue;
        }
        pos += ch.len_utf8();
    }
}

fn push_styled_char(
    ch: char,
    attrs: (Option<usize>, RowStyle),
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
            .map(|piece| piece.link == attrs.0 && piece.style == attrs.1)
            .unwrap_or(false);
        if same_attrs {
            if let Some(piece) = current.last_mut() {
                piece.text.push(c);
            }
        } else {
            current.push(RowPiece {
                text: c.to_string(),
                link: attrs.0,
                style: attrs.1,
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
    let mut highlight = HighlightState::default();
    for (line_index, line) in lines.iter().enumerate() {
        line_rows[line_index] = rows.len();
        let styles = highlight_line(line, &mut highlight);
        let mut current: Vec<RowPiece> = Vec::new();
        let mut row_width = 0usize;
        let line_occurrences = &by_line[line_index];
        for ((byte_index, ch), style) in line.char_indices().zip(styles) {
            let link_index = line_occurrences
                .iter()
                .find(|(_, occurrence)| {
                    byte_index >= occurrence.start && byte_index < occurrence.end
                })
                .map(|(index, _)| *index);
            push_styled_char(
                ch,
                (link_index, style),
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

fn initial_tui_root(explicit: Option<&Path>) -> Result<Option<PathBuf>, NoteeError> {
    if let Some(root) = explicit {
        return resolve_vault_root(Some(root)).map(Some);
    }
    if env::var_os("NOTEE_ROOT").is_some() {
        return resolve_vault_root(None).map(Some);
    }
    let cwd = env::current_dir().map_err(|source| NoteeError::Io {
        path: ".".to_string(),
        source,
    })?;
    for ancestor in cwd.ancestors() {
        if ancestor.join(".notee").exists() {
            return Ok(Some(
                fs::canonicalize(ancestor).unwrap_or_else(|_| ancestor.to_path_buf()),
            ));
        }
    }
    Ok(None)
}

fn message_style(kind: MessageKind) -> Style {
    match kind {
        MessageKind::Info => Style::default().fg(Color::Gray),
        MessageKind::Warn => Style::default().fg(Color::Yellow),
        MessageKind::Error => Style::default().fg(Color::Red),
    }
}

enum PickerAction {
    None,
    Quit,
    Back,
    Open(usize),
    Add(String),
    Remove(usize),
    Rescan,
}

struct PickerState {
    entries: Vec<WorkspaceEntry>,
    filtered: Vec<usize>,
    selected: usize,
    scroll: usize,
    filter: String,
    filter_input: Option<String>,
    add_input: Option<String>,
    from_vault: bool,
    status: String,
    status_kind: MessageKind,
    body_height: usize,
}

impl PickerState {
    fn new(entries: Vec<WorkspaceEntry>, from_vault: bool) -> Self {
        let mut picker = Self {
            entries,
            filtered: Vec::new(),
            selected: 0,
            scroll: 0,
            filter: String::new(),
            filter_input: None,
            add_input: None,
            from_vault,
            status: String::new(),
            status_kind: MessageKind::Info,
            body_height: 20,
        };
        picker.refresh_filter();
        picker
    }

    fn refresh_filter(&mut self) {
        let query = self.filter.trim().to_lowercase();
        self.filtered = self
            .entries
            .iter()
            .enumerate()
            .filter(|(_, entry)| {
                if query.is_empty() {
                    return true;
                }
                shorten_home(&entry.path).to_lowercase().contains(&query)
                    || entry.path.to_string_lossy().to_lowercase().contains(&query)
            })
            .map(|(index, _)| index)
            .collect();
        if self.filtered.is_empty() {
            self.selected = 0;
        } else if self.selected >= self.filtered.len() {
            self.selected = self.filtered.len() - 1;
        }
    }

    fn replace_entries(&mut self, entries: Vec<WorkspaceEntry>, select: Option<&Path>) {
        self.entries = entries;
        self.filter.clear();
        self.filter_input = None;
        self.selected = 0;
        self.scroll = 0;
        self.refresh_filter();
        if let Some(path) = select {
            if let Some(position) = self
                .filtered
                .iter()
                .position(|&index| self.entries[index].path == path)
            {
                self.selected = position;
            }
        }
    }

    fn set_status(&mut self, message: impl Into<String>, kind: MessageKind) {
        self.status = message.into();
        self.status_kind = kind;
    }

    fn clear_status(&mut self) {
        self.status.clear();
        self.status_kind = MessageKind::Info;
    }

    fn selected_entry_index(&self) -> Option<usize> {
        self.filtered.get(self.selected).copied()
    }

    fn move_selection(&mut self, delta: isize) {
        if self.filtered.is_empty() {
            return;
        }
        let max = self.filtered.len() as isize - 1;
        self.selected = (self.selected as isize + delta).clamp(0, max) as usize;
        self.clear_status();
    }

    fn handle_key(&mut self, key: KeyEvent) -> PickerAction {
        if key.modifiers.contains(KeyModifiers::CONTROL) && matches!(key.code, KeyCode::Char('c')) {
            return PickerAction::Quit;
        }
        if self.add_input.is_some() {
            return self.handle_add_key(key);
        }
        if self.filter_input.is_some() {
            return self.handle_filter_key(key);
        }
        match key.code {
            KeyCode::Char('q') => {
                if self.from_vault {
                    PickerAction::Back
                } else {
                    PickerAction::Quit
                }
            }
            KeyCode::Esc => {
                if !self.filter.is_empty() {
                    self.filter.clear();
                    self.selected = 0;
                    self.refresh_filter();
                    PickerAction::None
                } else if self.from_vault {
                    PickerAction::Back
                } else {
                    PickerAction::None
                }
            }
            KeyCode::Char('j') | KeyCode::Down => {
                self.move_selection(1);
                PickerAction::None
            }
            KeyCode::Char('k') | KeyCode::Up => {
                self.move_selection(-1);
                PickerAction::None
            }
            KeyCode::Char('g') => {
                self.selected = 0;
                self.clear_status();
                PickerAction::None
            }
            KeyCode::Char('G') => {
                self.selected = self.filtered.len().saturating_sub(1);
                self.clear_status();
                PickerAction::None
            }
            KeyCode::Enter => match self.selected_entry_index() {
                Some(index) => PickerAction::Open(index),
                None => PickerAction::None,
            },
            KeyCode::Char('/') => {
                self.filter_input = Some(self.filter.clone());
                self.clear_status();
                PickerAction::None
            }
            KeyCode::Char('a') => {
                self.add_input = Some(String::new());
                self.clear_status();
                PickerAction::None
            }
            KeyCode::Char('d') => match self.selected_entry_index() {
                Some(index) => PickerAction::Remove(index),
                None => PickerAction::None,
            },
            KeyCode::Char('r') => PickerAction::Rescan,
            _ => PickerAction::None,
        }
    }

    fn handle_filter_key(&mut self, key: KeyEvent) -> PickerAction {
        let mut input = self.filter_input.clone().unwrap_or_default();
        match key.code {
            KeyCode::Enter => {
                self.filter_input = None;
                return PickerAction::None;
            }
            KeyCode::Esc => {
                self.filter_input = None;
                self.filter.clear();
                self.selected = 0;
                self.refresh_filter();
                return PickerAction::None;
            }
            KeyCode::Down => {
                self.move_selection(1);
                return PickerAction::None;
            }
            KeyCode::Up => {
                self.move_selection(-1);
                return PickerAction::None;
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
            _ => return PickerAction::None,
        }
        self.filter = input.clone();
        self.filter_input = Some(input);
        self.selected = 0;
        self.refresh_filter();
        PickerAction::None
    }

    fn handle_add_key(&mut self, key: KeyEvent) -> PickerAction {
        let mut input = self.add_input.clone().unwrap_or_default();
        match key.code {
            KeyCode::Enter => {
                self.add_input = None;
                return PickerAction::Add(input);
            }
            KeyCode::Esc => {
                self.add_input = None;
                return PickerAction::None;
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
            _ => return PickerAction::None,
        }
        self.add_input = Some(input);
        PickerAction::None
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
        let width = body_area.width.max(1) as usize;
        self.body_height = body_area.height.max(1) as usize;

        let count = self.entries.len();
        let header_right = format!("{count} 个工作区 ");
        let left_width = 1 + display_width("NoteE · 工作区");
        let gap =
            (header_area.width as usize).saturating_sub(left_width + display_width(&header_right));
        let header = Line::from(vec![
            Span::raw(" "),
            Span::styled(
                "NoteE · 工作区",
                Style::default()
                    .fg(Color::Cyan)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::raw(" ".repeat(gap)),
            Span::styled(header_right, Style::default().fg(Color::DarkGray)),
        ]);
        frame.render_widget(Paragraph::new(header), header_area);

        let item_height = 2usize;
        let visible_count = (self.body_height / item_height).max(1);
        if !self.filtered.is_empty() {
            if self.selected < self.scroll {
                self.scroll = self.selected;
            }
            if self.selected >= self.scroll + visible_count {
                self.scroll = self.selected + 1 - visible_count;
            }
            let max_scroll = self.filtered.len().saturating_sub(1);
            if self.scroll > max_scroll {
                self.scroll = max_scroll;
            }
        } else {
            self.scroll = 0;
        }

        let mut lines: Vec<Line> = Vec::new();
        if self.entries.is_empty() {
            lines.push(Line::from(""));
            lines.push(Line::from(Span::styled(
                "  还没有登记工作区",
                Style::default().fg(Color::DarkGray),
            )));
            lines.push(Line::from(Span::styled(
                "  按 a 添加库路径，按 r 扫描 home 里的 .notee 库",
                Style::default().fg(Color::DarkGray),
            )));
        } else if self.filtered.is_empty() {
            lines.push(Line::from(""));
            lines.push(Line::from(Span::styled(
                format!("  没有匹配 “{}” 的工作区", self.filter),
                Style::default().fg(Color::DarkGray),
            )));
        } else {
            let now = now_ms();
            for (offset, &entry_index) in self
                .filtered
                .iter()
                .skip(self.scroll)
                .take(visible_count)
                .enumerate()
            {
                let absolute = self.scroll + offset;
                let selected = absolute == self.selected;
                let entry = &self.entries[entry_index];
                let bg = if selected {
                    Style::default().bg(SELECTED_BG)
                } else {
                    Style::default()
                };
                let path_text = shorten_home(&entry.path);
                let meta = match (entry.notes, entry.collections) {
                    (Some(notes), Some(collections)) => format!("{notes} 篇 · {collections} 合集"),
                    _ => "未统计".to_string(),
                };
                let prefix = if selected { "▶ " } else { "  " };
                let path_avail = width.saturating_sub(2 + display_width(&meta) + 1);
                let title = fit_width(&path_text, path_avail);
                let gap = width.saturating_sub(2 + display_width(&title) + display_width(&meta));
                let title_style = if !entry.valid {
                    bg.fg(if selected {
                        Color::Red
                    } else {
                        Color::DarkGray
                    })
                } else if selected {
                    bg.fg(Color::Cyan).add_modifier(Modifier::BOLD)
                } else {
                    Style::default().add_modifier(Modifier::BOLD)
                };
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
                let detail = if !entry.valid {
                    "  目录不存在或已移动".to_string()
                } else {
                    let opened = if entry.last_opened_ms == 0 {
                        "还没打开过".to_string()
                    } else {
                        let age = format_age(entry.last_opened_ms as u128, now);
                        if age == "刚刚" {
                            "上次打开 刚刚".to_string()
                        } else {
                            format!("上次打开 {age} 前")
                        }
                    };
                    match entry.last_collection.as_deref() {
                        Some("") => format!("  {opened} · 未收纳"),
                        Some(name) if !name.is_empty() => format!("  {opened} · 合集 {name}"),
                        _ => format!("  {opened}"),
                    }
                };
                let detail_style = if !entry.valid {
                    bg.fg(Color::Red)
                } else if selected {
                    bg.fg(Color::Gray)
                } else {
                    Style::default().fg(Color::DarkGray)
                };
                lines.push(Line::from(Span::styled(
                    fit_width(&detail, width),
                    detail_style,
                )));
            }
        }
        frame.render_widget(Paragraph::new(lines), body_area);

        let (status_text, status_style) = if !self.status.is_empty() {
            (self.status.clone(), message_style(self.status_kind))
        } else {
            (
                format!(" NoteE · 工作区 · {count} 个"),
                Style::default().fg(Color::DarkGray),
            )
        };
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(
                fit_width(&status_text, width),
                status_style,
            ))),
            status_area,
        );

        if let Some(input) = &self.add_input {
            let text = fit_width(
                &format!(" 添加库路径（支持 ~，需含 .notee）：{input}▏"),
                width,
            );
            frame.render_widget(
                Paragraph::new(Line::from(Span::styled(
                    text,
                    Style::default()
                        .fg(Color::Yellow)
                        .add_modifier(Modifier::BOLD),
                ))),
                footer_area,
            );
        } else if let Some(input) = &self.filter_input {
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
            let mut help = String::from("j/k 选择  Enter 打开  / 筛选  a 添加  d 移除  r 扫描");
            if self.from_vault {
                help.push_str("  Esc 返回");
            } else {
                help.push_str("  q 退出");
            }
            frame.render_widget(
                Paragraph::new(Line::from(Span::styled(
                    fit_width(&format!(" {help}"), width),
                    Style::default().fg(Color::DarkGray),
                ))),
                footer_area,
            );
        }
    }
}

#[derive(Clone, Copy)]
enum Active {
    Vault,
    Picker,
}

struct Session {
    registry: Registry,
    vault: Option<App>,
    picker: Option<PickerState>,
    active: Active,
}

impl Session {
    fn new(mut registry: Registry, initial_root: Option<PathBuf>) -> Result<Self, NoteeError> {
        if let Some(root) = initial_root {
            registry.add_workspace(&root);
            let vault = Vault::load(&root)?;
            let last = registry.last_collection(&root);
            let mut app = App::new(root.clone(), vault);
            app.restore_collection(last.as_deref());
            registry.touch_open(
                &root,
                app.notes_count(),
                app.collections_count(),
                &app.current_collection_key(),
            );
            if let Err(error) = registry.save() {
                app.set_status(format!("保存工作区状态失败：{error}"), MessageKind::Warn);
            }
            Ok(Self {
                registry,
                vault: Some(app),
                picker: None,
                active: Active::Vault,
            })
        } else {
            let mut initial_status: Option<(String, MessageKind)> = None;
            if !registry.config_existed {
                match registry.scan_home() {
                    Ok(report) => {
                        if report.found > 0 {
                            let added = if report.added > 0 {
                                format!("，新增 {} 个", report.added)
                            } else {
                                String::new()
                            };
                            initial_status = Some((
                                format!(
                                    "首次启动：在 home 找到 {} 个 NoteE 库{added}",
                                    report.found
                                ),
                                MessageKind::Info,
                            ));
                        } else {
                            initial_status = Some((
                                "首次启动：没在 home 找到 NoteE 库，按 a 添加路径".to_string(),
                                MessageKind::Info,
                            ));
                        }
                    }
                    Err(error) => {
                        initial_status =
                            Some((format!("扫描 home 失败：{error}"), MessageKind::Warn));
                    }
                }
            }
            registry.fill_missing_metadata();
            if let Err(error) = registry.save() {
                initial_status = Some((format!("保存工作区状态失败：{error}"), MessageKind::Warn));
            }
            let mut picker = PickerState::new(registry.entries(), false);
            if let Some((message, kind)) = initial_status {
                picker.set_status(message, kind);
            }
            Ok(Self {
                registry,
                vault: None,
                picker: Some(picker),
                active: Active::Picker,
            })
        }
    }

    fn render(&mut self, frame: &mut Frame) {
        match self.active {
            Active::Vault => {
                if let Some(app) = self.vault.as_mut() {
                    app.render(frame);
                }
            }
            Active::Picker => {
                if let Some(picker) = self.picker.as_mut() {
                    picker.render(frame);
                }
            }
        }
    }

    fn set_status(&mut self, message: impl Into<String>, kind: MessageKind) {
        let message = message.into();
        match self.active {
            Active::Vault => {
                if let Some(app) = self.vault.as_mut() {
                    app.set_status(message, kind);
                }
            }
            Active::Picker => {
                if let Some(picker) = self.picker.as_mut() {
                    picker.set_status(message, kind);
                }
            }
        }
    }

    fn sync_current_vault_state(&mut self) {
        let Some(app) = &self.vault else {
            return;
        };
        let root = app.root.clone();
        let notes = app.notes_count();
        let collections = app.collections_count();
        let key = app.current_collection_key();
        self.registry
            .record_progress(&root, notes, collections, &key);
    }

    fn open_picker_from_vault(&mut self) {
        if self.vault.is_none() {
            return;
        }
        self.sync_current_vault_state();
        let save_error = self.registry.save().err();
        self.picker = Some(PickerState::new(self.registry.entries(), true));
        self.active = Active::Picker;
        if let Some(error) = save_error {
            if let Some(picker) = self.picker.as_mut() {
                picker.set_status(format!("保存工作区状态失败：{error}"), MessageKind::Warn);
            }
        }
    }

    fn picker_back(&mut self) {
        if self.vault.is_some() {
            self.picker = None;
            self.active = Active::Vault;
        }
    }

    fn picker_reload(&mut self, select: Option<&Path>) {
        let entries = self.registry.entries();
        if let Some(picker) = self.picker.as_mut() {
            picker.replace_entries(entries, select);
        }
    }

    fn picker_open(&mut self, entry_index: usize) -> Result<(), NoteeError> {
        let Some(entry) = self
            .picker
            .as_ref()
            .and_then(|picker| picker.entries.get(entry_index))
            .cloned()
        else {
            return Ok(());
        };
        if !entry.valid {
            return Err(NoteeError::Invalid(format!(
                "工作区目录不存在：{}",
                entry.path.display()
            )));
        }
        self.open_workspace(entry.path)
    }

    fn open_workspace(&mut self, root: PathBuf) -> Result<(), NoteeError> {
        if self
            .vault
            .as_ref()
            .map(|app| app.root == root)
            .unwrap_or(false)
        {
            self.picker = None;
            self.active = Active::Vault;
            return Ok(());
        }
        let vault = Vault::load(&root)?;
        let last = self.registry.last_collection(&root);
        let mut app = App::new(root.clone(), vault);
        app.restore_collection(last.as_deref());
        self.registry.add_workspace(&root);
        self.registry.touch_open(
            &root,
            app.notes_count(),
            app.collections_count(),
            &app.current_collection_key(),
        );
        self.vault = Some(app);
        self.picker = None;
        self.active = Active::Vault;
        if let Err(error) = self.registry.save() {
            self.set_status(format!("保存工作区状态失败：{error}"), MessageKind::Warn);
        }
        Ok(())
    }

    fn picker_add(&mut self, raw: String) {
        let cwd = match env::current_dir() {
            Ok(cwd) => cwd,
            Err(error) => {
                self.set_status(format!("读取当前目录失败：{error}"), MessageKind::Error);
                return;
            }
        };
        let home = match workspace::home_dir() {
            Ok(home) => home,
            Err(error) => {
                self.set_status(error.to_string(), MessageKind::Error);
                return;
            }
        };
        let path = match workspace::resolve_add_path(&raw, &home, &cwd) {
            Ok(path) => path,
            Err(error) => {
                self.set_status(format!("添加失败：{error}"), MessageKind::Error);
                return;
            }
        };
        let added = self.registry.add_workspace(&path);
        if let Some((notes, collections)) = workspace::vault_meta(&path) {
            self.registry.update_meta(&path, notes, collections);
        }
        let save_error = self.registry.save().err();
        let displayed = shorten_home(&path);
        self.picker_reload(Some(&path));
        let message = if added {
            format!("已添加工作区：{displayed}")
        } else {
            format!("该工作区已登记：{displayed}")
        };
        self.set_status(message, MessageKind::Info);
        if let Some(error) = save_error {
            self.set_status(format!("保存工作区状态失败：{error}"), MessageKind::Warn);
        }
    }

    fn picker_remove(&mut self, entry_index: usize) {
        let Some(entry) = self
            .picker
            .as_ref()
            .and_then(|picker| picker.entries.get(entry_index))
            .cloned()
        else {
            return;
        };
        self.registry.remove_workspace(&entry.path);
        let save_error = self.registry.save().err();
        self.picker_reload(None);
        self.set_status(
            format!("已移除登记（文件未删除）：{}", shorten_home(&entry.path)),
            MessageKind::Info,
        );
        if let Some(error) = save_error {
            self.set_status(format!("保存工作区状态失败：{error}"), MessageKind::Warn);
        }
    }

    fn picker_rescan(&mut self) {
        match self.registry.scan_home() {
            Ok(report) => {
                self.registry.fill_missing_metadata();
                let save_error = self.registry.save().err();
                self.picker_reload(None);
                self.set_status(
                    format!(
                        "扫描完成：发现 {} 个库，新增 {} 个",
                        report.found, report.added
                    ),
                    MessageKind::Info,
                );
                if let Some(error) = save_error {
                    self.set_status(format!("保存工作区状态失败：{error}"), MessageKind::Warn);
                }
            }
            Err(error) => self.set_status(format!("扫描失败：{error}"), MessageKind::Error),
        }
    }

    fn finish(&mut self) {
        self.sync_current_vault_state();
    }
}

pub fn run(root: Option<&Path>) -> Result<(), NoteeError> {
    let initial_root = initial_tui_root(root)?;
    let registry = Registry::load_default()?;
    let mut session = Session::new(registry, initial_root)?;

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

    let loop_result = run_loop(&mut terminal, &mut session);
    session.finish();
    let save_result = session.registry.save();

    let _ = disable_raw_mode();
    let _ = execute!(terminal.backend_mut(), LeaveAlternateScreen, Show);
    let _ = terminal.show_cursor();

    loop_result.map_err(|source| NoteeError::Io {
        path: "tty".to_string(),
        source,
    })?;
    save_result
}

fn run_loop(
    terminal: &mut Terminal<CrosstermBackend<io::Stdout>>,
    session: &mut Session,
) -> io::Result<()> {
    loop {
        terminal.draw(|frame| session.render(frame))?;
        if !event::poll(Duration::from_millis(200))? {
            continue;
        }
        let Event::Key(key) = event::read()? else {
            continue;
        };
        if key.kind != KeyEventKind::Press {
            continue;
        }
        match session.active {
            Active::Vault => {
                let action = match session.vault.as_mut() {
                    Some(app) => app.handle_key(key),
                    None => continue,
                };
                match action {
                    Action::None => {}
                    Action::Quit => break,
                    Action::Edit(path) => {
                        let result = run_editor(terminal, &path);
                        if let Some(app) = session.vault.as_mut() {
                            match result {
                                Ok(()) => app.reload_after_edit(),
                                Err(error) => {
                                    app.set_status(
                                        format!("编辑器失败：{error}"),
                                        MessageKind::Error,
                                    );
                                }
                            }
                        }
                    }
                    Action::SwitchWorkspace => session.open_picker_from_vault(),
                }
            }
            Active::Picker => {
                let action = match session.picker.as_mut() {
                    Some(picker) => picker.handle_key(key),
                    None => continue,
                };
                match action {
                    PickerAction::None => {}
                    PickerAction::Quit => break,
                    PickerAction::Back => session.picker_back(),
                    PickerAction::Open(index) => {
                        if let Err(error) = session.picker_open(index) {
                            session.set_status(format!("打开失败：{error}"), MessageKind::Error);
                        }
                    }
                    PickerAction::Add(raw) => session.picker_add(raw),
                    PickerAction::Remove(index) => session.picker_remove(index),
                    PickerAction::Rescan => session.picker_rescan(),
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

    fn assert_style_all(line: &str, styles: &[RowStyle], needle: &str, expected: RowStyle) {
        let byte_start = line
            .find(needle)
            .unwrap_or_else(|| panic!("missing {needle:?} in {line:?}"));
        let char_start = line[..byte_start].chars().count();
        let char_len = needle.chars().count();
        let slice = styles
            .get(char_start..char_start + char_len)
            .unwrap_or_else(|| panic!("style range out of bounds for {needle:?}"));
        for style in slice {
            assert_eq!(*style, expected, "needle {needle:?} in {line:?}");
        }
    }

    #[test]
    fn heading_markers_and_levels_are_styled() {
        let mut state = HighlightState::default();
        let line = "## 标题 text";
        let styles = highlight_line(line, &mut state);
        assert_eq!(styles.len(), line.chars().count());
        assert_eq!(styles[0].kind, StyleKind::HeadingMarker);
        assert_eq!(styles[1].kind, StyleKind::HeadingMarker);
        assert_eq!(styles[2].kind, StyleKind::Heading(2));
        assert!(styles[2].bold);
        assert_style_all(
            line,
            &styles,
            "标题 text",
            RowStyle::kind(StyleKind::Heading(2)).with_bold(),
        );

        let mut state = HighlightState::default();
        let styles = highlight_line("#tag", &mut state);
        assert!(styles.iter().all(|style| style.kind == StyleKind::Normal));

        let mut state = HighlightState::default();
        let h1 = highlight_line("   # One", &mut state)
            .last()
            .copied()
            .unwrap();
        let h3 = highlight_line("### Three", &mut state)
            .last()
            .copied()
            .unwrap();
        let h6 = highlight_line("###### Six", &mut state)
            .last()
            .copied()
            .unwrap();
        assert_eq!(h1.kind, StyleKind::Heading(1));
        assert_eq!(h3.kind, StyleKind::Heading(3));
        assert_eq!(h6.kind, StyleKind::Heading(6));
        assert_ne!(h1.to_ratatui(), h3.to_ratatui());
        assert_ne!(h3.to_ratatui(), h6.to_ratatui());
    }

    #[test]
    fn fenced_code_blocks_highlight_python_and_preserve_state() {
        let mut state = HighlightState::default();
        let fence_line = "```python";
        let styles = highlight_line(fence_line, &mut state);
        assert!(styles.iter().all(|style| style.kind == StyleKind::Fence));
        let fence = state.fence.unwrap();
        assert!(fence.python);
        assert_eq!(fence.marker, '`');

        let code_line = "def greet(name): return \"hi\"  # note";
        let styles = highlight_line(code_line, &mut state);
        assert_style_all(
            code_line,
            &styles,
            "def",
            RowStyle::kind(StyleKind::Keyword).with_bold(),
        );
        assert_style_all(code_line, &styles, "greet", RowStyle::kind(StyleKind::Code));
        assert_style_all(
            code_line,
            &styles,
            "\"hi\"",
            RowStyle::kind(StyleKind::StringLit),
        );
        assert_style_all(
            code_line,
            &styles,
            "# note",
            RowStyle::kind(StyleKind::Comment).with_italic(),
        );

        let number_line = "x = 42 + 1.5";
        let styles = highlight_line(number_line, &mut state);
        assert_style_all(
            number_line,
            &styles,
            "42",
            RowStyle::kind(StyleKind::Number),
        );
        assert_style_all(
            number_line,
            &styles,
            "1.5",
            RowStyle::kind(StyleKind::Number),
        );

        let closing = "```";
        let styles = highlight_line(closing, &mut state);
        assert!(styles.iter().all(|style| style.kind == StyleKind::Fence));
        assert!(state.fence.is_none());

        let mut state = HighlightState::default();
        let styles = highlight_line("```rust", &mut state);
        assert!(styles.iter().all(|style| style.kind == StyleKind::Fence));
        assert!(!state.fence.unwrap().python);
        let rust_line = "fn main() {}";
        let styles = highlight_line(rust_line, &mut state);
        assert!(styles.iter().all(|style| style.kind == StyleKind::Code));
        highlight_line("```", &mut state);
        assert!(state.fence.is_none());
    }

    #[test]
    fn python_multiline_triple_quoted_strings_span_lines() {
        let mut state = HighlightState::default();
        highlight_line("```python", &mut state);

        let line = "text = \"\"\"hello";
        let styles = highlight_line(line, &mut state);
        assert_style_all(
            line,
            &styles,
            "\"\"\"hello",
            RowStyle::kind(StyleKind::StringLit),
        );
        assert_eq!(state.triple, Some(TripleQuote::Double));

        let line = "world\"\"\" + 1";
        let styles = highlight_line(line, &mut state);
        assert_style_all(
            line,
            &styles,
            "world\"\"\"",
            RowStyle::kind(StyleKind::StringLit),
        );
        assert_style_all(line, &styles, "1", RowStyle::kind(StyleKind::Number));
        assert_eq!(state.triple, None);

        let styles = highlight_line("```", &mut state);
        assert!(styles.iter().all(|style| style.kind == StyleKind::Fence));
        assert!(state.fence.is_none());
    }

    #[test]
    fn at_py_blocks_highlight_python_directives() {
        let mut state = HighlightState::default();
        let styles = highlight_line("@py", &mut state);
        assert!(styles
            .iter()
            .all(|style| style.kind == StyleKind::Directive));
        assert!(state.py_block);

        let line = "if x == 1:  # comment";
        let styles = highlight_line(line, &mut state);
        assert_style_all(
            line,
            &styles,
            "if",
            RowStyle::kind(StyleKind::Keyword).with_bold(),
        );
        assert_style_all(line, &styles, "1", RowStyle::kind(StyleKind::Number));
        assert_style_all(
            line,
            &styles,
            "# comment",
            RowStyle::kind(StyleKind::Comment).with_italic(),
        );

        let line = "    print(\"ok\")";
        let styles = highlight_line(line, &mut state);
        assert_style_all(
            line,
            &styles,
            "\"ok\"",
            RowStyle::kind(StyleKind::StringLit),
        );

        let styles = highlight_line("@end", &mut state);
        assert!(styles
            .iter()
            .all(|style| style.kind == StyleKind::Directive));
        assert!(!state.py_block);

        let line = "@property collection=\"学习\"";
        let styles = highlight_line(line, &mut state);
        assert!(styles
            .iter()
            .all(|style| style.kind == StyleKind::Directive));
    }

    #[test]
    fn inline_markdown_styles_code_emphasis_and_strike() {
        let mut state = HighlightState::default();
        let line = "a `code` **bold** *ital* _em_ ~~del~~ ***both*** snake_case_name";
        let styles = highlight_line(line, &mut state);
        assert_style_all(
            line,
            &styles,
            "`code`",
            RowStyle::kind(StyleKind::InlineCode),
        );
        assert_style_all(line, &styles, "**bold**", RowStyle::default().with_bold());
        assert_style_all(line, &styles, "*ital*", RowStyle::default().with_italic());
        assert_style_all(line, &styles, "_em_", RowStyle::default().with_italic());
        assert_style_all(line, &styles, "~~del~~", RowStyle::default().with_strike());
        assert_style_all(
            line,
            &styles,
            "***both***",
            RowStyle::default().with_bold().with_italic(),
        );
        assert_style_all(line, &styles, "snake_case_name", RowStyle::default());
    }

    #[test]
    fn blockquotes_lists_and_tasks_are_styled() {
        let mut state = HighlightState::default();
        let quote = "> quote *em*";
        let styles = highlight_line(quote, &mut state);
        assert_style_all(quote, &styles, "> ", RowStyle::kind(StyleKind::QuoteMarker));
        assert_style_all(quote, &styles, "quote", RowStyle::kind(StyleKind::Quote));
        assert_style_all(
            quote,
            &styles,
            "*em*",
            RowStyle::kind(StyleKind::Quote).with_italic(),
        );

        let bullet = "- item";
        let styles = highlight_line(bullet, &mut state);
        assert_style_all(bullet, &styles, "-", RowStyle::kind(StyleKind::ListMarker));
        assert_style_all(bullet, &styles, "item", RowStyle::default());

        let ordered = "12. done";
        let styles = highlight_line(ordered, &mut state);
        assert_style_all(
            ordered,
            &styles,
            "12.",
            RowStyle::kind(StyleKind::ListMarker),
        );
        assert_style_all(ordered, &styles, "done", RowStyle::default());

        let todo = "  - [ ] task";
        let styles = highlight_line(todo, &mut state);
        assert_style_all(todo, &styles, "-", RowStyle::kind(StyleKind::ListMarker));
        assert_style_all(todo, &styles, "[ ]", RowStyle::kind(StyleKind::TaskTodo));
        assert_style_all(todo, &styles, "task", RowStyle::default());

        let done = "- [x] finished";
        let styles = highlight_line(done, &mut state);
        assert_style_all(done, &styles, "[x]", RowStyle::kind(StyleKind::TaskDone));
        assert_style_all(done, &styles, "finished", RowStyle::default());
    }

    #[test]
    fn reader_layout_keeps_wrapping_and_link_rows_with_highlighting() {
        let text = concat!(
            "# 标题 [[目标]]\n",
            "> 引用 **粗体** 与 `代码`\n",
            "```python\n",
            "def 函数(名字):\n",
            "    return \"你好\"  # 注释\n",
            "```\n",
            "- [x] [[链接|显示]]\n",
        );
        let occurrences = parse_links(text);
        assert_eq!(occurrences.len(), 2);
        let layout = build_reader_layout(text, 7, &occurrences);
        for row in &layout.rows {
            let width: usize = row
                .pieces
                .iter()
                .map(|piece| display_width(&piece.text))
                .sum();
            assert!(width <= 7, "row too wide: {width}");
        }
        assert!(layout.line_rows.windows(2).all(|pair| pair[0] <= pair[1]));
        for (index, expected) in ["[[目标]]", "[[链接|显示]]"].iter().enumerate() {
            let link_row = layout.link_rows[index];
            assert!(link_row != usize::MAX);
            assert!(layout.rows[link_row]
                .pieces
                .iter()
                .any(|piece| piece.link == Some(index)));
            let joined: String = layout
                .rows
                .iter()
                .flat_map(|row| row.pieces.iter())
                .filter(|piece| piece.link == Some(index))
                .map(|piece| piece.text.as_str())
                .collect();
            assert_eq!(&joined, expected);
        }
        let heading_piece = layout.rows[0].pieces.first().unwrap();
        assert_eq!(heading_piece.text, "#");
        assert_eq!(heading_piece.style.kind, StyleKind::HeadingMarker);
        assert!(layout
            .rows
            .iter()
            .flat_map(|row| row.pieces.iter())
            .any(|piece| piece.style.kind == StyleKind::Keyword && piece.text == "def"));

        let linked = RowPiece {
            text: "[[目标]]".to_string(),
            link: Some(0),
            style: RowStyle::kind(StyleKind::Keyword).with_bold(),
        };
        assert_eq!(piece_style(&linked, Some(0)), selected_link_style());
        assert_eq!(piece_style(&linked, None), link_style());
        let plain = RowPiece {
            text: "def".to_string(),
            link: None,
            style: RowStyle::kind(StyleKind::Keyword).with_bold(),
        };
        assert_eq!(piece_style(&plain, Some(0)), plain.style.to_ratatui());
    }

    fn temp_vault() -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("vault");
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join(".notee"), "").unwrap();
        fs::write(root.join("a.md"), "@property collection=\"概念\"\n\n# A\n").unwrap();
        fs::write(root.join("b.md"), "@property collection=\"题型\"\n\n# B\n").unwrap();
        fs::write(root.join("c.md"), "# C\n").unwrap();
        (dir, root)
    }

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    fn make_app() -> (tempfile::TempDir, App) {
        let (dir, root) = temp_vault();
        let vault = Vault::load(&root).unwrap();
        (dir, App::new(root, vault))
    }

    #[test]
    fn app_restores_last_collection_including_inbox() {
        let (_dir, mut app) = make_app();
        assert_eq!(app.current_collection_key(), "概念");
        app.restore_collection(Some("题型"));
        assert_eq!(app.current_collection_key(), "题型");
        app.restore_collection(Some(""));
        assert_eq!(app.current_collection_key(), "");
        assert!(app.tabs[app.tab].collection.is_none());
        app.restore_collection(Some("不存在"));
        assert_eq!(app.current_collection_key(), "");
        assert_eq!(app.collections_count(), 2);
        assert_eq!(app.notes_count(), 3);
    }

    #[test]
    fn collection_picker_filters_and_switches_tab() {
        let (_dir, mut app) = make_app();
        assert!(matches!(
            app.handle_key(key(KeyCode::Char('c'))),
            Action::None
        ));
        assert!(app.collection_picker.is_some());
        app.handle_key(key(KeyCode::Char('题')));
        assert_eq!(app.collection_matches("题").len(), 1);
        app.handle_key(key(KeyCode::Enter));
        assert!(app.collection_picker.is_none());
        assert_eq!(app.current_collection_key(), "题型");

        app.handle_key(key(KeyCode::Char('c')));
        for ch in "不匹配".chars() {
            app.handle_key(key(KeyCode::Char(ch)));
        }
        app.handle_key(key(KeyCode::Enter));
        assert!(app.collection_picker.is_some());
        assert_eq!(app.current_collection_key(), "题型");
        app.handle_key(key(KeyCode::Esc));
        assert!(app.collection_picker.is_none());
    }

    #[test]
    fn workspace_key_switches_from_list_and_reader_but_not_search() {
        let (_dir, mut app) = make_app();
        assert!(matches!(
            app.handle_key(key(KeyCode::Char('w'))),
            Action::SwitchWorkspace
        ));
        app.handle_key(key(KeyCode::Enter));
        assert!(app.reader.is_some());
        assert!(matches!(
            app.handle_key(key(KeyCode::Char('w'))),
            Action::SwitchWorkspace
        ));
        app.handle_key(key(KeyCode::Char('q')));
        assert!(app.reader.is_none());
        app.handle_key(key(KeyCode::Char('/')));
        app.handle_key(key(KeyCode::Char('w')));
        assert_eq!(app.search_input.as_deref(), Some("w"));
        assert!(matches!(app.handle_key(key(KeyCode::Esc)), Action::None));
    }

    #[test]
    fn trigger_picker_lists_sorts_refreshes_and_opens_notes() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("vault");
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join(".notee"), "").unwrap();
        fs::write(
            root.join("a.md"),
            "# Note A\n@trigger every day 08:00\n@py\nprint(1)\n@end\n",
        )
        .unwrap();
        fs::write(
            root.join("b.md"),
            "# Note B\n@trigger at 23:59\n@py\nprint(2)\n@end\n",
        )
        .unwrap();
        fs::write(
            root.join("c.md"),
            "# Note C\n@input who\n@trigger cron=\"* * * * *\"\n@py\nprint(who)\n@end\n",
        )
        .unwrap();
        let vault = Vault::load(&root).unwrap();
        let mut app = App::new(root.clone(), vault);

        assert!(matches!(
            app.handle_key(key(KeyCode::Char('t'))),
            Action::None
        ));
        let entries = &app.trigger_picker.as_ref().unwrap().entries;
        assert_eq!(entries.len(), 3);
        assert_eq!(entries[2].note, "c.md");
        assert_eq!(entries[2].status, "disabled");
        assert_eq!(entries[2].title, "Note C");
        assert_eq!(entries[2].trigger, "cron=\"* * * * *\"");
        assert!(entries[2].message.is_some());
        let armed: Vec<(u64, &str)> = entries
            .iter()
            .filter_map(|info| info.next_run_ms.map(|next| (next, info.note.as_str())))
            .collect();
        assert_eq!(armed.len(), 2);
        assert!(armed[0].0 <= armed[1].0);

        app.handle_key(key(KeyCode::Char('j')));
        assert_eq!(app.trigger_picker.as_ref().unwrap().selected, 1);
        app.handle_key(key(KeyCode::Char('G')));
        assert_eq!(app.trigger_picker.as_ref().unwrap().selected, 2);
        app.handle_key(key(KeyCode::Char('g')));
        assert_eq!(app.trigger_picker.as_ref().unwrap().selected, 0);

        fs::write(
            root.join("d.md"),
            "# Note D\n@trigger every day 12:00\n@py\nprint(4)\n@end\n",
        )
        .unwrap();
        app.handle_key(key(KeyCode::Char('r')));
        assert_eq!(app.trigger_picker.as_ref().unwrap().entries.len(), 4);
        assert_eq!(app.trigger_picker.as_ref().unwrap().selected, 0);

        app.handle_key(key(KeyCode::Char('G')));
        app.handle_key(key(KeyCode::Char('k')));
        let target = app.trigger_picker.as_ref().unwrap().entries[2].note.clone();
        assert!(matches!(app.handle_key(key(KeyCode::Enter)), Action::None));
        assert!(app.trigger_picker.is_none());
        let reader = app.reader.as_ref().unwrap();
        assert_eq!(relative_to(&app.root, &reader.path), target);

        // t works from the reader too; closing the picker keeps the reader open.
        app.handle_key(key(KeyCode::Char('t')));
        assert!(app.trigger_picker.is_some());
        assert!(matches!(
            app.handle_key(key(KeyCode::Char('q'))),
            Action::None
        ));
        assert!(app.trigger_picker.is_none());
        assert!(app.reader.is_some());
    }

    #[test]
    fn trigger_picker_handles_empty_vault() {
        let (_dir, mut app) = make_app();
        app.handle_key(key(KeyCode::Char('t')));
        let picker = app.trigger_picker.as_ref().unwrap();
        assert!(picker.entries.is_empty());
        assert!(matches!(app.handle_key(key(KeyCode::Enter)), Action::None));
        assert!(app.trigger_picker.is_some());
        app.handle_key(key(KeyCode::Esc));
        assert!(app.trigger_picker.is_none());
        assert!(app.reader.is_none());
    }

    #[test]
    fn reader_reports_when_content_fits_and_at_scroll_edges() {
        let (_dir, mut app) = make_app();
        app.body_height = 10;
        app.handle_key(key(KeyCode::Enter));
        app.reader.as_mut().unwrap().ensure_layout(80);
        app.handle_key(key(KeyCode::Char('j')));
        assert!(app.status.contains("无需滚动"), "{}", app.status);
        app.handle_key(key(KeyCode::PageDown));
        assert!(app.status.contains("无需滚动"), "{}", app.status);

        app.body_height = 2;
        app.handle_key(key(KeyCode::Char('j')));
        assert!(app.reader.as_ref().unwrap().scroll > 0);
        app.handle_key(key(KeyCode::Char('G')));
        let bottom = app.reader.as_ref().unwrap().scroll;
        app.handle_key(key(KeyCode::Char('j')));
        assert_eq!(app.reader.as_ref().unwrap().scroll, bottom);
        assert!(app.status.contains("到底部"), "{}", app.status);
        app.handle_key(key(KeyCode::Char('g')));
        app.handle_key(key(KeyCode::Char('k')));
        assert_eq!(app.reader.as_ref().unwrap().scroll, 0);
        assert!(app.status.contains("顶部"), "{}", app.status);
    }

    fn picker_entry(path: &str, valid: bool) -> WorkspaceEntry {
        WorkspaceEntry {
            path: PathBuf::from(path),
            last_opened_ms: 0,
            notes: Some(1),
            collections: Some(1),
            last_collection: None,
            valid,
        }
    }

    #[test]
    fn picker_filters_selects_and_adds() {
        let entries = vec![
            picker_entry("/home/u/notes", true),
            picker_entry("/home/u/notee-promo", true),
            picker_entry("/home/u/gone", false),
        ];
        let mut picker = PickerState::new(entries, false);
        picker.handle_key(key(KeyCode::Char('/')));
        for ch in "promo".chars() {
            picker.handle_key(key(KeyCode::Char(ch)));
        }
        assert_eq!(picker.filtered, vec![1]);
        match picker.handle_key(key(KeyCode::Enter)) {
            PickerAction::None => {}
            _ => panic!("Enter should only confirm the filter"),
        }
        match picker.handle_key(key(KeyCode::Enter)) {
            PickerAction::Open(index) => assert_eq!(index, 1),
            _ => panic!("second Enter should open the filtered entry"),
        }
        picker.handle_key(key(KeyCode::Esc));
        assert_eq!(picker.filter, "");
        assert_eq!(picker.filtered, vec![0, 1, 2]);

        picker.handle_key(key(KeyCode::Char('a')));
        for ch in "~/new".chars() {
            picker.handle_key(key(KeyCode::Char(ch)));
        }
        match picker.handle_key(key(KeyCode::Enter)) {
            PickerAction::Add(raw) => assert_eq!(raw, "~/new"),
            _ => panic!("expected Add action"),
        }
        assert!(picker.add_input.is_none());

        picker.selected = 0;
        match picker.handle_key(key(KeyCode::Char('d'))) {
            PickerAction::Remove(index) => assert_eq!(index, 0),
            _ => panic!("expected Remove action"),
        }
    }

    #[test]
    fn picker_q_quits_at_top_level_and_returns_when_opened_from_vault() {
        let entries = vec![picker_entry("/tmp/a", true)];
        let mut top = PickerState::new(entries.clone(), false);
        assert!(matches!(
            top.handle_key(key(KeyCode::Char('q'))),
            PickerAction::Quit
        ));
        let mut from_vault = PickerState::new(entries, true);
        assert!(matches!(
            from_vault.handle_key(key(KeyCode::Char('q'))),
            PickerAction::Back
        ));
        assert!(matches!(
            from_vault.handle_key(key(KeyCode::Esc)),
            PickerAction::Back
        ));
    }

    #[test]
    fn session_opens_vault_switches_back_and_persists_collection() {
        let (dir, root) = temp_vault();
        let config = dir.path().join("config/notee/config.json");
        let state = dir.path().join("state/notee/state.json");
        let mut registry = Registry::load_at(config.clone(), state.clone()).unwrap();
        registry.add_workspace(&root);
        registry.save().unwrap();
        let registry = Registry::load_at(config.clone(), state.clone()).unwrap();
        assert!(registry.config_existed);
        let mut session = Session::new(registry, None).unwrap();
        assert!(matches!(session.active, Active::Picker));
        assert_eq!(session.picker.as_ref().unwrap().entries.len(), 1);

        session.picker_open(0).unwrap();
        assert!(matches!(session.active, Active::Vault));
        let app = session.vault.as_mut().unwrap();
        assert_eq!(app.root, root);
        let index = app
            .tabs
            .iter()
            .position(|tab| tab.collection.as_deref() == Some("题型"))
            .unwrap();
        app.select_tab(index);

        session.open_picker_from_vault();
        assert!(matches!(session.active, Active::Picker));
        assert!(session.picker.as_ref().unwrap().from_vault);
        session.picker_back();
        assert!(matches!(session.active, Active::Vault));
        session.finish();
        session.registry.save().unwrap();

        let saved = Registry::load_at(config, state).unwrap();
        assert_eq!(saved.last_collection(&root).as_deref(), Some("题型"));

        let session = Session::new(saved, None).unwrap();
        let entry = &session.picker.as_ref().unwrap().entries[0];
        assert_eq!(entry.notes, Some(3));
        assert_eq!(entry.collections, Some(2));
        assert_eq!(entry.last_collection.as_deref(), Some("题型"));
        assert!(entry.last_opened_ms > 0);
    }
}
