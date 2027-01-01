use std::collections::BTreeSet;
use std::path::PathBuf;

use notee_core::{parse_links, LinkOccurrence, SearchHit, TriggerInfo, Vault};
use ratatui::style::Style;
type Preferences = std::rc::Rc<crate::settings::Tui>;

use crate::highlight::{build_reader_layout, ReaderLayout};
use crate::workspace::{Registry, WorkspaceEntry};

mod agenda;
mod app;
mod execution;
mod picker;
mod preview;
pub(crate) mod render;
mod reports;
mod search;
mod session;
#[cfg(test)]
mod tests;

pub use session::run;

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

fn message_style(theme: crate::settings::Theme, kind: MessageKind) -> Style {
    match kind {
        MessageKind::Info => Style::default().fg(theme.secondary),
        MessageKind::Warn => Style::default().fg(theme.warning),
        MessageKind::Error => Style::default().fg(theme.error),
    }
}

struct ReaderState {
    run: Option<execution::Dialog>,
    preview: preview::Panel,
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
            run: None,
            preview: preview::Panel::default(),
            occurrences,
            scroll: 0,
            layout: None,
            pending_line: None,
        }
    }

    fn ensure_layout(&mut self, width: usize) {
        if self.layout.as_ref().map(|l| l.width) != Some(width) {
            let mut layout = build_reader_layout(&self.text, width, &self.occurrences);
            self.preview.append(&mut layout);
            self.layout = Some(layout);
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
    prefs: Preferences,
    root: PathBuf,
    vault: Vault,
    parse_warnings: Vec<String>,
    tabs: Vec<Tab>,
    tab: usize,
    agenda: Option<agenda::Agenda>,
    reports: Option<reports::Center>,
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

struct PickerState {
    prefs: Preferences,
    entries: Vec<WorkspaceEntry>,
    selected: usize,
    scroll: usize,
    from_vault: bool,
    adding: Option<AddWorkspaceInput>,
    status: String,
    status_kind: MessageKind,
    body_height: usize,
}

#[derive(Clone, Copy)]
enum Active {
    Vault,
    Picker,
}

struct Session {
    prefs: Preferences,
    registry: Registry,
    vault: Option<App>,
    picker: Option<PickerState>,
    active: Active,
}
