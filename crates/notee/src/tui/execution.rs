use std::thread::{self, JoinHandle};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use notee_core::{
    depends::{self, Dependency},
    exec::run_bound_note_in,
    parser::parse_note_in,
    preview::review_id,
    RunOptions, RunReport,
};
use ratatui::{text::Line, Frame};
use unicode_width::UnicodeWidthChar;

use super::{render::search_line, Action, App, MessageKind};
use crate::ui::{draw_popup, edit_text, plain_char};

#[derive(Default)]
pub(super) struct Review {
    width: usize,
    offset: usize,
    next: Option<usize>,
    visible: bool,
}

impl Review {
    fn page(
        &mut self,
        mut lines: Vec<String>,
        inner: usize,
        height: u16,
        lang: crate::language::Language,
    ) -> Vec<String> {
        self.visible = false;
        self.next = None;
        if self.width != inner {
            self.offset = 0;
            self.width = inner;
        }
        if inner < 24 || height < 5 {
            return vec![lang
                .text("请放大终端或 Esc 取消", "Enlarge terminal or Esc to cancel")
                .into()];
        }
        // Two border rows and one action row. Only a rendered final page
        // enables 'y', even if input was queued while resizing or paging.
        let available = height as usize - 3;
        lines.drain(..self.offset);
        if lines.len() > available {
            lines.truncate(available);
            self.next = Some(self.offset + available);
            lines.push(
                lang.text("Enter 继续 · Esc 取消", "Enter Next · Esc Cancel")
                    .into(),
            );
        } else {
            self.visible = true;
            lines.push(
                lang.text("y 确认运行 · Esc 取消", "y Run · Esc Cancel")
                    .into(),
            );
        }
        lines
    }
}

pub(super) enum Dialog {
    Prepare {
        fields: Vec<(String, String, bool)>,
        index: usize,
        output: Option<String>,
        dependencies: Vec<Dependency>,
        review: Review,
    },
    Running(JoinHandle<String>),
    Result {
        text: String,
        layout: Option<(usize, Vec<String>)>,
        scroll: usize,
        page: usize,
        end: usize,
    },
}

impl Dialog {
    fn result(text: String) -> Self {
        Self::Result {
            text,
            layout: None,
            scroll: 0,
            page: 1,
            end: 0,
        }
    }
}

impl App {
    pub(super) fn awaiting_run_prompt(&self) -> bool {
        matches!(self.reader.as_ref().and_then(|r| r.run.as_ref()),
            Some(Dialog::Prepare { fields, index, review: Review { visible: false, .. }, .. }) if *index == fields.len())
    }

    pub(super) fn paste_target(&mut self) -> Option<&mut String> {
        if let Some(input) = &mut self.search_input {
            input.message.clear();
            return Some(&mut input.query);
        }
        if let Some(input) = &mut self.note_input {
            input.message.clear();
            return Some(&mut input.title);
        }
        if let Some(input) = &mut self.collection_input {
            input.message.clear();
            return Some(&mut input.name);
        }
        match self.reader.as_mut()?.run.as_mut()? {
            Dialog::Prepare { fields, index, .. } => Some(&mut fields.get_mut(*index)?.1),
            _ => None,
        }
    }

    pub(super) fn start_run(&mut self) {
        let Some(reader) = &mut self.reader else {
            return;
        };
        match parse_note_in(&reader.text, self.prefs.language) {
            Err(e) => self.set_status(format!("L{}: {}", e.line, e.message), MessageKind::Error),
            Ok(doc) if doc.blocks.is_empty() => self.set_status(
                self.prefs
                    .language
                    .text("当前笔记没有 @py 代码块", "This note has no @py block"),
                MessageKind::Info,
            ),
            Ok(doc) => {
                let dependencies =
                    match depends::inspect(&self.root, &reader.path, &doc, self.prefs.language) {
                        Ok(deps) => deps,
                        Err(error) => {
                            reader.run = Some(Dialog::result(error.to_string()));
                            return;
                        }
                    };
                reader.run = Some(Dialog::Prepare {
                    dependencies,
                    fields: doc
                        .inputs
                        .into_iter()
                        .map(|v| {
                            let required = v.default.is_none();
                            (v.name, v.default.unwrap_or_default(), required)
                        })
                        .collect(),
                    index: 0,
                    output: doc.output,
                    review: Review::default(),
                });
            }
        }
    }

    pub(super) fn handle_run(&mut self, key: KeyEvent) -> Action {
        let reader = self.reader.as_mut().unwrap();
        let dialog = reader.run.as_mut().unwrap();
        // The worker owns a child process. Do not exit and orphan it.
        if matches!(dialog, Dialog::Running(_)) {
            return Action::None;
        }
        if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c') {
            return Action::Quit;
        }
        match dialog {
            Dialog::Prepare {
                fields,
                index,
                review,
                dependencies,
                ..
            } => {
                if key.code == KeyCode::Esc {
                    reader.run = None;
                } else if let Some((_, value, required)) = fields.get_mut(*index) {
                    if key.code == KeyCode::Enter {
                        if !*required || !value.is_empty() {
                            *index += 1;
                        }
                    } else {
                        edit_text(&key, value);
                    }
                } else if key.code == KeyCode::Enter {
                    if let Some(next) = review.next.take() {
                        review.offset = next;
                    }
                } else if review.visible && plain_char(&key) == Some('y') {
                    let path = reader.path.clone();
                    let review = review_id(&path, &reader.text);
                    let assertions = dependencies
                        .iter()
                        .map(|d| (d.var.clone(), d.binding.path.clone()))
                        .collect();
                    let root = self.root.clone();
                    let python = self
                        .prefs
                        .python
                        .clone()
                        .unwrap_or_else(|| "python3".into());
                    let lang = self.prefs.language;
                    let timeout = self.prefs.timeout;
                    let inputs = fields
                        .drain(..)
                        .map(|(name, value, _)| (name, value))
                        .collect();
                    *dialog = match thread::Builder::new().spawn(move || {
                        let result = crate::settings::Timeouts::load(timeout)
                            .and_then(|t| t.for_root(&root))
                            .and_then(|timeout| {
                                run_bound_note_in(
                                    &path,
                                    &RunOptions {
                                        root,
                                        python,
                                        timeout,
                                        inputs,
                                        trigger: None,
                                    },
                                    &assertions,
                                    Some(&review),
                                    lang,
                                )
                            });
                        match result {
                            Ok(report) => format_report(lang, report),
                            Err(e) => localized!(lang, "运行失败：{e}", "Run failed: {e}"),
                        }
                    }) {
                        Ok(worker) => Dialog::Running(worker),
                        Err(e) => Dialog::result(localized!(
                            self.prefs.language,
                            "无法启动：{e}",
                            "Could not start: {e}"
                        )),
                    };
                }
            }
            Dialog::Result {
                scroll, page, end, ..
            } => {
                let Some(key) = self.prefs.keys.translate(key) else {
                    return Action::None;
                };
                match key.code {
                    KeyCode::Esc | KeyCode::Char('q') => {
                        reader.run = None;
                        self.reload_after_edit();
                    }
                    KeyCode::Up | KeyCode::Char('k') => *scroll = scroll.saturating_sub(1),
                    KeyCode::Down | KeyCode::Char('j') => *scroll = (*scroll + 1).min(*end),
                    KeyCode::PageUp | KeyCode::Char('u') => *scroll = scroll.saturating_sub(*page),
                    KeyCode::PageDown | KeyCode::Char('d') => *scroll = (*scroll + *page).min(*end),
                    KeyCode::Char('g') => *scroll = 0,
                    KeyCode::Char('G') => *scroll = *end,
                    _ => {}
                }
            }
            Dialog::Running(_) => unreachable!(),
        }
        Action::None
    }

    pub(super) fn render_run(&mut self, frame: &mut Frame) {
        let Some(reader) = self.reader.as_mut() else {
            return;
        };
        if matches!(&reader.run, Some(Dialog::Running(worker)) if worker.is_finished()) {
            let Some(Dialog::Running(worker)) = reader.run.take() else {
                unreachable!()
            };
            reader.run = Some(Dialog::result(worker.join().unwrap_or_else(|_| {
                self.prefs
                    .language
                    .text("运行线程异常退出", "Execution thread panicked")
                    .into()
            })));
        }
        let Some(dialog) = reader.run.as_mut() else {
            return;
        };
        let width = frame.area().width.min(100);
        let inner = width.saturating_sub(2) as usize;
        let height = frame.area().height.min(30);
        let (title, lines) = match dialog {
            Dialog::Prepare {
                fields,
                index,
                output,
                dependencies,
                review,
            } => {
                if let Some((name, value, required)) = fields.get(*index) {
                    let hint = if *required {
                        self.prefs.language.text("必填", "Required")
                    } else {
                        self.prefs
                            .language
                            .text("已填默认值，可修改", "Default value, editable")
                    };
                    let lang = self.prefs.language;
                    let mut lines = vec![format!("{name} · {hint}"), search_line(value, inner)];
                    for line in [
                        lang.text(
                            "输入会记录到 .state，请勿填写密码",
                            "No passwords. Inputs are saved in .state.",
                        ),
                        lang.text(
                            "Enter 下一步 · Ctrl+U 清空 · Esc 取消",
                            "Enter Next · Ctrl+U Clear · Esc Cancel",
                        ),
                    ] {
                        lines.extend(wrap(line, inner));
                    }
                    (format!(" @input {}/{} ", *index + 1, fields.len()), lines)
                } else {
                    let mut lines = wrap(
                        &localized!(self.prefs.language, "笔记：{:?}", "Note: {:?}", reader.path),
                        inner,
                    );
                    for item in dependencies {
                        lines.extend(wrap(&item.description(self.prefs.language), inner));
                    }
                    if let Some(target) = output {
                        lines.extend(wrap(
                            &localized!(self.prefs.language, "@output 成功时写入或覆盖：{target:?}（相对笔记目录）", "@output will write or overwrite {target:?} on success (relative to the note directory)"),
                            inner,
                        ));
                    }
                    lines.extend(wrap(
                        self.prefs.language.text("Python 将以当前用户权限执行，无沙箱。仅运行可信笔记。", "Python runs with your permissions, without a sandbox. Only run notes you trust."),
                        inner,
                    ));
                    let lines = review.page(lines, inner, height, self.prefs.language);
                    (
                        self.prefs
                            .language
                            .text(" 确认运行 ", " Confirm run ")
                            .into(),
                        lines,
                    )
                }
            }
            Dialog::Running(_) => (
                self.prefs.language.text(" 运行中 ", " Running ").into(),
                vec![self
                    .prefs
                    .language
                    .text("等待执行结束或超时…", "Waiting for completion or timeout…")
                    .into()],
            ),
            Dialog::Result {
                text,
                layout,
                scroll,
                page,
                end,
            } => {
                if layout.as_ref().map(|(w, _)| *w) != Some(inner) {
                    *layout = Some((inner, wrap(text, inner)));
                }
                let rows = &layout.as_ref().unwrap().1;
                *page = height.saturating_sub(2).max(1) as usize;
                *end = rows.len().saturating_sub(*page);
                *scroll = (*scroll).min(*end);
                (
                    localized!(
                        self.prefs.language,
                        " 运行结果 {}/{} · ↑↓ 滚动 · Esc 返回 ",
                        " Run result {}/{} · ↑↓ Scroll · Esc Back ",
                        *scroll + 1,
                        *end + 1
                    ),
                    rows.iter().skip(*scroll).take(*page).cloned().collect(),
                )
            }
        };
        draw_popup(
            frame,
            self.prefs.theme.popup_bg,
            width,
            (lines.len() + 2) as u16,
            &title,
            lines.into_iter().map(Line::from).collect(),
        );
    }
}

fn format_report(lang: crate::language::Language, report: RunReport) -> String {
    let mut text = format!("{} · {} ms", report.status.label(lang), report.duration_ms);
    if let Some(error) = report.error {
        text.push_str(&format!("\n{error}"));
    }
    if let Some(path) = report.output_path {
        let status = if report.output_written {
            lang.text("已写入", "written")
        } else {
            lang.text("未写入", "not written")
        };
        text.push_str(&format!("\n@output {status} {}", path.display()));
    }
    for (name, output) in [("stdout", report.stdout), ("stderr", report.stderr)] {
        if !output.is_empty() {
            text.push_str(&format!(
                "\n── {name} ──\n{}",
                output.trim_end_matches('\n')
            ));
        }
    }
    text
}

// Split long lines by display columns and keep terminal control bytes out of
// the frame. Prefer whitespace boundaries; URLs and CJK without spaces still
// wrap at the exact column.
pub(super) fn wrap(text: &str, width: usize) -> Vec<String> {
    let width = width.max(1);
    let mut rows = Vec::new();
    for line in text.lines() {
        let cleaned: String = line
            .chars()
            .map(|ch| if ch.is_control() { ' ' } else { ch })
            .collect();
        let mut rest = cleaned.as_str();
        if rest.is_empty() {
            rows.push(String::new());
        }
        while !rest.is_empty() {
            // Scan only this row. Measuring the entire suffix per row is quadratic.
            let mut used = 0;
            let mut cut = 0;
            let mut last_space = None;
            for (index, ch) in rest.char_indices() {
                let size = ch.width().unwrap_or(0);
                if ch == ' ' && index > 0 {
                    last_space = Some(index);
                }
                if used + size > width {
                    break;
                }
                used += size;
                cut = index + ch.len_utf8();
            }
            if cut == rest.len() {
                rows.push(rest.to_string());
                break;
            }
            if cut == 0 {
                // A single character wider than the requested width.
                let ch = rest.chars().next().unwrap();
                rows.push(ch.to_string());
                rest = &rest[ch.len_utf8()..];
                continue;
            }
            let split = last_space.unwrap_or(cut);
            rows.push(rest[..split].trim_end().to_string());
            rest = rest[split..].trim_start_matches(' ');
        }
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::language::Language;
    use notee_core::RunStatus;

    fn report(status: RunStatus, error: Option<&str>) -> RunReport {
        RunReport {
            ok: status == RunStatus::Ok,
            status,
            blocks: 0,
            exit_code: None,
            stdout: String::new(),
            stderr: String::new(),
            error: error.map(str::to_string),
            duration_ms: 42,
            state_path: std::path::PathBuf::new(),
            output_path: None,
            output_written: false,
            inputs: std::collections::BTreeMap::new(),
        }
    }

    #[test]
    fn wrap_preserves_blank_lines_and_long_output() {
        assert_eq!(wrap("a\n\nb\n", 20), ["a", "", "b"]);
        assert_eq!(wrap("alpha beta gamma", 10), ["alpha beta", "gamma"]);
        let line = "x".repeat(256 * 1024);
        let rows = wrap(&line, 60);
        assert_eq!(rows.len(), line.len().div_ceil(60));
        assert_eq!(rows.concat(), line);
    }

    #[test]
    fn wrap_prefers_whitespace_and_keeps_cjk_and_urls_bounded() {
        assert_eq!(
            wrap("alpha beta gamma delta", 11),
            vec!["alpha beta", "gamma delta"]
        );
        assert_eq!(wrap("abcdefghijkl", 5), vec!["abcde", "fghij", "kl"]);
        let rows = wrap("中文😀链接", 5);
        assert!(rows
            .iter()
            .all(|row| { row.chars().map(|ch| ch.width().unwrap_or(0)).sum::<usize>() <= 5 }));
        assert_eq!(rows.concat(), "中文😀链接");
    }

    #[test]
    fn report_status_uses_interface_language() {
        let zh = format_report(Language::Chinese, report(RunStatus::Timeout, Some("超时")));
        assert!(zh.starts_with("超时 · 42 ms"), "{zh}");
        let en = format_report(
            Language::English,
            report(RunStatus::Timeout, Some("timeout")),
        );
        assert!(en.starts_with("timeout · 42 ms"), "{en}");
        let zh_ok = format_report(Language::Chinese, report(RunStatus::Ok, None));
        assert!(zh_ok.starts_with("成功 · 42 ms"), "{zh_ok}");
        let en_ok = format_report(Language::English, report(RunStatus::Ok, None));
        assert!(en_ok.starts_with("ok · 42 ms"), "{en_ok}");
    }
}
