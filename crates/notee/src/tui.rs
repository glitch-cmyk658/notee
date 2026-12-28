use std::collections::BTreeSet;
use std::env;
use std::fs;
use std::io::IsTerminal;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use notee_core::markdown::content_lines;
use notee_core::vault::NoteRecord;
use notee_core::{
    list_triggers, parse_links, search_vault, LinkOccurrence, NoteeError, SearchHit, SearchOptions,
    TriggerInfo, Vault,
};
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use ratatui::Frame;

use crate::highlight::{build_reader_layout, ReaderLayout, RowPiece};
use crate::note_file;
use crate::ui::{
    accent_bold, dim, draw_popup, edit_style, edit_text, fit, relative_to, selected_bg,
    shorten_home, width, TerminalAction,
};
use crate::workspace::{self, Registry, WorkspaceEntry};

const CARD_HEIGHT: usize = 3;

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

fn message_style(kind: MessageKind) -> Style {
    match kind {
        MessageKind::Info => Style::default().fg(Color::Gray),
        MessageKind::Warn => Style::default().fg(Color::Yellow),
        MessageKind::Error => Style::default().fg(Color::Red),
    }
}

struct ReaderState {
    path: PathBuf,
    title: String,
    text: String,
    occurrences: Vec<LinkOccurrence>,
    scroll: usize,
    layout: Option<ReaderLayout>,
    /// Source line (1-based) to jump to once the layout is built.
    pending_line: Option<usize>,
}

impl ReaderState {
    fn new(path: PathBuf, title: String, text: String) -> Self {
        let occurrences = parse_links(&text);
        Self {
            path,
            title,
            text,
            occurrences,
            scroll: 0,
            layout: None,
            pending_line: None,
        }
    }

    fn ensure_layout(&mut self, width: usize) {
        if self.layout.as_ref().map(|l| l.width) != Some(width) {
            self.layout = Some(build_reader_layout(&self.text, width, &self.occurrences));
        }
    }

    fn at_line(mut self, line: Option<usize>) -> Self {
        self.pending_line = line;
        self
    }

    /// After `ensure_layout`, scroll so the pending source line is near the top.
    fn apply_pending_line(&mut self) {
        let Some(line) = self.pending_line.take() else {
            return;
        };
        let Some(layout) = &self.layout else {
            self.pending_line = Some(line);
            return;
        };
        if let Some(row) = layout.rows.iter().position(|row| row.line >= line) {
            self.scroll = row.saturating_sub(1);
        }
    }
}

enum Action {
    None,
    Quit,
    SwitchWorkspace,
    Edit(PathBuf),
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

struct NoteInput {
    title: String,
    message: String,
}

struct CollectionInput {
    name: String,
    message: String,
}

struct SearchInput {
    query: String,
    message: String,
}

struct SearchState {
    query: String,
    hits: Vec<SearchHit>,
    selected: usize,
    scroll: usize,
}

fn move_sel(selected: &mut usize, len: usize, delta: isize) {
    *selected = if len == 0 {
        0
    } else {
        (*selected as isize + delta).clamp(0, len as isize - 1) as usize
    };
}

fn scroll_into(selected: usize, scroll: &mut usize, visible: usize, len: usize) {
    if len == 0 {
        *scroll = 0;
        return;
    }
    let visible = visible.max(1);
    if selected < *scroll {
        *scroll = selected;
    }
    if selected >= *scroll + visible {
        *scroll = selected + 1 - visible;
    }
    *scroll = (*scroll).min(len.saturating_sub(1));
}

struct App {
    root: PathBuf,
    vault: Vault,
    parse_warnings: Vec<String>,
    tabs: Vec<Tab>,
    tab: usize,
    visible: Vec<usize>,
    selected: usize,
    list_scroll: usize,
    reader: Option<ReaderState>,
    trigger_picker: Option<TriggerPicker>,
    note_input: Option<NoteInput>,
    collection_input: Option<CollectionInput>,
    search_input: Option<SearchInput>,
    search: Option<SearchState>,
    declared_collections: BTreeSet<String>,
    collection_warning: Option<String>,
    status: String,
    status_kind: MessageKind,
    body_height: usize,
}

impl App {
    fn new(root: PathBuf, vault: Vault) -> Self {
        let parse_warnings = vault.warnings().to_vec();
        let mut app = Self {
            root,
            vault,
            parse_warnings,
            tabs: Vec::new(),
            tab: 0,
            visible: Vec::new(),
            selected: 0,
            list_scroll: 0,
            reader: None,
            trigger_picker: None,
            note_input: None,
            collection_input: None,
            search_input: None,
            search: None,
            declared_collections: BTreeSet::new(),
            collection_warning: None,
            status: String::new(),
            status_kind: MessageKind::Info,
            body_height: 20,
        };
        app.rebuild_tabs();
        app.refresh_visible(None);
        if let Some(warning) = app.warning_status() {
            app.set_status(warning, MessageKind::Warn);
        }
        app
    }

    fn parse_warning_status(&self) -> Option<String> {
        let first = self.parse_warnings.first()?;
        if self.parse_warnings.len() > 1 {
            Some(format!(
                "笔记解析警告：{first}（共 {} 条）",
                self.parse_warnings.len()
            ))
        } else {
            Some(format!("笔记解析警告：{first}"))
        }
    }

    fn replace_vault(&mut self, vault: Vault) {
        self.parse_warnings = vault.warnings().to_vec();
        self.vault = vault;
    }

    fn refresh_declared_collections(&mut self) {
        match notee_core::load_declared_collections(&self.root) {
            Ok(names) => {
                self.declared_collections = names.into_iter().collect();
                self.collection_warning = None;
            }
            Err(error) => {
                self.collection_warning = Some(format!("合集清单读取失败：{error}"));
            }
        }
    }

    fn rebuild_tabs(&mut self) {
        self.refresh_declared_collections();
        let previous = self.tabs.get(self.tab).map(|tab| tab.collection.clone());
        let mut names: BTreeSet<String> = self
            .vault
            .notes()
            .iter()
            .filter_map(|note| note_collection(note).map(str::to_owned))
            .collect();
        names.extend(self.declared_collections.iter().cloned());
        let mut tabs: Vec<Tab> = names
            .into_iter()
            .map(|name| Tab {
                collection: Some(name.clone()),
                name,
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
        let collection = self
            .tabs
            .get(self.tab)
            .and_then(|tab| tab.collection.clone());
        let mut indices: Vec<usize> = self
            .vault
            .notes()
            .iter()
            .enumerate()
            .filter(|(_, note)| note_collection(note).map(str::to_owned) == collection)
            .map(|(index, _)| index)
            .collect();
        indices.sort_by(|&a, &b| {
            let (a, b) = (&self.vault.notes()[a], &self.vault.notes()[b]);
            b.mtime_ms
                .cmp(&a.mtime_ms)
                .then_with(|| a.rel_path.cmp(&b.rel_path))
        });
        self.visible = indices;
        if let Some(path) = preserve {
            if let Some(pos) = self
                .visible
                .iter()
                .position(|&i| self.vault.notes()[i].abs_path == path)
            {
                self.selected = pos;
            }
        }
        if self.visible.is_empty() {
            self.selected = 0;
        } else {
            self.selected = self.selected.min(self.visible.len() - 1);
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
        if !self.tabs.is_empty() {
            let next = (self.tab as isize + delta).rem_euclid(self.tabs.len() as isize) as usize;
            if next != self.tab {
                self.select_tab(next);
            }
        }
    }

    fn select_tab(&mut self, next: usize) {
        if next < self.tabs.len() {
            self.tab = next;
            self.selected = 0;
            self.list_scroll = 0;
            self.clear_status();
            self.refresh_visible(None);
        }
    }

    fn notes_count(&self) -> usize {
        self.vault.notes().len()
    }

    fn collections_count(&self) -> usize {
        self.tabs.len().saturating_sub(1)
    }

    fn current_collection_key(&self) -> String {
        self.tabs
            .get(self.tab)
            .and_then(|tab| tab.collection.clone())
            .unwrap_or_default()
    }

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

    fn move_selection(&mut self, delta: isize) {
        move_sel(&mut self.selected, self.visible.len(), delta);
        self.clear_status();
    }

    fn open_selected_reader(&mut self) {
        if let Some(note) = self.selected_note() {
            self.reader = Some(ReaderState::new(
                note.abs_path.clone(),
                note.title.clone(),
                note.text.clone(),
            ));
            self.clear_status();
        }
    }

    fn handle_key(&mut self, key: KeyEvent) -> Action {
        if key.modifiers.contains(KeyModifiers::CONTROL) && matches!(key.code, KeyCode::Char('c')) {
            return Action::Quit;
        }
        if self.note_input.is_some() {
            return self.handle_note_input_key(key);
        }
        if self.collection_input.is_some() {
            return self.handle_collection_input_key(key);
        }
        if self.search_input.is_some() {
            return self.handle_search_input_key(key);
        }
        if self.trigger_picker.is_some() {
            return self.handle_trigger_picker_key(key);
        }
        if self.search.is_some() && self.reader.is_none() {
            return self.handle_search_key(key);
        }
        if let Some('w') = ui_plain(&key) {
            return Action::SwitchWorkspace;
        }
        if let Some('t') = ui_plain(&key) {
            self.open_trigger_picker();
            return Action::None;
        }
        if let Some('e') = ui_plain(&key) {
            return self
                .reader
                .as_ref()
                .map(|reader| Action::Edit(reader.path.clone()))
                .or_else(|| {
                    self.selected_note()
                        .map(|note| Action::Edit(note.abs_path.clone()))
                })
                .unwrap_or(Action::None);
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
            KeyCode::Char('n') => {
                self.note_input = Some(NoteInput {
                    title: String::new(),
                    message: String::new(),
                });
                self.clear_status();
                Action::None
            }
            KeyCode::Char('c') => {
                self.collection_input = Some(CollectionInput {
                    name: String::new(),
                    message: String::new(),
                });
                self.clear_status();
                Action::None
            }
            KeyCode::Char('/') => {
                self.search_input = Some(SearchInput {
                    query: String::new(),
                    message: String::new(),
                });
                self.clear_status();
                Action::None
            }
            _ => Action::None,
        }
    }

    fn handle_search_input_key(&mut self, key: KeyEvent) -> Action {
        let Some(mut input) = self.search_input.take() else {
            return Action::None;
        };
        match key.code {
            KeyCode::Esc => self.clear_status(),
            KeyCode::Enter => {
                let query = input.query.trim().to_string();
                if query.is_empty() {
                    input.message = "搜索词不能为空".to_string();
                    self.search_input = Some(input);
                    return Action::None;
                }
                match search_vault(
                    &self.vault,
                    &SearchOptions {
                        query: query.clone(),
                        ..Default::default()
                    },
                ) {
                    Ok(hits) => {
                        self.search = Some(SearchState {
                            query,
                            hits,
                            selected: 0,
                            scroll: 0,
                        });
                        self.clear_status();
                    }
                    Err(error) => {
                        input.message = error.to_string();
                        self.search_input = Some(input);
                    }
                }
            }
            _ => {
                edit_text(&key, &mut input.query);
                input.message.clear();
                self.search_input = Some(input);
            }
        }
        Action::None
    }

    fn handle_search_key(&mut self, key: KeyEvent) -> Action {
        let Some(mut state) = self.search.take() else {
            return Action::None;
        };
        let mut keep = true;
        match key.code {
            KeyCode::Esc | KeyCode::Char('q') => {
                self.clear_status();
                keep = false;
            }
            KeyCode::Char('j') | KeyCode::Down => {
                move_sel(&mut state.selected, state.hits.len(), 1);
                self.clear_status();
            }
            KeyCode::Char('k') | KeyCode::Up => {
                move_sel(&mut state.selected, state.hits.len(), -1);
                self.clear_status();
            }
            KeyCode::Char('g') => {
                state.selected = 0;
                state.scroll = 0;
                self.clear_status();
            }
            KeyCode::Char('G') => {
                state.selected = state.hits.len().saturating_sub(1);
                self.clear_status();
            }
            KeyCode::Char('/') => {
                self.search_input = Some(SearchInput {
                    query: state.query.clone(),
                    message: String::new(),
                });
                self.clear_status();
                keep = false;
            }
            KeyCode::Enter => {
                if let Some(hit) = state.hits.get(state.selected) {
                    let line = hit.matches.first().map(|m| m.line);
                    if let Some(note) = self.vault.note(Path::new(&hit.path)) {
                        self.reader = Some(
                            ReaderState::new(
                                note.abs_path.clone(),
                                note.title.clone(),
                                note.text.clone(),
                            )
                            .at_line(line),
                        );
                        self.clear_status();
                    } else {
                        self.set_status(
                            format!("笔记不存在：{}", hit.rel_path),
                            MessageKind::Error,
                        );
                    }
                }
            }
            KeyCode::Char('e') => {
                if let Some(hit) = state.hits.get(state.selected) {
                    let path = PathBuf::from(&hit.path);
                    self.search = Some(state);
                    return Action::Edit(path);
                }
            }
            _ => {}
        }
        if keep {
            self.search = Some(state);
        }
        Action::None
    }

    fn handle_note_input_key(&mut self, key: KeyEvent) -> Action {
        let Some(mut input) = self.note_input.take() else {
            return Action::None;
        };
        match key.code {
            KeyCode::Esc => self.clear_status(),
            KeyCode::Enter => match self.create_note_from_title(&input.title) {
                Ok(()) => {}
                Err(error) => {
                    input.message = error.to_string();
                    self.note_input = Some(input);
                }
            },
            _ => {
                edit_text(&key, &mut input.title);
                input.message.clear();
                self.note_input = Some(input);
            }
        }
        Action::None
    }

    fn handle_collection_input_key(&mut self, key: KeyEvent) -> Action {
        let Some(mut input) = self.collection_input.take() else {
            return Action::None;
        };
        match key.code {
            KeyCode::Esc => self.clear_status(),
            KeyCode::Enter => match self.create_collection_from_name(&input.name) {
                Ok(()) => {}
                Err(error) => {
                    input.message = error.to_string();
                    self.collection_input = Some(input);
                }
            },
            _ => {
                edit_text(&key, &mut input.name);
                input.message.clear();
                self.collection_input = Some(input);
            }
        }
        Action::None
    }

    fn create_collection_from_name(&mut self, raw: &str) -> Result<(), NoteeError> {
        // Existing collections (including note-derived names that exceed the
        // creation limit) simply switch tabs without touching the manifest.
        let existing = raw.trim();
        let existed = !existing.is_empty()
            && self
                .tabs
                .iter()
                .any(|tab| tab.collection.as_deref() == Some(existing));
        let name = if existed {
            existing.to_string()
        } else {
            notee_core::normalize_collection_name(raw)?
        };
        if !existed {
            notee_core::add_declared_collection(&self.root, &name)?;
            self.declared_collections.insert(name.clone());
            self.collection_warning = None;
            self.rebuild_tabs();
        }
        if let Some(index) = self
            .tabs
            .iter()
            .position(|tab| tab.collection.as_deref() == Some(name.as_str()))
        {
            self.tab = index;
            self.selected = 0;
            self.list_scroll = 0;
            self.refresh_visible(None);
        }
        let message = if existed {
            format!("合集已存在，已切换到：{name}")
        } else {
            format!("已创建合集：{name}（按 n 新建笔记）")
        };
        self.set_status(message, MessageKind::Info);
        Ok(())
    }

    fn create_note_from_title(&mut self, title: &str) -> Result<(), NoteeError> {
        let collection = self
            .tabs
            .get(self.tab)
            .and_then(|tab| tab.collection.clone());
        let path = note_file::create_note(&self.root, title, collection.as_deref())?;
        let vault = Vault::load(&self.root)?;
        self.replace_vault(vault);
        self.rebuild_tabs();
        self.refresh_visible(Some(&path));
        let rel = relative_to(&self.root, &path);
        self.set_status(format!("已创建笔记：{rel}"), MessageKind::Info);
        Ok(())
    }

    fn trigger_entries(&self) -> Result<(Vec<TriggerInfo>, Vec<String>), NoteeError> {
        let list = list_triggers(&self.root, notee_core::now_ms())?;
        Ok((list.triggers, list.warnings))
    }

    fn show_trigger_warning(&mut self, warnings: &[String]) {
        if let Some(warning) = warnings.first() {
            self.set_status(format!("触发器警告：{warning}"), MessageKind::Warn);
        } else {
            self.clear_status();
        }
    }

    fn open_trigger_picker(&mut self) {
        match self.trigger_entries() {
            Ok((entries, warnings)) => {
                self.trigger_picker = Some(TriggerPicker::new(entries));
                self.show_trigger_warning(&warnings);
            }
            Err(error) => self.set_status(format!("读取触发器失败：{error}"), MessageKind::Error),
        }
    }

    fn handle_trigger_picker_key(&mut self, key: KeyEvent) -> Action {
        let Some(mut picker) = self.trigger_picker.take() else {
            return Action::None;
        };
        let mut keep = true;
        match key.code {
            KeyCode::Esc | KeyCode::Char('q') => keep = false,
            KeyCode::Char('j') | KeyCode::Down | KeyCode::Char('k') | KeyCode::Up => {
                let delta = if matches!(key.code, KeyCode::Char('j') | KeyCode::Down) {
                    1
                } else {
                    -1
                };
                move_sel(&mut picker.selected, picker.entries.len(), delta);
            }
            KeyCode::Char('g') => picker.selected = 0,
            KeyCode::Char('G') => picker.selected = picker.entries.len().saturating_sub(1),
            KeyCode::Char('r') => match self.trigger_entries() {
                Ok((entries, warnings)) => {
                    picker.selected = picker.selected.min(entries.len().saturating_sub(1));
                    picker.entries = entries;
                    self.show_trigger_warning(&warnings);
                }
                Err(error) => {
                    self.set_status(format!("读取触发器失败：{error}"), MessageKind::Error)
                }
            },
            KeyCode::Enter => {
                if let Some(info) = picker.entries.get(picker.selected).cloned() {
                    self.open_trigger_note(&info);
                    keep = false;
                }
            }
            _ => {}
        }
        if keep {
            self.trigger_picker = Some(picker);
        }
        Action::None
    }

    fn open_trigger_note(&mut self, info: &TriggerInfo) {
        let mut target = self.note_by_rel_path(&info.note);
        if target.is_none() {
            if let Ok(vault) = Vault::load(&self.root) {
                let selected_path = self.selected_note().map(|note| note.abs_path.clone());
                self.replace_vault(vault);
                self.rebuild_tabs();
                self.refresh_visible(selected_path.as_deref());
                target = self.note_by_rel_path(&info.note);
            }
        }
        match target {
            Some(note) => {
                self.reader = Some(ReaderState::new(
                    note.abs_path.clone(),
                    note.title.clone(),
                    note.text.clone(),
                ));
                self.clear_status();
            }
            None => self.set_status(format!("笔记不存在：{}", info.note), MessageKind::Error),
        }
    }

    fn note_by_rel_path(&self, rel: &str) -> Option<NoteRecord> {
        self.vault
            .notes()
            .iter()
            .find(|note| note.rel_path.to_string_lossy() == rel)
            .cloned()
    }

    fn handle_reader_key(&mut self, key: KeyEvent) -> Action {
        match key.code {
            KeyCode::Char('q') | KeyCode::Esc => {
                self.close_reader_to_list();
                Action::None
            }
            KeyCode::Char('j') | KeyCode::Down => {
                self.scroll_reader(1);
                Action::None
            }
            KeyCode::Char('k') | KeyCode::Up => {
                self.scroll_reader(-1);
                Action::None
            }
            KeyCode::PageDown | KeyCode::Char('d') => {
                self.scroll_reader(self.body_height.saturating_sub(2).max(1) as isize);
                Action::None
            }
            KeyCode::PageUp | KeyCode::Char('u') => {
                self.scroll_reader(-(self.body_height.saturating_sub(2).max(1) as isize));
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
                    let rows = reader.layout.as_ref().map(|l| l.rows.len()).unwrap_or(0);
                    reader.scroll = rows.saturating_sub(self.body_height);
                }
                self.clear_status();
                Action::None
            }
            _ => Action::None,
        }
    }

    fn reload_after_edit(&mut self) {
        let selected_path = self.selected_note().map(|note| note.abs_path.clone());
        let reader_snapshot = self
            .reader
            .as_ref()
            .map(|reader| (reader.path.clone(), reader.scroll));
        match Vault::load(&self.root) {
            Ok(vault) => self.replace_vault(vault),
            Err(error) => {
                self.set_status(format!("重新加载笔记库失败：{error}"), MessageKind::Error);
                return;
            }
        }
        self.rebuild_tabs();
        self.refresh_visible(selected_path.as_deref());
        if let Some(query) = self.search.as_ref().map(|state| state.query.clone()) {
            match search_vault(
                &self.vault,
                &SearchOptions {
                    query,
                    ..Default::default()
                },
            ) {
                Ok(hits) => {
                    if let Some(search) = self.search.as_mut() {
                        search.hits = hits;
                        search.selected = search.selected.min(search.hits.len().saturating_sub(1));
                        search.scroll = search.scroll.min(search.selected);
                    }
                }
                Err(_) => self.search = None,
            }
        }
        if let Some((path, scroll)) = &reader_snapshot {
            match self.vault.note(path).cloned() {
                Some(note) => {
                    let mut reader =
                        ReaderState::new(path.clone(), note.title.clone(), note.text.clone());
                    reader.scroll = *scroll;
                    self.reader = Some(reader);
                }
                None => {
                    self.reader = None;
                    self.report_missing_note(path, true);
                    return;
                }
            }
        }
        if let Some(path) = reader_snapshot
            .as_ref()
            .map(|(path, _)| path)
            .or(selected_path.as_ref())
        {
            if self.vault.note(path).is_none() {
                self.report_missing_note(path, false);
                return;
            }
        }
        self.set_status("已重新加载", MessageKind::Info);
    }

    fn report_missing_note(&mut self, path: &Path, was_reader: bool) {
        if path.exists() {
            let warning = self
                .warning_status()
                .unwrap_or_else(|| "笔记解析失败，已跳过".to_string());
            self.set_status(warning, MessageKind::Warn);
        } else if was_reader {
            self.set_status("笔记已被删除，已返回列表", MessageKind::Warn);
        } else {
            self.set_status("笔记已被删除，已从列表移除", MessageKind::Warn);
        }
    }

    fn scroll_reader(&mut self, delta: isize) {
        let (rows, current) = match &self.reader {
            Some(reader) => (
                reader.layout.as_ref().map(|l| l.rows.len()).unwrap_or(0),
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
            self.set_status(
                if delta > 0 {
                    "已到底部"
                } else {
                    "已在顶部"
                },
                MessageKind::Info,
            );
        } else {
            if let Some(reader) = self.reader.as_mut() {
                reader.scroll = next;
            }
            self.clear_status();
        }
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
                    note_collection(&self.vault.notes()[note_index]).map(str::to_owned);
                if let Some(tab) = self
                    .tabs
                    .iter()
                    .position(|tab| tab.collection == collection)
                {
                    self.tab = tab;
                    self.refresh_visible(None);
                }
            }
            if let Some(pos) = self.visible.iter().position(|&i| i == note_index) {
                self.selected = pos;
            }
        }
        self.clear_status();
    }

    fn render(&mut self, frame: &mut Frame) {
        let chunks = Layout::default()
            .direction(Direction::Vertical)
            .constraints([
                Constraint::Length(1),
                Constraint::Min(1),
                Constraint::Length(1),
                Constraint::Length(1),
            ])
            .split(frame.area());
        self.body_height = chunks[1].height.max(1) as usize;
        if self.reader.is_some() {
            self.render_reader(frame, chunks[0], chunks[1], chunks[2], chunks[3]);
        } else if self.search.is_some() {
            self.render_search_results(frame, chunks[0], chunks[1], chunks[2], chunks[3]);
        } else {
            self.render_list(frame, chunks[0], chunks[1], chunks[2], chunks[3]);
        }
        if self.trigger_picker.is_some() {
            self.render_trigger_picker(frame);
        }
        if self.note_input.is_some() {
            self.render_note_input(frame);
        }
        if self.collection_input.is_some() {
            self.render_collection_input(frame);
        }
        if self.search_input.is_some() {
            self.render_search_input(frame);
        }
    }

    fn render_search_input(&self, frame: &mut Frame) {
        let Some(input) = &self.search_input else {
            return;
        };
        let area = frame.area();
        let width = area.width.saturating_sub(6).clamp(40, 72).min(area.width);
        let inner = width.saturating_sub(2) as usize;
        let mut lines = vec![
            Line::from(Span::styled(" 搜索词：", Style::default().fg(Color::Gray))),
            Line::from(Span::styled(
                fit(&format!("  {}▏", input.query), inner),
                edit_style(),
            )),
            Line::from(Span::styled(
                fit(" 空格分隔多个词，需全部匹配；不区分大小写", inner),
                dim(),
            )),
        ];
        if !input.message.is_empty() {
            lines.push(Line::from(Span::styled(
                fit(&format!(" {}", input.message), inner),
                Style::default().fg(Color::Red),
            )));
        }
        lines.push(Line::from(Span::styled(" Enter 搜索 · Esc 取消", dim())));
        let height = (lines.len() as u16 + 2).min(area.height);
        draw_popup(frame, width, height, " 全文搜索 ", lines);
    }

    fn render_note_input(&self, frame: &mut Frame) {
        let Some(input) = &self.note_input else {
            return;
        };
        let area = frame.area();
        let width = area.width.saturating_sub(6).clamp(40, 72).min(area.width);
        let inner = width.saturating_sub(2) as usize;
        let target = match self
            .tabs
            .get(self.tab)
            .and_then(|tab| tab.collection.as_deref())
        {
            Some(name) => format!("将放入合集：{name}"),
            None => "将放入未收纳".to_string(),
        };
        let mut lines = vec![
            Line::from(Span::styled(" 标题：", Style::default().fg(Color::Gray))),
            Line::from(Span::styled(
                fit(&format!("  {}▏", input.title), inner),
                edit_style(),
            )),
            Line::from(Span::styled(fit(&format!(" {target}"), inner), dim())),
        ];
        if !input.message.is_empty() {
            lines.push(Line::from(Span::styled(
                fit(&format!(" {}", input.message), inner),
                Style::default().fg(Color::Red),
            )));
        }
        lines.push(Line::from(Span::styled(" Enter 创建 · Esc 取消", dim())));
        let height = (lines.len() as u16 + 2).min(area.height);
        draw_popup(frame, width, height, " 新建笔记 ", lines);
    }

    fn render_collection_input(&self, frame: &mut Frame) {
        let Some(input) = &self.collection_input else {
            return;
        };
        let area = frame.area();
        let width = area.width.saturating_sub(6).clamp(40, 72).min(area.width);
        let inner = width.saturating_sub(2) as usize;
        let mut lines = vec![
            Line::from(Span::styled(" 合集名：", Style::default().fg(Color::Gray))),
            Line::from(Span::styled(
                fit(&format!("  {}▏", input.name), inner),
                edit_style(),
            )),
            Line::from(Span::styled(
                fit(" 空合集也会保留，创建后按 n 新建笔记", inner),
                dim(),
            )),
        ];
        if !input.message.is_empty() {
            lines.push(Line::from(Span::styled(
                fit(&format!(" {}", input.message), inner),
                Style::default().fg(Color::Red),
            )));
        }
        lines.push(Line::from(Span::styled(" Enter 创建 · Esc 取消", dim())));
        let height = (lines.len() as u16 + 2).min(area.height);
        draw_popup(frame, width, height, " 新建合集 ", lines);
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
        let max_rows = height.saturating_sub(3).max(1) as usize;
        let selected = picker.selected.min(picker.entries.len().saturating_sub(1));
        let start = selected.saturating_sub(max_rows.saturating_sub(1));
        let inner = width.saturating_sub(2) as usize;
        let mut lines = Vec::new();
        if picker.entries.is_empty() {
            lines.push(Line::from(Span::styled("  （暂无 @trigger）", dim())));
        }
        for (pos, info) in picker.entries.iter().enumerate().skip(start).take(max_rows) {
            let active = pos == selected;
            let title = if info.title.trim().is_empty() {
                &info.note
            } else {
                &info.title
            };
            let text = format!(
                "{}{}  {}  {}  [{}]",
                if active { "▶ " } else { "  " },
                info.next_run.as_deref().unwrap_or("—"),
                info.status,
                title,
                info.trigger
            );
            let style = if active {
                accent_bold(Color::Cyan).bg(crate::ui::SELECTED_BG)
            } else {
                Style::default()
            };
            lines.push(Line::from(Span::styled(fit(&text, inner), style)));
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
                dim()
            };
            lines.push(Line::from(Span::styled(fit(&detail, inner), style)));
        }
        draw_popup(
            frame,
            width,
            height,
            " 触发器 · j/k 选择 · Enter 打开 · r 刷新 · Esc 关闭 ",
            lines,
        );
    }

    fn render_list(
        &mut self,
        frame: &mut Frame,
        header: Rect,
        body: Rect,
        status_area: Rect,
        footer: Rect,
    ) {
        let mut tabs = vec![Span::raw(" ")];
        for (index, tab) in self.tabs.iter().enumerate() {
            let style = if index == self.tab {
                accent_bold(Color::Cyan).add_modifier(Modifier::UNDERLINED)
            } else {
                dim().add_modifier(Modifier::UNDERLINED)
            };
            tabs.extend([
                Span::styled(format!(" {} ", tab.name), style),
                Span::raw("  "),
            ]);
        }
        frame.render_widget(Paragraph::new(Line::from(tabs)), header);

        let width_px = body.width as usize;
        let visible_count = (self.body_height / CARD_HEIGHT).max(1);
        scroll_into(
            self.selected,
            &mut self.list_scroll,
            visible_count,
            self.visible.len(),
        );
        let mut lines = Vec::new();
        if self.visible.is_empty() {
            lines.push(Line::from(""));
            let hint = if self
                .tabs
                .get(self.tab)
                .is_some_and(|tab| tab.collection.is_some())
            {
                "  这个合集里还没有笔记（按 n 新建）"
            } else {
                "  未收纳里还没有笔记（按 n 新建）"
            };
            lines.push(Line::from(Span::styled(hint, dim())));
        } else {
            let now = now_ms();
            for (offset, &index) in self
                .visible
                .iter()
                .skip(self.list_scroll)
                .take(visible_count)
                .enumerate()
            {
                let selected = self.list_scroll + offset == self.selected;
                let note = &self.vault.notes()[index];
                let bg = if selected {
                    selected_bg()
                } else {
                    Style::default()
                };
                let meta = note_meta(note, now);
                let title = fit(&note.title, width_px.saturating_sub(2 + width(&meta) + 1));
                let head = format!("{}{}  {}", if selected { "▶ " } else { "  " }, title, meta);
                let head_style = if selected {
                    bg.fg(Color::Cyan)
                } else {
                    Style::default().add_modifier(Modifier::BOLD)
                };
                lines.push(Line::from(Span::styled(fit(&head, width_px), head_style)));
                let preview = format!("  {}", preview_for(&note.text, &note.title));
                lines.push(Line::from(Span::styled(
                    fit(&preview, width_px),
                    bg.fg(Color::Gray),
                )));
                lines.push(Line::from(Span::styled(" ".repeat(width_px), bg)));
            }
        }
        frame.render_widget(Paragraph::new(lines), body);

        let (text, style) = if !self.status.is_empty() {
            (self.status.clone(), message_style(self.status_kind))
        } else {
            (self.default_list_status(), dim())
        };
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(fit(&text, width_px), style))),
            status_area,
        );
        let help =
            "/ 搜索 ←/→ 合集 j/k 选择 Enter 阅读 e 编辑 n 新建 c 新合集 t 触发器 w 工作区 q 退出";
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(
                fit(&format!(" {help}"), width_px),
                dim(),
            ))),
            footer,
        );
    }

    fn render_search_results(
        &mut self,
        frame: &mut Frame,
        header: Rect,
        body: Rect,
        status_area: Rect,
        footer: Rect,
    ) {
        let Some(search) = self.search.as_mut() else {
            return;
        };
        let width_px = body.width as usize;
        let header_line = format!(" 搜索：{} · {} 篇匹配", search.query, search.hits.len());
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(
                fit(&header_line, header.width as usize),
                accent_bold(Color::Cyan),
            ))),
            header,
        );
        let visible_count = (self.body_height / CARD_HEIGHT).max(1);
        scroll_into(
            search.selected,
            &mut search.scroll,
            visible_count,
            search.hits.len(),
        );
        let mut lines = Vec::new();
        if search.hits.is_empty() {
            lines.push(Line::from(""));
            lines.push(Line::from(Span::styled(
                "  没有匹配的笔记（按 / 改搜索词，Esc 返回列表）",
                dim(),
            )));
        } else {
            for (offset, hit) in search
                .hits
                .iter()
                .skip(search.scroll)
                .take(visible_count)
                .enumerate()
            {
                let selected = search.scroll + offset == search.selected;
                let bg = if selected {
                    selected_bg()
                } else {
                    Style::default()
                };
                let head = format!(
                    "{}{}  {}",
                    if selected { "▶ " } else { "  " },
                    hit.title,
                    hit.rel_path
                );
                let head_style = if selected {
                    bg.fg(Color::Cyan)
                } else {
                    Style::default().add_modifier(Modifier::BOLD)
                };
                lines.push(Line::from(Span::styled(fit(&head, width_px), head_style)));
                let snippet = match hit.matches.first() {
                    Some(first) if hit.matches.len() > 1 => format!(
                        "  L{}: {}（共 {} 行）",
                        first.line,
                        first.text,
                        hit.matches.len()
                    ),
                    Some(first) => format!("  L{}: {}", first.line, first.text),
                    None => "  （匹配标题/文件名/元数据）".to_string(),
                };
                lines.push(Line::from(Span::styled(
                    fit(&snippet, width_px),
                    bg.fg(Color::Gray),
                )));
                lines.push(Line::from(Span::styled(" ".repeat(width_px), bg)));
            }
        }
        frame.render_widget(Paragraph::new(lines), body);

        let (text, style) = if !self.status.is_empty() {
            (self.status.clone(), message_style(self.status_kind))
        } else if let Some(hit) = search.hits.get(search.selected) {
            (
                format!(
                    " 搜索「{}」· {}/{} · {}",
                    search.query,
                    search.selected + 1,
                    search.hits.len(),
                    hit.rel_path
                ),
                dim(),
            )
        } else {
            (format!(" 搜索「{}」· 0 篇匹配", search.query), dim())
        };
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(fit(&text, width_px), style))),
            status_area,
        );
        let help = "j/k 选择 Enter 阅读 e 编辑 / 改搜索词 Esc 返回列表 q 退出";
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(
                fit(&format!(" {help}"), width_px),
                dim(),
            ))),
            footer,
        );
    }

    fn default_list_status(&self) -> String {
        let name = self
            .tabs
            .get(self.tab)
            .map(|t| t.name.as_str())
            .unwrap_or("");
        let base = format!(
            " NoteE · {} · {} · {} 篇",
            shorten_home(&self.root),
            name,
            self.visible.len()
        );
        match self.warning_status() {
            Some(warning) => format!(" {warning} ·{base}"),
            None => base,
        }
    }

    fn warning_status(&self) -> Option<String> {
        let mut warnings = Vec::new();
        if let Some(warning) = self.parse_warning_status() {
            warnings.push(warning);
        }
        if let Some(warning) = &self.collection_warning {
            warnings.push(warning.clone());
        }
        (!warnings.is_empty()).then(|| warnings.join(" · "))
    }

    fn render_reader(
        &mut self,
        frame: &mut Frame,
        header: Rect,
        body: Rect,
        status_area: Rect,
        footer: Rect,
    ) {
        let width_px = body.width.max(1) as usize;
        let height = body.height.max(1) as usize;
        let (title, links, rel, rows) = {
            let Some(reader) = self.reader.as_mut() else {
                return;
            };
            reader.ensure_layout(width_px);
            reader.apply_pending_line();
            if let Some(layout) = &reader.layout {
                reader.scroll = reader.scroll.min(layout.rows.len().saturating_sub(height));
            }
            let rows: Vec<Vec<RowPiece>> = reader
                .layout
                .as_ref()
                .map(|l| {
                    l.rows
                        .iter()
                        .skip(reader.scroll)
                        .take(height)
                        .map(|r| r.pieces.clone())
                        .collect()
                })
                .unwrap_or_default();
            (
                reader.title.clone(),
                reader.occurrences.len(),
                relative_to(&self.root, &reader.path),
                rows,
            )
        };
        let header_width = header.width as usize;
        let right = format!("{links} 链接 ");
        let left = fit(
            &format!(" {title} · {rel}"),
            header_width.saturating_sub(width(&right)),
        );
        let gap = header_width.saturating_sub(width(&left) + width(&right));
        frame.render_widget(
            Paragraph::new(Line::from(vec![
                Span::styled(left, accent_bold(Color::Cyan)),
                Span::raw(" ".repeat(gap)),
                Span::styled(right, dim()),
            ])),
            header,
        );

        let lines: Vec<Line> = rows
            .into_iter()
            .map(|pieces| {
                Line::from(
                    pieces
                        .into_iter()
                        .map(|piece| {
                            let style = piece_style(&piece, None);
                            Span::styled(piece.text, style)
                        })
                        .collect::<Vec<_>>(),
                )
            })
            .collect();
        frame.render_widget(Paragraph::new(lines), body);

        let (status, style) = if !self.status.is_empty() {
            (format!(" {}", self.status), message_style(self.status_kind))
        } else if let Some(warning) = self.warning_status() {
            (format!(" {warning}"), message_style(MessageKind::Warn))
        } else {
            (String::new(), dim())
        };
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(fit(&status, width_px), style))),
            status_area,
        );
        let help = "j/k 滚动 PgUp/PgDn 翻页 e 编辑 t 触发器 w 工作区 q 列表";
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(
                fit(&format!(" {help}"), width_px),
                dim(),
            ))),
            footer,
        );
    }
}

fn ui_plain(key: &KeyEvent) -> Option<char> {
    crate::ui::plain_char(key)
}

fn note_collection(note: &NoteRecord) -> Option<&str> {
    note.collection
        .as_deref()
        .map(str::trim)
        .filter(|c| !c.is_empty())
}

fn now_ms() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis())
        .unwrap_or(0)
}

fn format_age(mtime_ms: u128, now: u128) -> String {
    let secs = now.saturating_sub(mtime_ms) / 1000;
    match secs {
        0..=59 => "刚刚".to_string(),
        60..=3599 => format!("{}m", secs / 60),
        3600..=86_399 => format!("{}h", secs / 3600),
        86_400..=2_591_999 => format!("{}d", secs / 86_400),
        2_592_000..=31_535_999 => format!("{}mo", secs / (30 * 86_400)),
        _ => format!("{}y", secs / (365 * 86_400)),
    }
}

fn note_meta(note: &NoteRecord, now: u128) -> String {
    let mut parts = Vec::new();
    if !note.tags.is_empty() {
        parts.push(
            note.tags
                .iter()
                .map(|tag| format!("#{tag}"))
                .collect::<Vec<_>>()
                .join(" "),
        );
    }
    if !note.properties.is_empty() {
        parts.push(
            note.properties
                .iter()
                .map(|(key, value)| format!("{key}={value}"))
                .collect::<Vec<_>>()
                .join(" "),
        );
    }
    parts.push(format_age(note.mtime_ms, now));
    parts.join(" · ")
}

fn preview_for(text: &str, title: &str) -> String {
    let mut parts = Vec::new();
    for (_, raw) in content_lines(text) {
        let trimmed = raw.trim();
        let clean = trimmed.trim_start_matches('#').trim();
        if trimmed.is_empty() || trimmed.starts_with('@') || clean.is_empty() || clean == title {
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

fn piece_style(piece: &RowPiece, selected: Option<usize>) -> Style {
    match piece.link {
        Some(index) if Some(index) == selected => Style::default()
            .bg(Color::Yellow)
            .fg(Color::Black)
            .add_modifier(Modifier::BOLD),
        Some(_) => Style::default()
            .fg(Color::Cyan)
            .add_modifier(Modifier::UNDERLINED),
        None => piece.style,
    }
}

fn initial_tui_root(explicit: Option<&Path>) -> Result<Option<PathBuf>, NoteeError> {
    if explicit.is_some() || env::var_os("NOTEE_ROOT").is_some() {
        return workspace::resolve_vault_root(explicit).map(Some);
    }
    let cwd = env::current_dir().map_err(|source| NoteeError::io(".".to_string(), source))?;
    Ok(workspace::vault_ancestor(&cwd))
}

enum PickerAction {
    None,
    Quit,
    Back,
    Open(usize),
    AddWorkspace(String),
}

struct AddWorkspaceInput {
    path: String,
    message: String,
}

impl AddWorkspaceInput {
    fn new() -> Self {
        Self {
            path: String::new(),
            message: String::new(),
        }
    }
}

struct PickerState {
    entries: Vec<WorkspaceEntry>,
    selected: usize,
    scroll: usize,
    from_vault: bool,
    adding: Option<AddWorkspaceInput>,
    status: String,
    status_kind: MessageKind,
    body_height: usize,
}

impl PickerState {
    fn new(entries: Vec<WorkspaceEntry>, from_vault: bool) -> Self {
        Self {
            entries,
            selected: 0,
            scroll: 0,
            from_vault,
            adding: None,
            status: String::new(),
            status_kind: MessageKind::Info,
            body_height: 20,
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

    fn selected_entry(&self) -> Option<usize> {
        (self.selected < self.entries.len()).then_some(self.selected)
    }

    fn move_selection(&mut self, delta: isize) {
        move_sel(&mut self.selected, self.entries.len(), delta);
        self.clear_status();
    }

    fn set_add_error(&mut self, message: String) {
        match self.adding.as_mut() {
            Some(input) => input.message = message,
            None => self.set_status(message, MessageKind::Error),
        }
    }

    fn handle_key(&mut self, key: KeyEvent) -> PickerAction {
        if key.modifiers.contains(KeyModifiers::CONTROL) && matches!(key.code, KeyCode::Char('c')) {
            return PickerAction::Quit;
        }
        if self.adding.is_some() {
            return self.handle_add_key(key);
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
                if self.from_vault {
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
                self.selected = self.entries.len().saturating_sub(1);
                self.clear_status();
                PickerAction::None
            }
            KeyCode::Char('a') => {
                self.adding = Some(AddWorkspaceInput::new());
                self.clear_status();
                PickerAction::None
            }
            KeyCode::Enter => self
                .selected_entry()
                .map_or(PickerAction::None, PickerAction::Open),
            _ => PickerAction::None,
        }
    }

    fn handle_add_key(&mut self, key: KeyEvent) -> PickerAction {
        let Some(mut input) = self.adding.take() else {
            return PickerAction::None;
        };
        match key.code {
            KeyCode::Esc => self.clear_status(),
            KeyCode::Enter => {
                let path = input.path.trim().to_string();
                if path.is_empty() {
                    input.message = "路径不能为空".to_string();
                    self.adding = Some(input);
                } else {
                    self.adding = Some(input);
                    return PickerAction::AddWorkspace(path);
                }
            }
            _ => {
                edit_text(&key, &mut input.path);
                input.message.clear();
                self.adding = Some(input);
            }
        }
        PickerAction::None
    }

    fn render(&mut self, frame: &mut Frame) {
        let chunks = Layout::default()
            .direction(Direction::Vertical)
            .constraints([
                Constraint::Length(1),
                Constraint::Min(1),
                Constraint::Length(1),
                Constraint::Length(1),
            ])
            .split(frame.area());
        let body = chunks[1];
        let width_px = body.width.max(1) as usize;
        self.body_height = body.height.max(1) as usize;
        frame.render_widget(
            Paragraph::new(Line::from(vec![
                Span::raw(" "),
                Span::styled("NoteE · 工作区", accent_bold(Color::Cyan)),
                Span::raw(
                    " ".repeat(
                        (chunks[0].width as usize)
                            .saturating_sub(17 + self.entries.len().to_string().len() + 5),
                    ),
                ),
                Span::styled(format!("{} 个工作区 ", self.entries.len()), dim()),
            ])),
            chunks[0],
        );

        let visible_count = (self.body_height / 2).max(1);
        scroll_into(
            self.selected,
            &mut self.scroll,
            visible_count,
            self.entries.len(),
        );
        let mut lines = Vec::new();
        if self.entries.is_empty() {
            lines.push(Line::from(""));
            lines.push(Line::from(Span::styled("  还没有登记工作区", dim())));
            lines.push(Line::from(Span::styled("  按 a 新建/添加工作区", dim())));
        } else {
            let now = now_ms();
            for (offset, entry) in self
                .entries
                .iter()
                .skip(self.scroll)
                .take(visible_count)
                .enumerate()
            {
                let selected = self.scroll + offset == self.selected;
                let bg = if selected {
                    selected_bg()
                } else {
                    Style::default()
                };
                let meta = match (entry.notes, entry.collections) {
                    (Some(notes), Some(collections)) => format!("{notes} 篇 · {collections} 合集"),
                    _ => "未统计".to_string(),
                };
                let path_text = shorten_home(&entry.path);
                let head = format!(
                    "{}{}  {}",
                    if selected { "▶ " } else { "  " },
                    path_text,
                    meta
                );
                let style = if !entry.valid {
                    bg.fg(Color::Red)
                } else if selected {
                    accent_bold(Color::Cyan).bg(crate::ui::SELECTED_BG)
                } else {
                    Style::default().add_modifier(Modifier::BOLD)
                };
                lines.push(Line::from(Span::styled(fit(&head, width_px), style)));
                let detail = if !entry.valid {
                    "  目录不存在或已移动".to_string()
                } else if entry.last_opened_ms == 0 {
                    "  还没打开过".to_string()
                } else {
                    let age = format_age(entry.last_opened_ms as u128, now);
                    let opened = if age == "刚刚" {
                        "上次打开 刚刚".into()
                    } else {
                        format!("上次打开 {age} 前")
                    };
                    match entry.last_collection.as_deref() {
                        Some("") => format!("  {opened} · 未收纳"),
                        Some(name) if !name.is_empty() => format!("  {opened} · 合集 {name}"),
                        _ => format!("  {opened}"),
                    }
                };
                lines.push(Line::from(Span::styled(
                    fit(&detail, width_px),
                    if entry.valid {
                        bg.fg(Color::Gray)
                    } else {
                        bg.fg(Color::Red)
                    },
                )));
            }
        }
        frame.render_widget(Paragraph::new(lines), body);

        let (text, style) = if self.status.is_empty() {
            (
                format!(" NoteE · 工作区 · {} 个", self.entries.len()),
                dim(),
            )
        } else {
            (self.status.clone(), message_style(self.status_kind))
        };
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(fit(&text, width_px), style))),
            chunks[2],
        );
        let extra = if self.from_vault {
            "  Esc 返回"
        } else {
            "  q 退出"
        };
        let help = format!("j/k 选择  Enter 打开  a 新建/添加工作区{extra}");
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(
                fit(&format!(" {help}"), width_px),
                dim(),
            ))),
            chunks[3],
        );

        if let Some(input) = &self.adding {
            let area = frame.area();
            let width = area.width.saturating_sub(6).clamp(40, 72).min(area.width);
            let inner = width.saturating_sub(2) as usize;
            let mut lines = vec![
                Line::from(Span::styled(
                    fit(" 目录路径（支持 ~；不存在会自动创建并加 .notee）：", inner),
                    dim(),
                )),
                Line::from(Span::styled(
                    fit(&format!("  {}▏", input.path), inner),
                    edit_style(),
                )),
            ];
            if !input.message.is_empty() {
                lines.push(Line::from(Span::styled(
                    fit(&format!(" {}", input.message), inner),
                    Style::default().fg(Color::Red),
                )));
            }
            lines.push(Line::from(Span::styled(" Enter 确认 · Esc 取消", dim())));
            let height = (lines.len() as u16 + 2).min(area.height);
            draw_popup(frame, width, height, " 新建 / 添加工作区 ", lines);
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
            let mut app = App::new(root.clone(), Vault::load(&root)?);
            app.restore_collection(registry.last_collection(&root).as_deref());
            registry.touch_open(
                &root,
                app.notes_count(),
                app.collections_count(),
                &app.current_collection_key(),
            );
            if let Err(error) = registry.save() {
                app.set_status(format!("保存工作区状态失败：{error}"), MessageKind::Warn);
            }
            return Ok(Self {
                registry,
                vault: Some(app),
                picker: None,
                active: Active::Vault,
            });
        }
        let mut initial_status = None;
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

    fn render(&mut self, frame: &mut Frame) {
        match (self.active, self.vault.as_mut(), self.picker.as_mut()) {
            (Active::Vault, Some(app), _) => app.render(frame),
            (Active::Picker, _, Some(picker)) => picker.render(frame),
            _ => {}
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

    fn save_warn(&mut self) {
        if let Err(error) = self.registry.save() {
            self.set_status(format!("保存工作区状态失败：{error}"), MessageKind::Warn);
        }
    }

    fn sync_current_vault_state(&mut self) {
        if let Some(app) = &self.vault {
            self.registry.record_progress(
                &app.root,
                app.notes_count(),
                app.collections_count(),
                &app.current_collection_key(),
            );
        }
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
            self.set_status(format!("保存工作区状态失败：{error}"), MessageKind::Warn);
        }
    }

    fn picker_back(&mut self) {
        if self.vault.is_some() {
            self.picker = None;
            self.active = Active::Vault;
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

    fn picker_add_workspace(&mut self, raw: &str) -> Result<(), NoteeError> {
        let (root, created_dir, created_marker) =
            workspace::prepare_workspace(Path::new(raw), true)?;
        self.open_workspace(root.clone())?;
        if self
            .vault
            .as_ref()
            .is_some_and(|app| app.status.is_empty() && app.root == root)
        {
            let label = shorten_home(&root);
            let message = if created_dir {
                format!("已创建工作区（新建目录 + .notee）：{label}")
            } else if created_marker {
                format!("已添加工作区（创建 .notee）：{label}")
            } else {
                format!("已添加并打开工作区：{label}")
            };
            self.set_status(message, MessageKind::Info);
        }
        Ok(())
    }

    fn open_workspace(&mut self, root: PathBuf) -> Result<(), NoteeError> {
        if self.vault.as_ref().is_some_and(|app| app.root == root) {
            self.picker = None;
            self.active = Active::Vault;
            return Ok(());
        }
        let vault = Vault::load(&root)?;
        let mut app = App::new(root.clone(), vault);
        app.restore_collection(self.registry.last_collection(&root).as_deref());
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
        self.save_warn();
        Ok(())
    }

    fn finish(&mut self) {
        self.sync_current_vault_state();
    }

    fn handle_key(&mut self, key: KeyEvent) -> TerminalAction {
        match self.active {
            Active::Vault => {
                let Some(app) = self.vault.as_mut() else {
                    return TerminalAction::Continue;
                };
                match app.handle_key(key) {
                    Action::None => TerminalAction::Continue,
                    Action::Quit => TerminalAction::Quit,
                    Action::SwitchWorkspace => {
                        self.open_picker_from_vault();
                        TerminalAction::Continue
                    }
                    Action::Edit(path) => TerminalAction::Edit(path),
                }
            }
            Active::Picker => {
                let Some(picker) = self.picker.as_mut() else {
                    return TerminalAction::Continue;
                };
                let action = picker.handle_key(key);
                match action {
                    PickerAction::None => TerminalAction::Continue,
                    PickerAction::Quit => TerminalAction::Quit,
                    PickerAction::Back => {
                        self.picker_back();
                        TerminalAction::Continue
                    }
                    PickerAction::Open(index) => {
                        if let Err(error) = self.picker_open(index) {
                            self.set_status(format!("打开失败：{error}"), MessageKind::Error);
                        }
                        TerminalAction::Continue
                    }
                    PickerAction::AddWorkspace(path) => {
                        if let Err(error) = self.picker_add_workspace(&path) {
                            if let Some(picker) = self.picker.as_mut() {
                                picker.set_add_error(format!("打开工作区失败：{error}"));
                            }
                        }
                        TerminalAction::Continue
                    }
                }
            }
        }
    }

    fn after_edit(&mut self, result: Result<(), String>) {
        let Some(app) = self.vault.as_mut() else {
            return;
        };
        match result {
            Ok(()) => app.reload_after_edit(),
            Err(error) => app.set_status(format!("编辑器失败：{error}"), MessageKind::Error),
        }
    }
}

pub(crate) fn write_cwd_file(path: &Path, root: &Path) -> Result<(), NoteeError> {
    fs::write(path, format!("{}\n", root.display()))
        .map_err(|source| NoteeError::io(path.display().to_string(), source))
}

pub fn run(root: Option<&Path>, cwd_file: Option<&Path>) -> Result<(), NoteeError> {
    if !std::io::stdin().is_terminal() || !std::io::stdout().is_terminal() {
        return Err(NoteeError::Invalid(
            "tui 需要在交互式终端里运行".to_string(),
        ));
    }
    let initial_root = initial_tui_root(root)?;
    let registry = Registry::load_default()?;
    let mut session = Session::new(registry, initial_root)?;
    let result = crate::ui::run_terminal(
        &mut session,
        |session, frame| session.render(frame),
        |session, key| session.handle_key(key),
        |session, result| session.after_edit(result),
    );
    session.finish();
    let save = session.registry.save();
    result?;
    if let (Some(file), Some(root)) = (cwd_file, session.vault.as_ref().map(|app| app.root.clone()))
    {
        write_cwd_file(file, &root)?;
    }
    save
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_vault() -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("vault");
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join(".notee"), "").unwrap();
        fs::write(
            root.join("a.md"),
            "@property collection=\"概念\"\n\n# A\n\n正文长一点\n",
        )
        .unwrap();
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
    fn collection_restore_and_counts() {
        let (_dir, mut app) = make_app();
        assert_eq!(app.current_collection_key(), "概念");
        app.restore_collection(Some("题型"));
        assert_eq!(app.current_collection_key(), "题型");
        app.restore_collection(Some(""));
        assert_eq!(app.current_collection_key(), "");
        app.restore_collection(Some("不存在"));
        assert_eq!(app.current_collection_key(), "");
        assert_eq!(app.notes_count(), 3);
        assert_eq!(app.collections_count(), 2);
    }

    #[test]
    fn workspace_key_and_reader_scroll() {
        let (_dir, mut app) = make_app();
        assert!(matches!(
            app.handle_key(key(KeyCode::Char('w'))),
            Action::SwitchWorkspace
        ));
        app.handle_key(key(KeyCode::Enter));
        assert!(app.reader.is_some());
        app.body_height = 10;
        app.reader.as_mut().unwrap().ensure_layout(80);
        app.handle_key(key(KeyCode::Char('j')));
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
        app.handle_key(key(KeyCode::Char('q')));
        assert!(app.reader.is_none());
    }

    #[test]
    fn edit_key_returns_selected_and_reader_note_paths() {
        let (_dir, mut app) = make_app();
        let selected = app.selected_note().unwrap().abs_path.clone();
        match app.handle_key(key(KeyCode::Char('e'))) {
            Action::Edit(path) => assert_eq!(path, selected),
            _ => panic!("expected edit action"),
        }

        app.handle_key(key(KeyCode::Enter));
        assert!(app.reader.is_some());
        match app.handle_key(key(KeyCode::Char('e'))) {
            Action::Edit(path) => assert_eq!(path, selected),
            _ => panic!("expected edit action in reader"),
        }

        // Empty declared collections have nothing to edit.
        app.handle_key(key(KeyCode::Char('q')));
        notee_core::add_declared_collection(&app.root, "空合集").unwrap();
        app.rebuild_tabs();
        app.restore_collection(Some("空合集"));
        assert!(app.visible.is_empty());
        assert!(matches!(
            app.handle_key(key(KeyCode::Char('e'))),
            Action::None
        ));
    }

    #[test]
    fn reload_after_edit_refreshes_note_and_keeps_reader_scroll() {
        let (_dir, mut app) = make_app();
        let note_path = app.root.join("a.md");
        app.handle_key(key(KeyCode::Enter));
        app.reader.as_mut().unwrap().scroll = 4;
        fs::write(
            &note_path,
            "@property collection=\"概念\"\n\n# A 改\n\n正文已更新\n\n第二段\n\n第三段\n",
        )
        .unwrap();
        app.reload_after_edit();
        let reader = app.reader.as_ref().unwrap();
        assert_eq!(reader.title, "A 改");
        assert!(reader.text.contains("正文已更新"));
        assert_eq!(reader.scroll, 4);
        assert!(app.status.contains("已重新加载"), "{}", app.status);
        assert_eq!(app.selected_note().unwrap().abs_path, note_path);

        // A note deleted by the user closes the reader and returns to the list.
        fs::remove_file(&note_path).unwrap();
        app.reload_after_edit();
        assert!(app.reader.is_none());
        assert!(app.status.contains("已被删除"), "{}", app.status);
    }

    #[test]
    fn reload_after_edit_reports_parse_failure_for_invalid_note() {
        let (_dir, mut app) = make_app();
        let note_path = app.root.join("a.md");
        app.handle_key(key(KeyCode::Enter));
        fs::write(&note_path, "bad\n@unknown thing\n").unwrap();
        app.reload_after_edit();
        assert!(app.reader.is_none());
        assert!(app.status.contains("解析失败"), "{}", app.status);
        assert!(app.status.contains("a.md"), "{}", app.status);
        assert!(app.default_list_status().contains("a.md"));
    }

    #[test]
    fn reload_after_edit_reports_list_parse_failure_and_deletion() {
        let (_dir, mut app) = make_app();
        let note_path = app.root.join("c.md");
        app.restore_collection(Some(""));
        assert_eq!(app.selected_note().unwrap().abs_path, note_path);
        assert!(app.reader.is_none());

        fs::write(&note_path, "bad\n@unknown thing\n").unwrap();
        app.reload_after_edit();
        assert!(app.status.contains("解析失败"), "{}", app.status);
        assert!(app.status.contains("c.md"), "{}", app.status);

        fs::write(&note_path, "# C 2\n").unwrap();
        app.reload_after_edit();
        assert!(app.status.contains("已重新加载"), "{}", app.status);
        assert_eq!(app.selected_note().unwrap().abs_path, note_path);

        fs::remove_file(&note_path).unwrap();
        app.reload_after_edit();
        assert!(app.status.contains("已被删除"), "{}", app.status);
        assert!(app.status.contains("列表"), "{}", app.status);
    }

    #[test]
    fn edit_key_ignores_modified_keys() {
        let (_dir, mut app) = make_app();
        let ctrl_e = KeyEvent::new(KeyCode::Char('e'), KeyModifiers::CONTROL);
        assert!(matches!(app.handle_key(ctrl_e), Action::None));
        app.handle_key(key(KeyCode::Enter));
        assert!(app.reader.is_some());
        let ctrl_e = KeyEvent::new(KeyCode::Char('e'), KeyModifiers::CONTROL);
        assert!(matches!(app.handle_key(ctrl_e), Action::None));
        assert!(app.reader.is_some());
    }

    #[test]
    fn session_after_edit_reloads_or_reports_editor_failure() {
        let (dir, root) = temp_vault();
        let config = dir.path().join("config/notee/config.json");
        let state = dir.path().join("state/notee/state.json");
        let mut registry = Registry::load_at(config, state).unwrap();
        registry.add_workspace(&root);
        let mut session = Session::new(registry, Some(root.clone())).unwrap();

        let selected = session
            .vault
            .as_ref()
            .unwrap()
            .selected_note()
            .unwrap()
            .abs_path
            .clone();
        match session.handle_key(key(KeyCode::Char('e'))) {
            TerminalAction::Edit(path) => assert_eq!(path, selected),
            _ => panic!("expected TerminalAction::Edit"),
        }

        session.after_edit(Err("editor exited with status 1".to_string()));
        let app = session.vault.as_ref().unwrap();
        assert!(app.status.contains("编辑器失败"), "{}", app.status);

        fs::write(&selected, "@property collection=\"概念\"\n\n# 新的 A\n").unwrap();
        session.after_edit(Ok(()));
        let app = session.vault.as_ref().unwrap();
        assert_eq!(app.selected_note().unwrap().title, "新的 A");
        assert!(app.status.contains("已重新加载"), "{}", app.status);
    }

    #[test]
    fn trigger_picker_lists_and_opens_notes() {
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
            "# Note B\n@input who\n@trigger cron=\"* * * * *\"\n@py\nprint(who)\n@end\n",
        )
        .unwrap();
        let vault = Vault::load(&root).unwrap();
        let mut app = App::new(root.clone(), vault);
        app.handle_key(key(KeyCode::Char('t')));
        let entries = &app.trigger_picker.as_ref().unwrap().entries;
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].note, "a.md");
        assert_eq!(entries[1].status, "disabled");
        app.handle_key(key(KeyCode::Char('G')));
        app.handle_key(key(KeyCode::Enter));
        assert!(app.trigger_picker.is_none());
        app.handle_key(key(KeyCode::Char('t')));
        app.handle_key(key(KeyCode::Char('q')));
        assert!(app.trigger_picker.is_none());
        assert!(app.reader.is_some());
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
    fn workspace_picker_navigation_and_quit_behavior() {
        let entries = vec![
            picker_entry("/home/u/notes", true),
            picker_entry("/home/u/notee-promo", true),
            picker_entry("/home/u/gone", false),
        ];
        let mut picker = PickerState::new(entries.clone(), false);
        picker.handle_key(key(KeyCode::Char('j')));
        assert_eq!(picker.selected, 1);
        match picker.handle_key(key(KeyCode::Enter)) {
            PickerAction::Open(index) => assert_eq!(index, 1),
            _ => panic!("expected Open"),
        }
        picker.handle_key(key(KeyCode::Char('g')));
        assert_eq!(picker.selected, 0);
        let mut top = PickerState::new(entries.clone(), false);
        assert!(matches!(
            top.handle_key(key(KeyCode::Char('q'))),
            PickerAction::Quit
        ));
        let mut back = PickerState::new(entries, true);
        assert!(matches!(
            back.handle_key(key(KeyCode::Char('q'))),
            PickerAction::Back
        ));
        assert!(matches!(
            back.handle_key(key(KeyCode::Esc)),
            PickerAction::Back
        ));
    }

    #[test]
    fn workspace_picker_add_input_validates_and_cancels() {
        let mut picker = PickerState::new(Vec::new(), false);
        assert!(matches!(
            picker.handle_key(key(KeyCode::Char('a'))),
            PickerAction::None
        ));
        assert!(matches!(
            picker.handle_key(key(KeyCode::Enter)),
            PickerAction::None
        ));
        assert!(picker.adding.as_ref().unwrap().message.contains("不能为空"));
        assert!(matches!(
            picker.handle_key(key(KeyCode::Char('/'))),
            PickerAction::None
        ));
        assert!(matches!(
            picker.handle_key(key(KeyCode::Char('t'))),
            PickerAction::None
        ));
        assert!(matches!(
            picker.handle_key(key(KeyCode::Enter)),
            PickerAction::AddWorkspace(path) if path == "/t"
        ));

        let mut cancelled = PickerState::new(Vec::new(), false);
        cancelled.handle_key(key(KeyCode::Char('a')));
        cancelled.handle_key(key(KeyCode::Esc));
        assert!(cancelled.adding.is_none());
    }

    #[test]
    fn note_input_creates_notes_in_current_collection() {
        let (_dir, mut app) = make_app();
        app.handle_key(key(KeyCode::Char('n')));
        assert!(app.note_input.is_some());
        for ch in "新笔记".chars() {
            app.handle_key(key(KeyCode::Char(ch)));
        }
        app.handle_key(key(KeyCode::Enter));
        assert!(app.note_input.is_none());
        let path = app.root.join("新笔记.md");
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "@property collection=\"概念\"\n\n# 新笔记\n"
        );
        assert!(app.status.contains("已创建笔记"), "{}", app.status);
        assert_eq!(app.notes_count(), 4);
        assert_eq!(
            app.selected_note().map(|note| note.title.as_str()),
            Some("新笔记")
        );

        app.handle_key(key(KeyCode::Char('n')));
        app.handle_key(key(KeyCode::Enter));
        assert!(app
            .note_input
            .as_ref()
            .unwrap()
            .message
            .contains("不能为空"));
        app.handle_key(key(KeyCode::Esc));
        assert!(app.note_input.is_none());

        let inbox = app
            .tabs
            .iter()
            .position(|tab| tab.collection.is_none())
            .unwrap();
        app.select_tab(inbox);
        app.handle_key(key(KeyCode::Char('n')));
        app.handle_key(key(KeyCode::Char('散')));
        app.handle_key(key(KeyCode::Char('记')));
        app.handle_key(key(KeyCode::Enter));
        assert_eq!(
            fs::read_to_string(app.root.join("散记.md")).unwrap(),
            "# 散记\n"
        );
    }

    #[test]
    fn collection_input_creates_persistent_empty_collection() {
        let (_dir, mut app) = make_app();
        app.handle_key(key(KeyCode::Char('c')));
        assert!(app.collection_input.is_some());
        for ch in "新合集".chars() {
            app.handle_key(key(KeyCode::Char(ch)));
        }
        app.handle_key(key(KeyCode::Enter));
        assert!(app.collection_input.is_none());
        assert_eq!(app.current_collection_key(), "新合集");
        assert!(app.visible.is_empty());
        assert!(app.status.contains("已创建合集"), "{}", app.status);
        assert_eq!(app.collections_count(), 3);
        assert_eq!(
            notee_core::load_declared_collections(&app.root).unwrap(),
            vec!["新合集".to_string()]
        );

        // An empty declared collection survives a fresh TUI session.
        let root = app.root.clone();
        let vault = Vault::load(&root).unwrap();
        let mut reopened = App::new(root.clone(), vault);
        let index = reopened
            .tabs
            .iter()
            .position(|tab| tab.collection.as_deref() == Some("新合集"))
            .expect("declared empty collection tab");
        reopened.select_tab(index);
        assert!(reopened.visible.is_empty());

        // Creating a note inside the empty collection files it there.
        reopened.handle_key(key(KeyCode::Char('n')));
        for ch in "第一篇".chars() {
            reopened.handle_key(key(KeyCode::Char(ch)));
        }
        reopened.handle_key(key(KeyCode::Enter));
        assert_eq!(
            fs::read_to_string(root.join("第一篇.md")).unwrap(),
            "@property collection=\"新合集\"\n\n# 第一篇\n"
        );
        assert_eq!(reopened.visible.len(), 1);

        // Re-entering an existing collection just switches to it.
        app.handle_key(key(KeyCode::Char('c')));
        for ch in "概念".chars() {
            app.handle_key(key(KeyCode::Char(ch)));
        }
        app.handle_key(key(KeyCode::Enter));
        assert!(app.collection_input.is_none());
        assert_eq!(app.current_collection_key(), "概念");
        assert!(app.status.contains("已存在"), "{}", app.status);
        // Switching to an existing note-derived collection must not add it to
        // the explicit list.
        assert_eq!(
            notee_core::load_declared_collections(&app.root).unwrap(),
            vec!["新合集".to_string()]
        );

        // Collections added externally show up after the tabs are rebuilt.
        notee_core::add_declared_collection(&root, "外部合集").unwrap();
        reopened.rebuild_tabs();
        assert!(reopened
            .tabs
            .iter()
            .any(|tab| tab.collection.as_deref() == Some("外部合集")));
    }

    #[test]
    fn collection_input_validates_names_and_reports_corrupt_list() {
        let (_dir, mut app) = make_app();
        app.handle_key(key(KeyCode::Char('c')));
        app.handle_key(key(KeyCode::Enter));
        assert!(app
            .collection_input
            .as_ref()
            .unwrap()
            .message
            .contains("不能为空"));
        for ch in "未收纳".chars() {
            app.handle_key(key(KeyCode::Char(ch)));
        }
        app.handle_key(key(KeyCode::Enter));
        assert!(app
            .collection_input
            .as_ref()
            .unwrap()
            .message
            .contains("保留"));
        app.handle_key(key(KeyCode::Esc));
        assert!(app.collection_input.is_none());

        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("vault");
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join(".notee"), "").unwrap();
        fs::write(root.join("a.md"), "# A\n").unwrap();
        fs::write(
            root.join("b.md"),
            "@property collection=\"已有合集\"\n\n# B\n",
        )
        .unwrap();
        fs::write(root.join(".notee-collections.json"), "{broken").unwrap();
        let vault = Vault::load(&root).unwrap();
        let mut app = App::new(root, vault);
        assert!(
            app.default_list_status().contains("合集清单读取失败"),
            "{}",
            app.default_list_status()
        );
        app.handle_key(key(KeyCode::Char('c')));
        for ch in "已有合集".chars() {
            app.handle_key(key(KeyCode::Char(ch)));
        }
        app.handle_key(key(KeyCode::Enter));
        assert!(app.collection_input.is_none());
        assert_eq!(app.current_collection_key(), "已有合集");
        assert!(app.collection_warning.is_some());

        app.handle_key(key(KeyCode::Char('c')));
        for ch in "学习".chars() {
            app.handle_key(key(KeyCode::Char(ch)));
        }
        app.handle_key(key(KeyCode::Enter));
        assert!(app.collection_input.is_some());
        let message = &app.collection_input.as_ref().unwrap().message;
        assert!(
            message.contains("损坏") && message.contains(".notee-collections.json"),
            "{message}"
        );
    }

    #[test]
    fn collection_input_switches_existing_long_name_but_rejects_new_overlong() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("vault");
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join(".notee"), "").unwrap();
        let long = "长".repeat(61);
        fs::write(
            root.join("long.md"),
            format!("@property collection=\"{long}\"\n\n# 长\n"),
        )
        .unwrap();
        let vault = Vault::load(&root).unwrap();
        let mut app = App::new(root, vault);
        assert_eq!(app.current_collection_key(), long);
        app.handle_key(key(KeyCode::Char('c')));
        for ch in long.chars() {
            app.handle_key(key(KeyCode::Char(ch)));
        }
        app.handle_key(key(KeyCode::Enter));
        assert!(
            app.collection_input.is_none(),
            "existing long collection should switch: {:?}",
            app.collection_input.as_ref().map(|input| &input.message)
        );
        assert_eq!(app.current_collection_key(), long);
        assert!(!notee_core::collections_path(&app.root).exists());

        app.handle_key(key(KeyCode::Char('c')));
        for ch in "另".repeat(61).chars() {
            app.handle_key(key(KeyCode::Char(ch)));
        }
        app.handle_key(key(KeyCode::Enter));
        assert!(app
            .collection_input
            .as_ref()
            .unwrap()
            .message
            .contains("太长"));
        assert!(!notee_core::collections_path(&app.root).exists());
    }

    #[test]
    fn session_persists_empty_collection_tab() {
        let (dir, root) = temp_vault();
        let config = dir.path().join("config/notee/config.json");
        let state = dir.path().join("state/notee/state.json");
        let mut registry = Registry::load_at(config.clone(), state.clone()).unwrap();
        registry.add_workspace(&root);
        registry.save().unwrap();

        let mut session = Session::new(
            Registry::load_at(config.clone(), state.clone()).unwrap(),
            Some(root.clone()),
        )
        .unwrap();
        {
            let app = session.vault.as_mut().unwrap();
            app.handle_key(key(KeyCode::Char('c')));
            for ch in "空合集".chars() {
                app.handle_key(key(KeyCode::Char(ch)));
            }
            app.handle_key(key(KeyCode::Enter));
            assert_eq!(app.current_collection_key(), "空合集");
            assert!(app.visible.is_empty());
        }
        session.finish();
        session.registry.save().unwrap();
        let saved = Registry::load_at(config, state).unwrap();
        assert_eq!(saved.last_collection(&root).as_deref(), Some("空合集"));
        assert_eq!(
            saved
                .entries()
                .iter()
                .find(|e| e.path == root)
                .unwrap()
                .collections,
            Some(3)
        );

        let reopened = Session::new(saved, Some(root)).unwrap();
        let app = reopened.vault.as_ref().unwrap();
        assert_eq!(app.current_collection_key(), "空合集");
        assert!(app.visible.is_empty());
    }

    #[test]
    fn collection_names_with_quotes_roundtrip_into_notes() {
        let (_dir, mut app) = make_app();
        let name = "学习 \"数学\" \\ 合集";
        app.handle_key(key(KeyCode::Char('c')));
        for ch in name.chars() {
            app.handle_key(key(KeyCode::Char(ch)));
        }
        app.handle_key(key(KeyCode::Enter));
        assert!(app.collection_input.is_none());
        assert_eq!(app.current_collection_key(), name);
        app.handle_key(key(KeyCode::Char('n')));
        for ch in "引号笔记".chars() {
            app.handle_key(key(KeyCode::Char(ch)));
        }
        app.handle_key(key(KeyCode::Enter));
        assert_eq!(
            fs::read_to_string(app.root.join("引号笔记.md")).unwrap(),
            "@property collection=\"学习 \\\"数学\\\" \\\\ 合集\"\n\n# 引号笔记\n"
        );

        let vault = Vault::load(&app.root).unwrap();
        let mut reopened = App::new(app.root.clone(), vault);
        let names: Vec<String> = reopened
            .tabs
            .iter()
            .filter_map(|tab| tab.collection.clone())
            .collect();
        assert!(names.contains(&name.to_string()), "{names:?}");
        assert!(
            !names.iter().any(|entry| entry.contains("\\\"")),
            "{names:?}"
        );
        reopened.restore_collection(Some(name));
        assert_eq!(reopened.visible.len(), 1);
    }

    #[test]
    fn workspace_picker_creates_and_registers_workspace() {
        let dir = tempfile::tempdir().unwrap();
        let config = dir.path().join("config/notee/config.json");
        let state = dir.path().join("state/notee/state.json");
        let registry = Registry::load_at(config.clone(), state.clone()).unwrap();
        let mut session = Session::new(registry, None).unwrap();
        assert!(matches!(session.active, Active::Picker));

        assert!(matches!(
            session.handle_key(key(KeyCode::Char('a'))),
            TerminalAction::Continue
        ));
        assert!(session.picker.as_ref().unwrap().adding.is_some());
        assert!(matches!(
            session.handle_key(key(KeyCode::Esc)),
            TerminalAction::Continue
        ));
        assert!(session.picker.as_ref().unwrap().adding.is_none());

        let target = dir.path().join("fresh/notes");
        assert!(matches!(
            session.handle_key(key(KeyCode::Char('a'))),
            TerminalAction::Continue
        ));
        for ch in target.to_string_lossy().chars() {
            assert!(matches!(
                session.handle_key(key(KeyCode::Char(ch))),
                TerminalAction::Continue
            ));
        }
        assert!(matches!(
            session.handle_key(key(KeyCode::Enter)),
            TerminalAction::Continue
        ));
        assert!(matches!(session.active, Active::Vault));
        let root = fs::canonicalize(&target).unwrap();
        let app = session.vault.as_ref().unwrap();
        assert_eq!(app.root, root);
        assert!(root.join(".notee").exists());
        assert!(app.status.contains("已创建工作区"), "{}", app.status);
        session.finish();
        session.registry.save().unwrap();
        let saved = Registry::load_at(config, state).unwrap();
        assert_eq!(saved.entries().len(), 1);
        assert_eq!(saved.entries()[0].path, root);

        let file = dir.path().join("afile");
        fs::write(&file, "").unwrap();
        assert!(matches!(
            session.handle_key(key(KeyCode::Char('w'))),
            TerminalAction::Continue
        ));
        assert!(matches!(session.active, Active::Picker));
        assert!(matches!(
            session.handle_key(key(KeyCode::Char('a'))),
            TerminalAction::Continue
        ));
        for ch in file.to_string_lossy().chars() {
            assert!(matches!(
                session.handle_key(key(KeyCode::Char(ch))),
                TerminalAction::Continue
            ));
        }
        assert!(matches!(
            session.handle_key(key(KeyCode::Enter)),
            TerminalAction::Continue
        ));
        assert!(matches!(session.active, Active::Picker));
        let picker = session.picker.as_ref().unwrap();
        assert!(picker.adding.as_ref().unwrap().message.contains("不是目录"));
    }

    #[test]
    fn session_persists_collection_and_switches_workspaces() {
        let (dir, root) = temp_vault();
        let config = dir.path().join("config/notee/config.json");
        let state = dir.path().join("state/notee/state.json");
        let mut registry = Registry::load_at(config.clone(), state.clone()).unwrap();
        registry.add_workspace(&root);
        registry.save().unwrap();
        let registry = Registry::load_at(config.clone(), state.clone()).unwrap();
        let mut session = Session::new(registry, None).unwrap();
        assert!(matches!(session.active, Active::Picker));
        session.picker_open(0).unwrap();
        let app = session.vault.as_mut().unwrap();
        assert_eq!(app.root, root);
        let index = app
            .tabs
            .iter()
            .position(|t| t.collection.as_deref() == Some("题型"))
            .unwrap();
        app.select_tab(index);
        session.open_picker_from_vault();
        assert!(matches!(session.active, Active::Picker));
        session.picker_back();
        session.finish();
        session.registry.save().unwrap();
        let saved = Registry::load_at(config, state).unwrap();
        assert_eq!(saved.last_collection(&root).as_deref(), Some("题型"));
    }

    #[test]
    fn cwd_file_records_workspace_root() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("notee-cwd");
        let root = dir.path().join("vault");
        write_cwd_file(&file, &root).unwrap();
        assert_eq!(
            fs::read_to_string(&file).unwrap(),
            format!("{}\n", root.display())
        );
    }

    #[test]
    fn app_surfaces_parse_warnings_in_status_bar() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("vault");
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join(".notee"), "").unwrap();
        fs::write(root.join("good.md"), "# Good\n").unwrap();
        fs::write(
            root.join("legacy.md"),
            "# Old reminder\n@notify 提醒\n@trigger cron=\"* * * * *\"\n",
        )
        .unwrap();

        let vault = Vault::load(&root).unwrap();
        let mut app = App::new(root, vault);
        assert!(app.status.contains("解析警告"), "{}", app.status);
        assert!(app.status.contains("legacy.md"), "{}", app.status);
        assert!(app.default_list_status().contains("解析警告"));

        app.handle_key(key(KeyCode::Char('j')));
        assert!(app.status.is_empty());
        assert!(app.default_list_status().contains("legacy.md"));

        app.handle_key(key(KeyCode::Char('t')));
        assert!(app.status.contains("触发器警告"), "{}", app.status);
        assert!(app.status.contains("legacy.md"), "{}", app.status);
    }

    #[test]
    fn session_exit_merges_external_workspace_changes() {
        let dir = tempfile::tempdir().unwrap();
        let base = fs::canonicalize(dir.path()).unwrap();
        let (_dir_a, a) = temp_vault();
        let (_dir_c, c) = temp_vault();
        let config = base.join("config/notee/config.json");
        let state = base.join("state/notee/state.json");

        let mut seed = Registry::load_at(config.clone(), state.clone()).unwrap();
        seed.add_workspace(&a);
        seed.save().unwrap();

        let registry = Registry::load_at(config.clone(), state.clone()).unwrap();
        let mut session = Session::new(registry, Some(a.clone())).unwrap();

        // External `notee workspace add C` + state update while the TUI is open.
        let mut external = Registry::load_at(config.clone(), state.clone()).unwrap();
        external.add_workspace(&c);
        external.touch_open(&c, 3, 2, "外部合集");
        external.save().unwrap();

        session.finish();
        session.registry.save().unwrap();

        let saved = Registry::load_at(config, state).unwrap();
        let entries = saved.entries();
        assert_eq!(entries.len(), 2, "entries: {entries:?}");
        assert!(entries.iter().any(|entry| entry.path == a));
        assert!(entries.iter().any(|entry| entry.path == c));
        assert_eq!(saved.last_collection(&c).as_deref(), Some("外部合集"));
        assert_eq!(
            saved.entries().iter().find(|e| e.path == c).unwrap().notes,
            Some(3)
        );
    }

    #[test]
    fn session_exit_does_not_resurrect_externally_removed_workspace() {
        let dir = tempfile::tempdir().unwrap();
        let base = fs::canonicalize(dir.path()).unwrap();
        let (_dir_a, a) = temp_vault();
        let config = base.join("config/notee/config.json");
        let state = base.join("state/notee/state.json");

        let registry = Registry::load_at(config.clone(), state.clone()).unwrap();
        let mut session = Session::new(registry, Some(a.clone())).unwrap();

        // External `notee workspace remove A` while the TUI is open.
        let mut external = Registry::load_at(config.clone(), state.clone()).unwrap();
        assert!(external.remove_workspace(&a));
        external.save().unwrap();

        // TUI exit records progress for the open vault and saves a second time.
        session.finish();
        session.registry.save().unwrap();

        let saved = Registry::load_at(config, state).unwrap();
        assert!(saved.entries().is_empty(), "entries: {:?}", saved.entries());
        assert!(
            saved
                .state
                .vaults
                .iter()
                .all(|vault| vault.path != a.to_string_lossy()),
            "state: {:?}",
            saved.state.vaults
        );
    }

    #[test]
    fn preview_for_uses_shared_code_block_scanner() {
        let text = "    ```md\n    # Not Preview\n# Title\n````\n# Still code\n````\n@py\nprint(\"x\")\n@end\n\n正文一\n正文二\n正文三\n";
        assert_eq!(preview_for(text, "Title"), "正文一 · 正文二");
    }

    #[test]
    fn note_meta_shows_tags_and_custom_properties() {
        let mut properties = std::collections::BTreeMap::new();
        properties.insert("priority".to_string(), "P1".to_string());
        properties.insert("status".to_string(), "doing".to_string());
        let note = NoteRecord {
            abs_path: PathBuf::from("/v/a.md"),
            rel_path: PathBuf::from("a.md"),
            title: "A".to_string(),
            text: "# A\n".to_string(),
            collection: None,
            tags: vec!["期末".to_string()],
            properties,
            mtime_ms: 0,
            triggers: Vec::new(),
            required_inputs: Vec::new(),
        };
        assert_eq!(
            note_meta(&note, 3_600_000),
            "#期末 · priority=P1 status=doing · 1h"
        );
    }

    fn type_chars(app: &mut App, text: &str) {
        for ch in text.chars() {
            app.handle_key(key(KeyCode::Char(ch)));
        }
    }

    #[test]
    fn search_input_runs_vault_search_and_esc_returns_to_list() {
        let (_dir, mut app) = make_app();
        app.handle_key(key(KeyCode::Char('/')));
        assert!(app.search_input.is_some());
        type_chars(&mut app, "正文");
        app.handle_key(key(KeyCode::Enter));
        assert!(app.search_input.is_none());
        let search = app.search.as_ref().unwrap();
        assert_eq!(search.query, "正文");
        assert_eq!(search.hits.len(), 1);
        assert_eq!(search.hits[0].title, "A");
        assert_eq!(search.hits[0].matches[0].line, 5);

        // Enter opens the reader and remembers the first matched line.
        app.handle_key(key(KeyCode::Enter));
        assert_eq!(app.reader.as_ref().unwrap().pending_line, Some(5));
        // Esc from the reader returns to the search results.
        app.handle_key(key(KeyCode::Esc));
        assert!(app.reader.is_none());
        assert!(app.search.is_some());
        // Esc again closes the results and returns to the original list.
        app.handle_key(key(KeyCode::Esc));
        assert!(app.search.is_none());
        assert!(app.status.is_empty());
    }

    #[test]
    fn search_input_rejects_empty_query_and_empty_results_stay_browsable() {
        let (_dir, mut app) = make_app();
        app.handle_key(key(KeyCode::Char('/')));
        type_chars(&mut app, "   ");
        app.handle_key(key(KeyCode::Enter));
        assert!(app.search.is_none());
        assert!(app
            .search_input
            .as_ref()
            .unwrap()
            .message
            .contains("不能为空"));
        app.handle_key(key(KeyCode::Esc));
        assert!(app.search_input.is_none());

        app.handle_key(key(KeyCode::Char('/')));
        type_chars(&mut app, "不存在的词");
        app.handle_key(key(KeyCode::Enter));
        let search = app.search.as_ref().unwrap();
        assert!(search.hits.is_empty());
        // Navigation and Enter on an empty result list are no-ops.
        app.handle_key(key(KeyCode::Char('j')));
        app.handle_key(key(KeyCode::Enter));
        assert!(app.reader.is_none());
        assert!(app.search.is_some());
    }

    #[test]
    fn search_results_navigate_edit_and_reopen_query() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("vault");
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join(".notee"), "").unwrap();
        fs::write(root.join("x.md"), "# X\n关键词 一\n").unwrap();
        fs::write(root.join("y.md"), "# Y\n关键词 二\n").unwrap();
        let vault = Vault::load(&root).unwrap();
        let mut app = App::new(root.clone(), vault);

        app.handle_key(key(KeyCode::Char('/')));
        type_chars(&mut app, "关键词");
        app.handle_key(key(KeyCode::Enter));
        let search = app.search.as_ref().unwrap();
        assert_eq!(search.hits.len(), 2);
        assert_eq!(search.hits[0].rel_path, "x.md");
        app.handle_key(key(KeyCode::Char('j')));
        assert_eq!(app.search.as_ref().unwrap().selected, 1);
        match app.handle_key(key(KeyCode::Char('e'))) {
            Action::Edit(path) => assert_eq!(path, root.join("y.md")),
            other => panic!("expected Edit, got {}", matches!(other, Action::None)),
        }

        // `/` reopens the input prefilled with the previous query.
        app.handle_key(key(KeyCode::Char('/')));
        assert_eq!(app.search_input.as_ref().unwrap().query, "关键词");
        assert!(app.search.is_none());
        app.handle_key(key(KeyCode::Esc));
        assert!(app.search_input.is_none());
        assert!(app.search.is_none());
    }

    #[test]
    fn reader_scrolls_to_pending_hit_line() {
        let text = (1..=20)
            .map(|line| format!("第 {line} 行"))
            .collect::<Vec<_>>()
            .join("\n");
        let mut reader =
            ReaderState::new(PathBuf::from("/v/a.md"), "A".to_string(), text).at_line(Some(15));
        reader.ensure_layout(40);
        reader.apply_pending_line();
        assert_eq!(reader.pending_line, None);
        assert!(reader.scroll > 0);
        let layout = reader.layout.as_ref().unwrap();
        let first_visible = &layout.rows[reader.scroll];
        assert!(first_visible.line <= 15);
        assert!(first_visible.line >= 14);
    }
}
