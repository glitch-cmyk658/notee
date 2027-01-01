use std::time::{SystemTime, UNIX_EPOCH};

use crossterm::event::KeyEvent;
use notee_core::markdown::content_lines;
use notee_core::vault::NoteRecord;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use ratatui::Frame;

use crate::highlight::RowPiece;
use crate::ui::{accent_bold, draw_popup, fit, relative_to, shorten_home, width};

use super::{message_style, scroll_into, App, MessageKind, Tab, CARD_HEIGHT};

// The cursor is always at the end, including when revising long filters.
pub(crate) fn search_line(query: &str, inner: usize) -> String {
    if width(query) + 3 <= inner {
        return format!("  {query}▏");
    }
    let mut start = query.len();
    for (idx, _) in query.char_indices().rev() {
        if width(&query[idx..]) + 2 > inner {
            break;
        }
        start = idx;
    }
    fit(&format!("…{}▏", &query[start..]), inner)
}

/// Render the collection tab bar. When the collections do not fit in
/// `max_width` columns, keep the selected tab visible, scroll the neighbouring
/// tabs around it and mark hidden sides with `…`. A single tab name wider than
/// the whole row is truncated with [`fit`].
pub(super) fn tab_line(
    theme: crate::settings::Theme,
    tabs: &[Tab],
    selected: usize,
    max_width: usize,
) -> Line<'static> {
    if tabs.is_empty() || max_width == 0 {
        return Line::from("");
    }
    let selected = selected.min(tabs.len() - 1);
    let labels: Vec<String> = tabs.iter().map(|tab| format!(" {} ", tab.name)).collect();
    let widths: Vec<usize> = labels.iter().map(|label| width(label)).collect();
    let style_for = |index: usize| {
        if index == selected {
            accent_bold(theme.accent).add_modifier(Modifier::UNDERLINED)
        } else {
            Style::default()
                .fg(theme.muted)
                .add_modifier(Modifier::UNDERLINED)
        }
    };

    // Leading space + ` name ` labels separated by two spaces.
    let total = 1 + widths.iter().sum::<usize>() + 2 * (tabs.len() - 1);
    if total <= max_width {
        let mut spans = vec![Span::raw(" ")];
        for (index, label) in labels.iter().enumerate() {
            if index > 0 {
                spans.push(Span::raw("  "));
            }
            spans.push(Span::styled(label.clone(), style_for(index)));
        }
        return Line::from(spans);
    }

    // Keep the selected tab whole if it fits; otherwise truncate just that tab.
    if widths[selected] + 1 > max_width {
        return Line::from(Span::styled(
            fit(&labels[selected], max_width),
            style_for(selected),
        ));
    }

    let row_width =
        |left: usize, right: usize, left_ellipsis: bool, right_ellipsis: bool| -> usize {
            let count =
                (right - left + 1) + usize::from(left_ellipsis) + usize::from(right_ellipsis);
            let content = widths[left..=right].iter().sum::<usize>()
                + usize::from(left_ellipsis)
                + usize::from(right_ellipsis);
            1 + content + 2 * count.saturating_sub(1)
        };

    let mut left = selected;
    let mut right = selected;
    loop {
        let mut progressed = false;
        if right + 1 < tabs.len() {
            let next_right = right + 1;
            if row_width(left, next_right, left > 0, next_right + 1 < tabs.len()) <= max_width {
                right = next_right;
                progressed = true;
            }
        }
        if left > 0 {
            let next_left = left - 1;
            if row_width(next_left, right, next_left > 0, right + 1 < tabs.len()) <= max_width {
                left = next_left;
                progressed = true;
            }
        }
        if !progressed {
            break;
        }
    }

    let mut spans = vec![Span::raw(" ")];
    if left > 0 {
        spans.push(Span::raw("…"));
        spans.push(Span::raw("  "));
    }
    for (offset, index) in (left..=right).enumerate() {
        if offset > 0 {
            spans.push(Span::raw("  "));
        }
        spans.push(Span::styled(labels[index].clone(), style_for(index)));
    }
    if right + 1 < tabs.len() {
        spans.push(Span::raw("  "));
        spans.push(Span::raw("…"));
    }
    Line::from(spans)
}

impl App {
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
        self.body_height = chunks[1].height.max(1) as usize;
        if self.reader.is_some() {
            self.render_reader(frame, chunks[0], chunks[1], chunks[2], chunks[3]);
            self.render_run(frame);
        } else if self.reports.is_some() {
            self.render_reports(frame, chunks[0], chunks[1], chunks[2], chunks[3]);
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
            Line::from(Span::styled(
                self.prefs
                    .language
                    .text(" 关键词或筛选条件：", " Keywords or filters"),
                Style::default().fg(self.prefs.theme.secondary),
            )),
            Line::from(Span::styled(
                search_line(&input.query, inner),
                accent_bold(self.prefs.theme.warning),
            )),
            Line::from(Span::styled(
                fit(
                    self.prefs.language.text(
                        " 关键词全部匹配，忽略大小写 · 属性值精确匹配",
                        " All keywords, case-insensitive · Exact property values",
                    ),
                    inner,
                ),
                Style::default().fg(self.prefs.theme.muted),
            )),
        ];
        lines.push(Line::from(Span::styled(
            fit(
                self.prefs.language.text(
                    " 示例：tag:工作 collection:项目 status:todo 会议",
                    " Example: tag:work collection:Projects status:todo meeting",
                ),
                inner,
            ),
            Style::default().fg(self.prefs.theme.muted),
        )));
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
                    .text(" Enter 搜索 · Esc 取消", " Enter Search · Esc Cancel"),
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
            self.prefs.language.text(" 全文搜索 ", " Search notes "),
            lines,
        );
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
            Some(name) => localized!(
                self.prefs.language,
                "将放入合集：{name}",
                "Collection: {name}"
            ),
            None => self
                .prefs
                .language
                .text("将放入未收纳", "Save without a collection")
                .to_string(),
        };
        let mut lines = vec![
            Line::from(Span::styled(
                self.prefs.language.text(" 标题：", " Title"),
                Style::default().fg(self.prefs.theme.secondary),
            )),
            Line::from(Span::styled(
                fit(&format!("  {}▏", input.title), inner),
                accent_bold(self.prefs.theme.warning),
            )),
            Line::from(Span::styled(
                fit(&format!(" {target}"), inner),
                Style::default().fg(self.prefs.theme.muted),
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
                    .text(" Enter 创建 · Esc 取消", " Enter Create · Esc Cancel"),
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
            self.prefs.language.text(" 新建笔记 ", " New note "),
            lines,
        );
    }

    fn render_collection_input(&self, frame: &mut Frame) {
        let Some(input) = &self.collection_input else {
            return;
        };
        let area = frame.area();
        let width = area.width.saturating_sub(6).clamp(40, 72).min(area.width);
        let inner = width.saturating_sub(2) as usize;
        let mut lines = vec![
            Line::from(Span::styled(
                self.prefs.language.text(" 合集名：", " Collection name"),
                Style::default().fg(self.prefs.theme.secondary),
            )),
            Line::from(Span::styled(
                fit(&format!("  {}▏", input.name), inner),
                accent_bold(self.prefs.theme.warning),
            )),
            Line::from(Span::styled(
                fit(
                    &localized!(
                        self.prefs.language,
                        " 空合集也会保留，创建后按 {} 新建笔记",
                        " Empty collections are kept. Press {} to add a note",
                        self.prefs.keys.get('n')
                    ),
                    inner,
                ),
                Style::default().fg(self.prefs.theme.muted),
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
                    .text(" Enter 创建 · Esc 取消", " Enter Create · Esc Cancel"),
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
            self.prefs.language.text(" 新建合集 ", " New collection "),
            lines,
        );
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
        let status_width = picker
            .entries
            .iter()
            .map(|info| {
                crate::ui::width(crate::language::trigger_status_label(
                    &info.status,
                    self.prefs.language,
                ))
            })
            .max()
            .unwrap_or(0);
        let mut lines = Vec::new();
        if picker.entries.is_empty() {
            lines.push(Line::from(Span::styled(
                fit(
                    self.prefs
                        .language
                        .text("  （暂无 @trigger）", "  (No @trigger entries)"),
                    inner,
                ),
                Style::default().fg(self.prefs.theme.muted),
            )));
        }
        for (pos, info) in picker.entries.iter().enumerate().skip(start).take(max_rows) {
            let active = pos == selected;
            let title = if info.title.trim().is_empty() {
                &info.note
            } else {
                &info.title
            };
            let status = crate::language::trigger_status_label(&info.status, self.prefs.language);
            let status_pad = " ".repeat(status_width.saturating_sub(crate::ui::width(status)));
            let text = format!(
                "{}{}  {status}{status_pad}  {}  [{}]",
                if active { "▶ " } else { "  " },
                info.next_run.as_deref().unwrap_or("—"),
                title,
                info.trigger
            );
            let style = if active {
                accent_bold(self.prefs.theme.accent).bg(self.prefs.theme.selected_bg)
            } else {
                Style::default()
            };
            lines.push(Line::from(Span::styled(fit(&text, inner), style)));
        }
        if let Some(info) = picker.entries.get(selected) {
            let mut detail = localized!(self.prefs.language, " 笔记：{}", " Note: {}", info.note);
            if let Some(message) = &info.message {
                detail.push_str(" · ");
                detail.push_str(message);
            }
            let style = if info.message.is_some() {
                Style::default().fg(self.prefs.theme.warning)
            } else {
                Style::default().fg(self.prefs.theme.muted)
            };
            lines.push(Line::from(Span::styled(fit(&detail, inner), style)));
        }
        let full_title = localized!(
            self.prefs.language,
            " 触发器 · {}/{} 选择 · Enter 打开 · {} 刷新 · Esc 关闭 ",
            " Triggers · {}/{} Select · Enter Open · {} Refresh · Esc Close ",
            self.prefs.keys.get('j'),
            self.prefs.keys.get('k'),
            self.prefs.keys.get('r')
        );
        let compact_title = localized!(
            self.prefs.language,
            " 触发器 · {}/{} 选择 · Enter 打开 · Esc 关闭 ",
            " Triggers · {}/{} Select · Enter Open · Esc Close ",
            self.prefs.keys.get('j'),
            self.prefs.keys.get('k')
        );
        let title = if crate::ui::width(&full_title) <= inner {
            full_title
        } else {
            compact_title
        };
        draw_popup(
            frame,
            self.prefs.theme.popup_bg,
            width,
            height,
            &title,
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
        if self.agenda.is_some() {
            self.update_agenda_date(super::agenda::today());
        }
        let header_line = if let Some(view) = &self.agenda {
            let tabs = if view.all {
                self.prefs
                    .language
                    .text("今日   [全部待办]", "Today   [All tasks]")
            } else {
                self.prefs
                    .language
                    .text("[今日]   全部待办", "[Today]   All tasks")
            };
            Line::styled(
                localized!(
                    self.prefs.language,
                    " {tabs} · {} 项 · {}",
                    " {tabs} · Tasks: {} · {}",
                    self.visible.len(),
                    view.today
                ),
                Style::default()
                    .fg(self.prefs.theme.accent)
                    .add_modifier(Modifier::BOLD),
            )
        } else {
            tab_line(
                self.prefs.theme,
                &self.tabs,
                self.tab,
                header.width as usize,
            )
        };
        frame.render_widget(Paragraph::new(header_line), header);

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
            let hint = if let Some(view) = &self.agenda {
                if view.all {
                    self.prefs
                        .language
                        .text(
                            "  暂无待办 · @property status=\"todo\"",
                            "  No tasks · @property status=\"todo\"",
                        )
                        .to_owned()
                } else {
                    self.prefs
                        .language
                        .text(
                            "  没有逾期或今天到期的任务",
                            "  No tasks overdue or due today",
                        )
                        .to_owned()
                }
            } else if self
                .tabs
                .get(self.tab)
                .is_some_and(|tab| tab.collection.is_some())
            {
                localized!(
                    self.prefs.language,
                    "  这个合集里还没有笔记（按 {} 新建）",
                    "  Empty collection (press {} for a new note)",
                    self.prefs.keys.get('n')
                )
            } else {
                localized!(
                    self.prefs.language,
                    "  未收纳里还没有笔记（按 {} 新建）",
                    "  No unfiled notes (press {} for a new note)",
                    self.prefs.keys.get('n')
                )
            };
            lines.push(Line::from(Span::styled(
                hint,
                Style::default().fg(self.prefs.theme.muted),
            )));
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
                    Style::default().bg(self.prefs.theme.selected_bg)
                } else {
                    Style::default()
                };
                let meta = if self.agenda.is_some() {
                    String::new()
                } else {
                    note_meta(self.prefs.language, note, now)
                };
                let title = fit(&note.title, width_px.saturating_sub(2 + width(&meta) + 1));
                let head = format!("{}{}  {}", if selected { "▶ " } else { "  " }, title, meta);
                let head_style = if selected {
                    bg.fg(self.prefs.theme.accent)
                } else {
                    Style::default().add_modifier(Modifier::BOLD)
                };
                lines.push(Line::from(Span::styled(fit(&head, width_px), head_style)));
                let preview = match &self.agenda {
                    Some(view) => format!("  {}", view.meta(self.prefs.language, note)),
                    None => format!(
                        "  {}",
                        preview_for(self.prefs.language, &note.text, &note.title)
                    ),
                };
                lines.push(Line::from(Span::styled(
                    fit(&preview, width_px),
                    bg.fg(self.prefs.theme.secondary),
                )));
                lines.push(Line::from(Span::styled(" ".repeat(width_px), bg)));
            }
        }
        frame.render_widget(Paragraph::new(lines), body);

        let (text, style) = if !self.status.is_empty() {
            (
                self.status.clone(),
                message_style(self.prefs.theme, self.status_kind),
            )
        } else {
            (
                self.default_list_status(),
                Style::default().fg(self.prefs.theme.muted),
            )
        };
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(fit(&text, width_px), style))),
            status_area,
        );
        let keys = &self.prefs.keys;
        let fits = |text: &str| width(text) < width_px;
        let help = if self.agenda.is_some() {
            let full = localized!(
                self.prefs.language,
                "←/→ 切换 ↑/↓ 选择 Enter 阅读 {} 编辑 {} 刷新 Esc 返回合集",
                "←/→ Switch ↑/↓ Select Enter Read {} Edit {} Refresh Esc Back",
                keys.get('e'),
                keys.get('r')
            );
            let compact = localized!(
                self.prefs.language,
                "↑/↓ 选择 Enter 阅读 {} 编辑 Esc 返回合集",
                "↑/↓ Select Enter Read {} Edit Esc Back",
                keys.get('e')
            );
            if fits(&full) {
                full
            } else {
                compact
            }
        } else {
            let reports = keys
                .optional_key('P')
                .map(|key| localized!(self.prefs.language, "{key} 报告 ", "{key} Reports "))
                .unwrap_or_default();
            let agenda = keys
                .optional_key('A')
                .map(|key| localized!(self.prefs.language, "{key} 今日/待办 ", "{key} Agenda "))
                .unwrap_or_default();
            let full = localized!(self.prefs.language,
                "{} 搜索 {agenda}{reports}←/→ 合集 {}/{} 选择 Enter 阅读 {} 编辑 {} 新建 {} 新合集 {} 触发器 {} 工作区 {} 退出",
                "{} Search {agenda}{reports}←/→ Tabs {}/{} Select Enter Read {} Edit {} New {} Collection {} Triggers {} Workspaces {} Quit",
                keys.get('/'), keys.get('j'), keys.get('k'), keys.get('e'), keys.get('n'), keys.get('c'), keys.get('t'), keys.get('w'), keys.get('q'));
            let short = localized!(
                self.prefs.language,
                "{} 搜索 {agenda}{reports}←/→ 合集 Enter 阅读 {} 编辑 {} 新建 {} 工作区 {} 退出",
                "{} Search {agenda}{reports}←/→ Tabs Enter Read {} Edit {} New {} Workspaces {} Quit",
                keys.get('/'),
                keys.get('e'),
                keys.get('n'),
                keys.get('w'),
                keys.get('q')
            );
            let medium = localized!(
                self.prefs.language,
                "{} 搜索 {agenda}{reports}Enter 阅读 {} 编辑 {} 新建 {} 退出",
                "{} Search {agenda}{reports}Enter Read {} Edit {} New {} Quit",
                keys.get('/'),
                keys.get('e'),
                keys.get('n'),
                keys.get('q')
            );
            let core = localized!(
                self.prefs.language,
                "{} 搜索 {} 编辑 {} 新建 {} 退出",
                "{} Search {} Edit {} New {} Quit",
                keys.get('/'),
                keys.get('e'),
                keys.get('n'),
                keys.get('q')
            );
            if fits(&full) {
                full
            } else if fits(&short) {
                short
            } else if fits(&medium) {
                medium
            } else {
                core
            }
        };
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(
                fit(&format!(" {help}"), width_px),
                Style::default().fg(self.prefs.theme.muted),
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
        let header_line = localized!(
            self.prefs.language,
            " 搜索：{} · {} 篇匹配",
            " Search: {} · Matches: {}",
            search.query,
            search.hits.len()
        );
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(
                fit(&header_line, header.width as usize),
                accent_bold(self.prefs.theme.accent),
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
                localized!(
                    self.prefs.language,
                    "  没有匹配的笔记（按 {} 改搜索词，Esc 返回列表）",
                    "  No matches ({} Change search, Esc Back)",
                    self.prefs.keys.get('/')
                ),
                Style::default().fg(self.prefs.theme.muted),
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
                    Style::default().bg(self.prefs.theme.selected_bg)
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
                    bg.fg(self.prefs.theme.accent)
                } else {
                    Style::default().add_modifier(Modifier::BOLD)
                };
                lines.push(Line::from(Span::styled(fit(&head, width_px), head_style)));
                let snippet = match hit.matches.first() {
                    Some(first) if hit.matches.len() > 1 => localized!(
                        self.prefs.language,
                        "  L{}: {}（共 {} 行）",
                        "  L{}: {} ({} matching lines)",
                        first.line,
                        first.text,
                        hit.matches.len()
                    ),
                    Some(first) => format!("  L{}: {}", first.line, first.text),
                    None => self
                        .prefs
                        .language
                        .text(
                            "  （匹配标题/文件名/元数据）",
                            "  (Title, file name or metadata match)",
                        )
                        .to_string(),
                };
                lines.push(Line::from(Span::styled(
                    fit(&snippet, width_px),
                    bg.fg(self.prefs.theme.secondary),
                )));
                lines.push(Line::from(Span::styled(" ".repeat(width_px), bg)));
            }
        }
        frame.render_widget(Paragraph::new(lines), body);

        let (text, style) = if !self.status.is_empty() {
            (
                self.status.clone(),
                message_style(self.prefs.theme, self.status_kind),
            )
        } else if let Some(hit) = search.hits.get(search.selected) {
            (
                localized!(
                    self.prefs.language,
                    " 搜索「{}」· {}/{} · {}",
                    " Search “{}” · {}/{} · {}",
                    search.query,
                    search.selected + 1,
                    search.hits.len(),
                    hit.rel_path
                ),
                Style::default().fg(self.prefs.theme.muted),
            )
        } else {
            (
                localized!(
                    self.prefs.language,
                    " 搜索「{}」· 0 篇匹配",
                    " Search “{}” · No matches",
                    search.query
                ),
                Style::default().fg(self.prefs.theme.muted),
            )
        };
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(fit(&text, width_px), style))),
            status_area,
        );
        let full_help = localized!(
            self.prefs.language,
            "{}/{} 选择 Enter 阅读 {} 编辑 {} 改搜索词 Esc 返回列表 {} 返回",
            "{}/{} Select Enter Read {} Edit {} Change search Esc List {} Back",
            self.prefs.keys.get('j'),
            self.prefs.keys.get('k'),
            self.prefs.keys.get('e'),
            self.prefs.keys.get('/'),
            self.prefs.keys.get('q')
        );
        let compact_help = localized!(
            self.prefs.language,
            "{}/{} 选择 Enter 阅读 {} 编辑 Esc 返回",
            "{}/{} Select Enter Read {} Edit Esc Back",
            self.prefs.keys.get('j'),
            self.prefs.keys.get('k'),
            self.prefs.keys.get('e')
        );
        let help = if width(&full_help) < width_px {
            full_help
        } else {
            compact_help
        };
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(
                fit(&format!(" {help}"), width_px),
                Style::default().fg(self.prefs.theme.muted),
            ))),
            footer,
        );
    }

    pub(super) fn default_list_status(&self) -> String {
        if let Some(view) = &self.agenda {
            return self.warning_status().unwrap_or_else(|| {
                if view.all {
                    self.prefs
                        .language
                        .text(
                            " 当前库 · 所有 todo 和 doing 笔记",
                            " This vault · All todo and doing notes",
                        )
                        .into()
                } else {
                    self.prefs
                        .language
                        .text(
                            " 当前库 · 已逾期和今天到期的待办",
                            " This vault · Overdue or due today",
                        )
                        .into()
                }
            });
        }
        let name = self
            .tabs
            .get(self.tab)
            .map(|t| t.name.as_str())
            .unwrap_or("");
        let base = localized!(
            self.prefs.language,
            " NoteE · {} · {} · {} 篇",
            " NoteE · {} · {} · Notes: {}",
            shorten_home(&self.root),
            name,
            self.visible.len()
        );
        match self.warning_status() {
            Some(warning) => format!(" {warning} ·{base}"),
            None => base,
        }
    }

    pub(super) fn warning_status(&self) -> Option<String> {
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
            reader.poll_preview(&self.root, &self.prefs);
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
        let right = localized!(self.prefs.language, "{links} 链接 ", "Links: {links} ");
        let left = fit(
            &format!(" {title} · {rel}"),
            header_width.saturating_sub(width(&right)),
        );
        let gap = header_width.saturating_sub(width(&left) + width(&right));
        frame.render_widget(
            Paragraph::new(Line::from(vec![
                Span::styled(left, accent_bold(self.prefs.theme.accent)),
                Span::raw(" ".repeat(gap)),
                Span::styled(right, Style::default().fg(self.prefs.theme.muted)),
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
                            let style = piece_style(self.prefs.theme, &piece, None);
                            Span::styled(piece.text, style)
                        })
                        .collect::<Vec<_>>(),
                )
            })
            .collect();
        frame.render_widget(Paragraph::new(lines), body);

        let (status, style) = if !self.status.is_empty() {
            (
                format!(" {}", self.status),
                message_style(self.prefs.theme, self.status_kind),
            )
        } else if let Some((summary, kind)) = self
            .reader
            .as_ref()
            .and_then(|reader| reader.preview.below(reader.scroll + height))
        {
            (
                format!(" {summary}"),
                message_style(self.prefs.theme, *kind),
            )
        } else if let Some(warning) = self.warning_status() {
            (
                format!(" {warning}"),
                message_style(self.prefs.theme, MessageKind::Warn),
            )
        } else {
            (String::new(), Style::default().fg(self.prefs.theme.muted))
        };
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(fit(&status, width_px), style))),
            status_area,
        );
        let run = self
            .prefs
            .keys
            .run_key()
            .map(|key| localized!(self.prefs.language, "{key} 运行 ", "{key} Run "))
            .unwrap_or_default();
        let back = if self.reports.is_some() {
            self.prefs.language.text("报告中心", "Reports")
        } else {
            self.prefs.language.text("列表", "List")
        };
        let full_help = localized!(
            self.prefs.language,
            "{}/{} 滚动 PgUp/PgDn 翻页 {} 编辑 {run}{} 触发器 {} 工作区 {} {back}",
            "{}/{} Scroll PgUp/PgDn Page {} Edit {run}{} Triggers {} Workspaces {} {back}",
            self.prefs.keys.get('j'),
            self.prefs.keys.get('k'),
            self.prefs.keys.get('e'),
            self.prefs.keys.get('t'),
            self.prefs.keys.get('w'),
            self.prefs.keys.get('q')
        );
        let compact_help = localized!(
            self.prefs.language,
            "{}/{} 滚动 {} 编辑 {run}{} {back}",
            "{}/{} Scroll {} Edit {run}{} {back}",
            self.prefs.keys.get('j'),
            self.prefs.keys.get('k'),
            self.prefs.keys.get('e'),
            self.prefs.keys.get('q')
        );
        let help = if width(&full_help) < width_px {
            full_help
        } else {
            compact_help
        };
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(
                fit(&format!(" {help}"), width_px),
                Style::default().fg(self.prefs.theme.muted),
            ))),
            footer,
        );
    }
}

pub(super) fn ui_plain(key: &KeyEvent) -> Option<char> {
    crate::ui::plain_char(key)
}

pub(super) fn note_collection(note: &NoteRecord) -> Option<&str> {
    note.collection
        .as_deref()
        .map(str::trim)
        .filter(|c| !c.is_empty())
}

pub(super) fn now_ms() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis())
        .unwrap_or(0)
}

pub(super) fn format_age(lang: crate::language::Language, mtime_ms: u128, now: u128) -> String {
    let secs = now.saturating_sub(mtime_ms) / 1000;
    match secs {
        0..=59 => lang.text("刚刚", "just now").to_string(),
        60..=3599 => format!("{}m", secs / 60),
        3600..=86_399 => format!("{}h", secs / 3600),
        86_400..=2_591_999 => format!("{}d", secs / 86_400),
        2_592_000..=31_535_999 => format!("{}mo", secs / (30 * 86_400)),
        _ => format!("{}y", secs / (365 * 86_400)),
    }
}

pub(super) fn note_meta(lang: crate::language::Language, note: &NoteRecord, now: u128) -> String {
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
    parts.push(format_age(lang, note.mtime_ms, now));
    parts.join(" · ")
}

pub(super) fn preview_for(lang: crate::language::Language, text: &str, title: &str) -> String {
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
        lang.text("(空笔记)", "(Empty note)").to_string()
    } else {
        parts.join(" · ")
    }
}

fn piece_style(theme: crate::settings::Theme, piece: &RowPiece, selected: Option<usize>) -> Style {
    match piece.link {
        Some(index) if Some(index) == selected => Style::default()
            .bg(theme.warning)
            .fg(Color::Black)
            .add_modifier(Modifier::BOLD),
        Some(_) => Style::default()
            .fg(theme.accent)
            .add_modifier(Modifier::UNDERLINED),
        None => piece.style,
    }
}
