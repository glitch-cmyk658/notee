//! A reader owns its verification worker. Closing or replacing the reader
//! drops its handle, so an old answer cannot update a different view.
use std::path::Path;
use std::thread::{self, JoinHandle};

use notee_core::preview::{AttemptStatus, Preview, Status};
use ratatui::style::Style;

use super::{execution::wrap, MessageKind, Preferences, ReaderState};
use crate::highlight::{ReaderLayout, RowPiece, VisualRow};

#[derive(Default)]
pub(super) struct Panel {
    loaded: bool,
    worker: Option<JoinHandle<Preview>>,
    text: String,
    style: Style,
    start: usize,
    summary: Option<(String, MessageKind)>,
}

impl ReaderState {
    pub(super) fn poll_preview(&mut self, root: &Path, prefs: &Preferences) {
        let lang = prefs.language;
        let panel = &mut self.preview;
        let result = if !panel.loaded {
            panel.loaded = true;
            let cached = Preview::read(root, &self.path, lang);
            if cached.last_attempt.is_none()
                && (!self.text.contains("@py")
                    || notee_core::parse_note_lenient(&self.text).blocks.is_empty())
            {
                return;
            }
            if cached.last_success.is_some() {
                let mut result = cached.clone();
                let source = self.text.clone();
                let python = prefs.python.clone().unwrap_or_else(|| "python3".into());
                panel.worker = thread::Builder::new()
                    .spawn(move || {
                        result.verify(&python, &Default::default(), Some(&source), lang);
                        result
                    })
                    .ok();
            }
            cached
        } else if panel.worker.as_ref().is_some_and(JoinHandle::is_finished) {
            let Ok(result) = panel.worker.take().unwrap().join() else {
                return;
            };
            result
        } else {
            return;
        };
        let failed = result
            .last_attempt
            .as_ref()
            .is_some_and(|a| a.status != AttemptStatus::Ok);
        let kind = if failed
            || matches!(
                result.status,
                Status::Stale | Status::Unavailable | Status::Unverified
            ) {
            MessageKind::Warn
        } else {
            MessageKind::Info
        };
        let output = result
            .last_success
            .as_ref()
            .and_then(|s| s.stdout.lines().next())
            .unwrap_or_default();
        let label = if failed {
            lang.text("最近一次未成功", "Last run not successful")
        } else {
            &result.message
        };
        let summary = localized!(
            lang,
            "Enter 查看预览 · {label} · {output}",
            "Enter Preview · {label} · {output}"
        );
        panel.summary = Some((summary.replace(char::is_control, " "), kind));
        panel.text = format!(
            "── {} · {}",
            lang.text("结果预览", "Preview"),
            result.display(lang)
        );
        panel.style = super::message_style(prefs.theme, kind);
        self.layout = None;
    }
}

impl Panel {
    pub(super) fn pending(&self) -> bool {
        self.worker.is_some()
    }

    // Append plain text after the source. Preview output is never highlighted
    // as code, interpreted as wikilinks, or included in source line jumps.
    pub(super) fn append(&mut self, layout: &mut ReaderLayout) {
        self.start = layout.rows.len();
        for (index, text) in wrap(&self.text, layout.width).into_iter().enumerate() {
            let style = if index == 0 {
                self.style
            } else {
                Style::default()
            };
            layout.rows.push(VisualRow {
                line: 0,
                pieces: vec![RowPiece {
                    text,
                    style,
                    link: None,
                }],
            });
        }
    }

    pub(super) fn below(&self, end: usize) -> Option<&(String, MessageKind)> {
        self.summary.as_ref().filter(|_| self.start >= end)
    }

    pub(super) fn position(&self) -> Option<usize> {
        self.summary.as_ref().map(|_| self.start)
    }
}
