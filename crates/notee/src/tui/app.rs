use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use notee_core::vault::NoteRecord;
use notee_core::{list_triggers, NoteeError, TriggerInfo, Vault};

use crate::note_file;
use crate::ui::{edit_text, relative_to};

use super::render::{note_collection, ui_plain};
use super::{
    move_sel, Action, App, CollectionInput, MessageKind, NoteInput, ReaderState, SearchInput,
    SearchState, Tab, TriggerPicker,
};

impl App {
    pub(super) fn new(prefs: super::Preferences, root: PathBuf, vault: Vault) -> Self {
        let parse_warnings = vault.warnings().to_vec();
        let mut app = Self {
            prefs,
            root,
            vault,
            parse_warnings,
            tabs: Vec::new(),
            tab: 0,
            agenda: None,
            reports: None,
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

    pub(super) fn parse_warning_status(&self) -> Option<String> {
        let first = self.parse_warnings.first()?;
        if self.parse_warnings.len() > 1 {
            Some(localized!(
                self.prefs.language,
                "笔记解析警告：{first}（共 {} 条）",
                "Note parse warnings: {first} ({} total)",
                self.parse_warnings.len()
            ))
        } else {
            Some(localized!(
                self.prefs.language,
                "笔记解析警告：{first}",
                "Note parse warning: {first}"
            ))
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
                self.collection_warning = Some(localized!(
                    self.prefs.language,
                    "合集清单读取失败：{error}",
                    "Failed to read collections: {error}"
                ));
            }
        }
    }

    pub(super) fn rebuild_tabs(&mut self) {
        self.refresh_declared_collections();
        let previous = self.tabs.get(self.tab).map(|tab| tab.collection.clone());
        let mut names: BTreeSet<String> = self
            .vault
            .notes()
            .iter()
            .filter_map(|note| note_collection(note).map(str::to_owned))
            .collect();
        names.extend(self.declared_collections.iter().cloned());
        // The synthetic tab has no collection key. Never reserve a translated name.
        let inbox = crate::language::inbox_label(
            self.prefs.language.text("未收纳", "[Inbox]"),
            |label| names.contains(label),
        );
        let mut tabs: Vec<Tab> = names
            .into_iter()
            .map(|name| Tab {
                collection: Some(name.clone()),
                name,
            })
            .collect();
        tabs.push(Tab {
            name: inbox,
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

    fn collection_indices(&self) -> Vec<usize> {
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
        indices
    }

    fn refresh_visible(&mut self, preserve: Option<&Path>) {
        self.visible = match &self.agenda {
            Some(view) => view.indices(self.vault.notes()),
            None => self.collection_indices(),
        };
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

    pub(super) fn selected_note(&self) -> Option<&NoteRecord> {
        self.visible
            .get(self.selected)
            .and_then(|&index| self.vault.notes().get(index))
    }

    pub(super) fn set_status(&mut self, message: impl Into<String>, kind: MessageKind) {
        self.status = message.into();
        self.status_kind = kind;
    }

    pub(super) fn clear_status(&mut self) {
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

    pub(super) fn select_tab(&mut self, next: usize) {
        if next < self.tabs.len() {
            self.tab = next;
            self.selected = 0;
            self.list_scroll = 0;
            self.clear_status();
            self.refresh_visible(None);
        }
    }

    pub(super) fn notes_count(&self) -> usize {
        self.vault.notes().len()
    }

    pub(super) fn collections_count(&self) -> usize {
        self.tabs.len().saturating_sub(1)
    }

    pub(super) fn current_collection_key(&self) -> String {
        self.tabs
            .get(self.tab)
            .and_then(|tab| tab.collection.clone())
            .unwrap_or_default()
    }

    pub(super) fn restore_collection(&mut self, key: Option<&str>) {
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

    pub(super) fn update_agenda_date(&mut self, today: String) {
        if let Some(view) = &mut self.agenda {
            if view.today != today {
                view.today = today;
                let path = self.selected_note().map(|n| n.abs_path.clone());
                self.refresh_visible(path.as_deref());
            }
        }
    }

    fn change_agenda(&mut self, close: bool) {
        let mut preserve = None;
        if close {
            preserve = self.agenda.take().and_then(|view| view.return_to);
        } else if let Some(view) = &mut self.agenda {
            view.all = !view.all;
        } else {
            self.agenda = Some(super::agenda::Agenda {
                today: super::agenda::today(),
                all: false,
                return_to: self.selected_note().map(|n| n.abs_path.clone()),
            });
        }
        self.selected = 0;
        self.list_scroll = 0;
        self.refresh_visible(preserve.as_deref());
        self.clear_status();
    }

    pub(super) fn handle_key(&mut self, key: KeyEvent) -> Action {
        if self.reader.as_ref().is_some_and(|r| r.run.is_some()) {
            return self.handle_run(key);
        }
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
        let Some(key) = self.prefs.keys.translate(key) else {
            return Action::None;
        };
        if self.reports.is_some() && self.reader.is_none() {
            self.handle_reports(key.code);
            return Action::None;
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
        if self.agenda.is_some() {
            match key.code {
                KeyCode::Esc | KeyCode::Char('q') => self.change_agenda(true),
                KeyCode::Char('h' | 'l' | 'A')
                | KeyCode::Left
                | KeyCode::Right
                | KeyCode::Tab
                | KeyCode::BackTab => self.change_agenda(false),
                KeyCode::Char('r') => self.reload_after_edit(),
                KeyCode::Char('n' | 'c' | '/') => {}
                _ => return self.handle_list_key(key),
            }
            return Action::None;
        }
        self.handle_list_key(key)
    }

    fn handle_list_key(&mut self, key: KeyEvent) -> Action {
        match key.code {
            KeyCode::Char('P') if self.agenda.is_none() => {
                self.open_reports();
                Action::None
            }
            KeyCode::Char('A') => {
                self.change_agenda(false);
                Action::None
            }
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
                    input.message = self
                        .prefs
                        .language
                        .text("搜索词不能为空", "Enter a search term")
                        .to_string();
                    self.search_input = Some(input);
                    return Action::None;
                }
                match super::search::search(self.prefs.language, &self.vault, &query) {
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
                        input.message = error;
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
                            localized!(
                                self.prefs.language,
                                "笔记不存在：{}",
                                "Note missing: {}",
                                hit.rel_path
                            ),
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
            notee_core::collections::normalize_collection_name_in(raw, self.prefs.language)?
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
            localized!(
                self.prefs.language,
                "合集已存在，已切换到：{name}",
                "Switched to existing collection: {name}"
            )
        } else {
            localized!(
                self.prefs.language,
                "已创建合集：{name}（按 {} 新建笔记）",
                "Created collection: {name} (press {} for a new note)",
                self.prefs.keys.get('n')
            )
        };
        self.set_status(message, MessageKind::Info);
        Ok(())
    }

    fn create_note_from_title(&mut self, title: &str) -> Result<(), NoteeError> {
        let collection = self
            .tabs
            .get(self.tab)
            .and_then(|tab| tab.collection.clone());
        let path = note_file::create_note(
            self.prefs.language,
            &self.root,
            title,
            collection.as_deref(),
        )?;
        let vault = Vault::load(&self.root)?;
        self.replace_vault(vault);
        self.rebuild_tabs();
        self.refresh_visible(Some(&path));
        let rel = relative_to(&self.root, &path);
        self.set_status(
            localized!(
                self.prefs.language,
                "已创建笔记：{rel}",
                "Created note: {rel}"
            ),
            MessageKind::Info,
        );
        Ok(())
    }

    fn trigger_entries(&self) -> Result<(Vec<TriggerInfo>, Vec<String>), NoteeError> {
        let list = list_triggers(&self.root, notee_core::now_ms())?;
        Ok((list.triggers, list.warnings))
    }

    fn show_trigger_warning(&mut self, warnings: &[String]) {
        if let Some(warning) = warnings.first() {
            self.set_status(
                localized!(
                    self.prefs.language,
                    "触发器警告：{warning}",
                    "Trigger warning: {warning}"
                ),
                MessageKind::Warn,
            );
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
            Err(error) => self.set_status(
                localized!(
                    self.prefs.language,
                    "读取触发器失败：{error}",
                    "Failed to read triggers: {error}"
                ),
                MessageKind::Error,
            ),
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
                Err(error) => self.set_status(
                    localized!(
                        self.prefs.language,
                        "读取触发器失败：{error}",
                        "Failed to read triggers: {error}"
                    ),
                    MessageKind::Error,
                ),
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
            None => self.set_status(
                localized!(
                    self.prefs.language,
                    "笔记不存在：{}",
                    "Note missing: {}",
                    info.note
                ),
                MessageKind::Error,
            ),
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
            KeyCode::Enter => {
                if let Some(reader) = &mut self.reader {
                    if let Some(start) = reader.preview.position() {
                        reader.scroll = start;
                        self.clear_status();
                    }
                }
                Action::None
            }
            KeyCode::Char('r') => {
                if let Some(reader) = &mut self.reader {
                    reader.preview = Default::default();
                    reader.layout = None;
                    self.clear_status();
                }
                Action::None
            }
            KeyCode::Char('R') => {
                self.start_run();
                Action::None
            }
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

    pub(super) fn reload_after_edit(&mut self) {
        let selected_path = self.selected_note().map(|note| note.abs_path.clone());
        let reader_snapshot = self
            .reader
            .as_ref()
            .map(|reader| (reader.path.clone(), reader.scroll));
        match Vault::load(&self.root) {
            Ok(vault) => self.replace_vault(vault),
            Err(error) => {
                self.set_status(
                    localized!(
                        self.prefs.language,
                        "重新加载笔记库失败：{error}",
                        "Failed to reload vault: {error}"
                    ),
                    MessageKind::Error,
                );
                return;
            }
        }
        self.rebuild_tabs();
        self.refresh_visible(selected_path.as_deref());
        if let Some(query) = self.search.as_ref().map(|state| state.query.clone()) {
            match super::search::search(self.prefs.language, &self.vault, &query) {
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
        self.set_status(
            self.prefs.language.text("已重新加载", "Reloaded"),
            MessageKind::Info,
        );
    }

    fn report_missing_note(&mut self, path: &Path, was_reader: bool) {
        if path.exists() {
            let warning = self.warning_status().unwrap_or_else(|| {
                self.prefs
                    .language
                    .text("笔记解析失败，已跳过", "Could not parse note, skipped")
                    .to_string()
            });
            self.set_status(warning, MessageKind::Warn);
        } else if was_reader {
            self.set_status(
                self.prefs
                    .language
                    .text("笔记已被删除，已返回列表", "Note deleted, returned to list"),
                MessageKind::Warn,
            );
        } else {
            self.set_status(
                self.prefs.language.text(
                    "笔记已被删除，已从列表移除",
                    "Deleted note removed from list",
                ),
                MessageKind::Warn,
            );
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
            self.set_status(
                self.prefs
                    .language
                    .text("整篇笔记已全部显示，无需滚动", "Entire note visible"),
                MessageKind::Info,
            );
            return;
        }
        let current = current.min(max_scroll);
        let next = (current as isize + delta).clamp(0, max_scroll as isize) as usize;
        if next == current {
            self.set_status(
                if delta > 0 {
                    self.prefs.language.text("已到底部", "At bottom")
                } else {
                    self.prefs.language.text("已在顶部", "At top")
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
        if self.reports.is_some() {
            self.clear_status();
            return;
        }
        if let Some(note_index) = self
            .vault
            .notes()
            .iter()
            .position(|note| note.abs_path == reader.path)
        {
            if self.agenda.is_none() && !self.visible.contains(&note_index) {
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
}
