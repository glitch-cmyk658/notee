use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::layout::{Constraint, Direction, Layout};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use ratatui::Frame;

use crate::ui::{accent_bold, draw_popup, edit_text, fit, shorten_home};
use crate::workspace::WorkspaceEntry;

use super::render::{format_age, now_ms};
use super::{
    message_style, move_sel, scroll_into, AddWorkspaceInput, MessageKind, PickerAction, PickerState,
};

impl AddWorkspaceInput {
    fn new() -> Self {
        Self {
            path: String::new(),
            message: String::new(),
        }
    }
}

impl PickerState {
    pub(super) fn new(
        prefs: super::Preferences,
        entries: Vec<WorkspaceEntry>,
        from_vault: bool,
    ) -> Self {
        Self {
            prefs,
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

    pub(super) fn set_status(&mut self, message: impl Into<String>, kind: MessageKind) {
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

    pub(super) fn set_add_error(&mut self, message: String) {
        match self.adding.as_mut() {
            Some(input) => input.message = message,
            None => self.set_status(message, MessageKind::Error),
        }
    }

    pub(super) fn handle_key(&mut self, key: KeyEvent) -> PickerAction {
        if key.modifiers.contains(KeyModifiers::CONTROL) && matches!(key.code, KeyCode::Char('c')) {
            return PickerAction::Quit;
        }
        if self.adding.is_some() {
            return self.handle_add_key(key);
        }
        let Some(key) = self.prefs.keys.translate(key) else {
            return PickerAction::None;
        };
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
                    input.message = self
                        .prefs
                        .language
                        .text("路径不能为空", "Enter a path")
                        .to_string();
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

    pub(super) fn render(&mut self, frame: &mut Frame) {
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
        let heading = self
            .prefs
            .language
            .text("NoteE · 工作区", "NoteE · Workspaces");
        let count = localized!(
            self.prefs.language,
            "{} 个工作区 ",
            "Total: {} ",
            self.entries.len()
        );
        let gap = width_px.saturating_sub(1 + crate::ui::width(heading) + crate::ui::width(&count));
        frame.render_widget(
            Paragraph::new(Line::from(vec![
                Span::raw(" "),
                Span::styled(heading, accent_bold(self.prefs.theme.accent)),
                Span::raw(" ".repeat(gap)),
                Span::styled(count, Style::default().fg(self.prefs.theme.muted)),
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
            lines.push(Line::from(Span::styled(
                self.prefs
                    .language
                    .text("  还没有登记工作区", "  No workspaces yet"),
                Style::default().fg(self.prefs.theme.muted),
            )));
            lines.push(Line::from(Span::styled(
                localized!(
                    self.prefs.language,
                    "  按 {} 新建/添加工作区",
                    "  Press {} to add a workspace",
                    self.prefs.keys.get('a')
                ),
                Style::default().fg(self.prefs.theme.muted),
            )));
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
                    Style::default().bg(self.prefs.theme.selected_bg)
                } else {
                    Style::default()
                };
                let meta = match (entry.notes, entry.collections) {
                    (Some(notes), Some(collections)) => localized!(
                        self.prefs.language,
                        "{notes} 篇 · {collections} 合集",
                        "Notes: {notes} · Collections: {collections}"
                    ),
                    _ => self
                        .prefs
                        .language
                        .text("未统计", "No counts yet")
                        .to_string(),
                };
                let path_text = shorten_home(&entry.path);
                let head = format!(
                    "{}{}  {}",
                    if selected { "▶ " } else { "  " },
                    path_text,
                    meta
                );
                let style = if !entry.valid {
                    bg.fg(self.prefs.theme.error)
                } else if selected {
                    accent_bold(self.prefs.theme.accent).bg(self.prefs.theme.selected_bg)
                } else {
                    Style::default().add_modifier(Modifier::BOLD)
                };
                lines.push(Line::from(Span::styled(fit(&head, width_px), style)));
                let detail = if !entry.valid {
                    self.prefs
                        .language
                        .text("  目录不存在或已移动", "  Directory missing or moved")
                        .to_string()
                } else if entry.last_opened_ms == 0 {
                    self.prefs
                        .language
                        .text("  还没打开过", "  Never opened")
                        .to_string()
                } else {
                    let age = format_age(self.prefs.language, entry.last_opened_ms as u128, now);
                    let opened = if now.saturating_sub(entry.last_opened_ms as u128) < 60_000 {
                        self.prefs
                            .language
                            .text("上次打开 刚刚", "Opened just now")
                            .into()
                    } else {
                        localized!(self.prefs.language, "上次打开 {age} 前", "Opened {age} ago")
                    };
                    match entry.last_collection.as_deref() {
                        Some("") => localized!(
                            self.prefs.language,
                            "  {opened} · 未收纳",
                            "  {opened} · No collection"
                        ),
                        Some(name) if !name.is_empty() => localized!(
                            self.prefs.language,
                            "  {opened} · 合集 {name}",
                            "  {opened} · Collection {name}"
                        ),
                        _ => format!("  {opened}"),
                    }
                };
                lines.push(Line::from(Span::styled(
                    fit(&detail, width_px),
                    if entry.valid {
                        bg.fg(self.prefs.theme.secondary)
                    } else {
                        bg.fg(self.prefs.theme.error)
                    },
                )));
            }
        }
        frame.render_widget(Paragraph::new(lines), body);

        let (text, style) = if self.status.is_empty() {
            (
                localized!(
                    self.prefs.language,
                    " NoteE · 工作区 · {} 个",
                    " NoteE · Workspaces · {}",
                    self.entries.len()
                ),
                Style::default().fg(self.prefs.theme.muted),
            )
        } else {
            (
                self.status.clone(),
                message_style(self.prefs.theme, self.status_kind),
            )
        };
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(fit(&text, width_px), style))),
            chunks[2],
        );
        let extra = if self.from_vault {
            self.prefs.language.text("  Esc 返回", "  Esc Back")
        } else {
            &localized!(
                self.prefs.language,
                "  {} 退出",
                "  {} Quit",
                self.prefs.keys.get('q')
            )
        };
        let help = localized!(
            self.prefs.language,
            "{}/{} 选择  Enter 打开  {} 新建/添加工作区{extra}",
            "{}/{} Select  Enter Open  {} Add workspace{extra}",
            self.prefs.keys.get('j'),
            self.prefs.keys.get('k'),
            self.prefs.keys.get('a')
        );
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(
                fit(&format!(" {help}"), width_px),
                Style::default().fg(self.prefs.theme.muted),
            ))),
            chunks[3],
        );

        if let Some(input) = &self.adding {
            let area = frame.area();
            let width = area.width.saturating_sub(6).clamp(40, 72).min(area.width);
            let inner = width.saturating_sub(2) as usize;
            let mut lines = vec![
                Line::from(Span::styled(
                    fit(
                        self.prefs.language.text(
                            " 目录路径（支持 ~；不存在会自动创建并加 .notee）：",
                            " Path (~ supported, creates directory and .notee if missing)",
                        ),
                        inner,
                    ),
                    Style::default().fg(self.prefs.theme.muted),
                )),
                Line::from(Span::styled(
                    fit(&format!("  {}▏", input.path), inner),
                    accent_bold(self.prefs.theme.warning),
                )),
            ];
            if !input.message.is_empty() {
                lines.push(Line::from(Span::styled(
                    fit(&format!(" {}", input.message), inner),
                    Style::default().fg(self.prefs.theme.error),
                )));
            }
            lines.push(Line::from(Span::styled(
                fit(
                    self.prefs
                        .language
                        .text(" Enter 确认 · Esc 取消", " Enter Confirm · Esc Cancel"),
                    inner,
                ),
                Style::default().fg(self.prefs.theme.muted),
            )));
            let height = (lines.len() as u16 + 2).min(area.height);
            draw_popup(
                frame,
                self.prefs.theme.popup_bg,
                width,
                height,
                self.prefs
                    .language
                    .text(" 新建 / 添加工作区 ", " Add workspace "),
                lines,
            );
        }
    }
}
