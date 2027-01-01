//! Explicit, read-only checks. A closed view drops its receiver, so a late
//! result cannot populate a new view or another workspace.
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, TryRecvError};

use crossterm::event::KeyCode;
use notee_core::preview::{scan_reports, AttemptStatus, Preview, Status};
use ratatui::{layout::Rect, style::Style, text::Line, widgets::Paragraph, Frame};

use super::{move_sel, App, ReaderState};
use crate::language::Language;
use crate::ui::{accent_bold, fit, width};

struct Report {
    path: PathBuf,
    title: String,
    reason: String,
    stale: bool,
}

fn reason(preview: &Preview, lang: Language) -> Option<String> {
    let failure = match preview.last_attempt.as_ref().map(|a| a.status) {
        Some(AttemptStatus::Error) => Some(lang.text("最近运行失败", "Last run failed")),
        Some(AttemptStatus::Timeout) => Some(lang.text("最近运行超时", "Last run timed out")),
        Some(AttemptStatus::Started) => Some(lang.text("运行尚无结果", "Run not finished")),
        _ => None,
    };
    match (preview.status, failure) {
        (Status::Matched | Status::Missing, label) => label.map(str::to_owned),
        (_, Some(label)) => Some(format!("{label} · {}", preview.message)),
        _ => Some(preview.message.clone()),
    }
}

#[derive(Default)]
pub(super) struct Center {
    lifetime: std::sync::Arc<()>,
    worker: Option<Receiver<Result<Vec<Report>, String>>>,
    rows: Vec<Report>,
    selected: usize,
    error: Option<String>,
}

impl Center {
    pub(super) fn pending(&self) -> bool {
        self.worker.is_some()
    }

    fn poll(&mut self, lang: Language) {
        let Some(rx) = &self.worker else { return };
        match rx.try_recv() {
            Ok(Ok(rows)) => self.rows = rows,
            Ok(Err(error)) => self.error = Some(error),
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => {
                self.error = Some(lang.text("检查中断", "Check interrupted").into())
            }
        }
        self.worker = None;
    }
}

impl App {
    pub(super) fn open_reports(&mut self) {
        let lang = self.prefs.language;
        let root = self.root.clone();
        let python = self
            .prefs
            .python
            .clone()
            .unwrap_or_else(|| "python3".into());
        let (tx, rx) = mpsc::channel();
        let mut center = Center::default();
        let owner = std::sync::Arc::downgrade(&center.lifetime);
        // Keep only paths and labels, never the full cached outputs.
        let worker = std::thread::Builder::new().spawn(move || {
            let mut rows = Vec::new();
            let result = scan_reports(&root, &python, lang, |note, preview| {
                if let Some(reason) = reason(&preview, lang) {
                    rows.push(Report {
                        path: note.rel_path.clone(),
                        title: note.title.clone(),
                        reason,
                        stale: preview.status == Status::Stale,
                    });
                }
                owner.strong_count() != 0
            });
            rows.sort_unstable_by(|a, b| (!a.stale, &a.path).cmp(&(!b.stale, &b.path)));
            let _ = tx.send(result.map(|_| rows).map_err(|e| e.to_string()));
        });
        match worker {
            Ok(_) => center.worker = Some(rx),
            Err(e) => center.error = Some(e.to_string()),
        }
        self.reports = Some(center);
    }

    pub(super) fn handle_reports(&mut self, code: KeyCode) {
        let center = self.reports.as_mut().unwrap();
        let len = center.rows.len();
        match code {
            KeyCode::Esc | KeyCode::Char('q') => self.reports = None,
            KeyCode::Char('r') if !center.pending() => self.open_reports(),
            KeyCode::Down | KeyCode::Char('j') => move_sel(&mut center.selected, len, 1),
            KeyCode::Up | KeyCode::Char('k') => move_sel(&mut center.selected, len, -1),
            KeyCode::Char('g') => center.selected = 0,
            KeyCode::Char('G') => center.selected = len.saturating_sub(1),
            KeyCode::Enter => {
                let Some(row) = center.rows.get(center.selected) else {
                    return;
                };
                let path = self.root.join(&row.path);
                if path.canonicalize().as_ref().ok() == Some(&path) && path.is_file() {
                    if let Ok(text) = std::fs::read_to_string(&path) {
                        self.reader = Some(ReaderState::new(path, row.title.clone(), text));
                        self.clear_status();
                        return;
                    }
                }
                center.error = Some(
                    self.prefs
                        .language
                        .text(
                            "无法打开报告，请重新检查",
                            "Cannot open report. Check again.",
                        )
                        .into(),
                );
            }
            _ => {}
        }
    }

    pub(super) fn render_reports(
        &mut self,
        frame: &mut Frame,
        header: Rect,
        body: Rect,
        status: Rect,
        footer: Rect,
    ) {
        let center = self.reports.as_mut().unwrap();
        let lang = self.prefs.language;
        let theme = self.prefs.theme;
        let keys = &self.prefs.keys;
        center.poll(lang);
        let stale = center.rows.partition_point(|row| row.stale);
        let other = center.rows.len() - stale;
        let heading = if center.pending() || (center.error.is_some() && center.rows.is_empty()) {
            lang.text("报告中心", "Reports").to_owned()
        } else {
            localized!(
                lang,
                "报告中心 · 已过期 {stale} · 需核对 {other}",
                "Reports · Stale {stale} · Review {other}"
            )
        };
        let cols = body.width as usize;
        let clean = |s: &str| fit(&s.replace(char::is_control, " "), cols);
        frame.render_widget(
            Line::styled(clean(&heading), accent_bold(theme.accent)),
            header,
        );
        let count = (body.height as usize / 2).max(1);
        let start = (center.selected + 1).saturating_sub(count);
        let mut lines = Vec::new();
        for (i, row) in center.rows.iter().enumerate().skip(start).take(count) {
            let selected = i == center.selected;
            let marker = if selected { "› " } else { "  " };
            let style = if selected {
                accent_bold(theme.accent)
            } else {
                Style::default()
            };
            lines.push(Line::styled(
                clean(&format!("{marker}{}", row.path.display())),
                style,
            ));
            lines.push(Line::styled(
                clean(&format!("  {}", row.reason)),
                Style::default().fg(theme.warning),
            ));
        }
        frame.render_widget(Paragraph::new(lines), body);
        let message = if let Some(error) = &center.error {
            error.as_str()
        } else if center.pending() {
            lang.text("正在核对已保存的报告…", "Checking saved reports…")
        } else if center.rows.is_empty() {
            lang.text("没有需要处理的报告", "No reports need attention")
        } else {
            lang.text(
                "按刷新键重新核对磁盘内容",
                "Refresh to check saved files again",
            )
        };
        frame.render_widget(
            Line::styled(
                clean(message),
                Style::default().fg(if center.error.is_some() {
                    theme.error
                } else {
                    theme.secondary
                }),
            ),
            status,
        );
        let short = localized!(
            lang,
            "Enter 阅读 {} 刷新 Esc 返回",
            "Enter Read {} Refresh Esc Back",
            keys.get('r')
        );
        let full = localized!(
            lang,
            "{}/{} 选择 {short}",
            "{}/{} Select {short}",
            keys.get('j'),
            keys.get('k')
        );
        frame.render_widget(
            Line::styled(
                clean(if width(&full) <= cols { &full } else { &short }),
                Style::default().fg(theme.muted),
            ),
            footer,
        );
    }
}
