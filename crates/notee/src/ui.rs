use std::env;
use std::io;
use std::panic;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::time::Duration;

use crossterm::cursor::Show;
use crossterm::event::{
    self, DisableBracketedPaste, EnableBracketedPaste, Event, KeyCode, KeyEvent, KeyEventKind,
    KeyModifiers,
};
use crossterm::execute;
use crossterm::terminal::{
    disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen,
};
use notee_core::NoteeError;
use ratatui::backend::CrosstermBackend;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::Line;
use ratatui::widgets::{Block, Clear, Paragraph};
use ratatui::{Frame, Terminal};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

pub const SELECTED_BG: Color = Color::Indexed(236);
pub const POPUP_BG: Color = Color::Indexed(235);

pub fn width(text: &str) -> usize {
    UnicodeWidthStr::width(text)
}

pub fn fit(text: &str, max: usize) -> String {
    if max == 0 {
        return String::new();
    }
    if width(text) <= max {
        return text.to_string();
    }
    if max == 1 {
        return "…".to_string();
    }
    let mut out = String::new();
    let mut used = 0;
    for ch in text.chars() {
        let w = UnicodeWidthChar::width(ch).unwrap_or(0);
        if used + w > max - 1 {
            break;
        }
        out.push(ch);
        used += w;
    }
    out.push('…');
    out
}

/// Pad a terminal cell to `width` display columns so localized columns align.
pub fn pad_right(text: &str, width: usize) -> String {
    let used = UnicodeWidthStr::width(text);
    format!("{text}{}", " ".repeat(width.saturating_sub(used)))
}

pub fn shorten_home(path: &Path) -> String {
    if let Some(home) = env::var_os("HOME") {
        if let Ok(rest) = path.strip_prefix(PathBuf::from(home)) {
            return if rest.as_os_str().is_empty() {
                "~".to_string()
            } else {
                format!("~/{}", rest.display())
            };
        }
    }
    path.display().to_string()
}

pub fn relative_to(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .map(|rel| rel.display().to_string())
        .unwrap_or_else(|_| shorten_home(path))
}

pub fn plain_char(key: &KeyEvent) -> Option<char> {
    if key.modifiers.contains(KeyModifiers::CONTROL) || key.modifiers.contains(KeyModifiers::ALT) {
        return None;
    }
    match key.code {
        KeyCode::Char(c) => Some(c),
        _ => None,
    }
}

/// Apply a simple single-line text edit; returns true when the buffer changed.
pub fn edit_text(key: &KeyEvent, text: &mut String) -> bool {
    match key.code {
        KeyCode::Backspace => text.pop().is_some(),
        KeyCode::Char('u') if key.modifiers.contains(KeyModifiers::CONTROL) => {
            let changed = !text.is_empty();
            text.clear();
            changed
        }
        _ => match plain_char(key) {
            Some(c) => {
                text.push(c);
                true
            }
            None => false,
        },
    }
}

pub fn centered(area: Rect, width: u16, height: u16) -> Rect {
    let w = width.min(area.width);
    let h = height.min(area.height);
    Rect::new(
        area.x + (area.width - w) / 2,
        area.y + (area.height - h) / 2,
        w,
        h,
    )
}

pub fn edit_style() -> Style {
    Style::default()
        .fg(Color::Yellow)
        .add_modifier(Modifier::BOLD)
}

pub fn accent_bold(color: Color) -> Style {
    Style::default().fg(color).add_modifier(Modifier::BOLD)
}

pub fn dim() -> Style {
    Style::default().fg(Color::DarkGray)
}

pub fn draw_popup(
    frame: &mut Frame,
    background: Color,
    width: u16,
    height: u16,
    title: &str,
    lines: Vec<Line>,
) {
    let popup = centered(frame.area(), width, height);
    frame.render_widget(Clear, popup);
    let title = fit(title, popup.width.saturating_sub(2) as usize);
    let block = Block::bordered()
        .title(title)
        .style(Style::default().bg(background));
    frame.render_widget(Paragraph::new(lines).block(block), popup);
}

/// What a key handler wants the terminal loop to do next.
pub enum TerminalAction {
    Continue,
    Quit,
    /// Suspend the TUI, run the user's editor on `path`, then resume.
    Edit(PathBuf),
}

/// Why the external editor did not complete normally. Formatting is left to
/// the caller, which knows the active interface language.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EditorFailure {
    ExitCode(i32),
    Signal(i32),
    Other(String),
}

fn editor_failure(status: std::process::ExitStatus) -> EditorFailure {
    if let Some(code) = status.code() {
        return EditorFailure::ExitCode(code);
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        if let Some(signal) = status.signal() {
            return EditorFailure::Signal(signal);
        }
    }
    EditorFailure::Other(status.to_string())
}

fn editor_command() -> String {
    env::var("VISUAL")
        .ok()
        .filter(|value| !value.trim().is_empty())
        .or_else(|| {
            env::var("EDITOR")
                .ok()
                .filter(|value| !value.trim().is_empty())
        })
        .unwrap_or_else(|| "nvim".to_string())
}

#[cfg(unix)]
mod sigint {
    use std::mem;

    extern "C" fn ignore(_: libc::c_int) {}

    /// Ignore SIGINT in the TUI process while the editor runs in the foreground.
    /// Caught handlers are reset to the default when the editor is exec'd, so
    /// Ctrl-C still reaches the editor itself.
    pub struct Guard {
        previous: libc::sigaction,
        active: bool,
    }

    impl Guard {
        pub fn ignore() -> Self {
            // SAFETY: zeroed sigaction is a valid starting point before filling fields.
            let mut action: libc::sigaction = unsafe { mem::zeroed() };
            action.sa_sigaction = ignore as *const () as libc::sighandler_t;
            action.sa_flags = 0;
            let mut previous: libc::sigaction = unsafe { mem::zeroed() };
            // SAFETY: both pointers are valid for the duration of the calls.
            let active = unsafe {
                libc::sigemptyset(&mut action.sa_mask) == 0
                    && libc::sigaction(libc::SIGINT, &action, &mut previous) == 0
            };
            Self { previous, active }
        }
    }

    impl Drop for Guard {
        fn drop(&mut self) {
            if self.active {
                // SAFETY: restoring the handler saved by `Guard::ignore`.
                unsafe {
                    libc::sigaction(libc::SIGINT, &self.previous, std::ptr::null_mut());
                }
            }
        }
    }
}

fn restore_terminal(terminal: &mut Terminal<CrosstermBackend<io::Stdout>>) -> io::Result<()> {
    enable_raw_mode()?;
    execute!(
        terminal.backend_mut(),
        EnterAlternateScreen,
        EnableBracketedPaste
    )?;
    // `Terminal::clear` queries the cursor position (DSR) and can stall for two
    // seconds on terminals that do not answer. Resizing to the current area
    // clears the viewport and resets the back buffer, forcing a full redraw.
    let area = terminal.size()?.into();
    terminal.resize(area)
}

/// Discard keys typed while the editor owned the terminal so they cannot
/// trigger actions in the TUI after it resumes.
pub(crate) fn drain_pending_input() {
    while matches!(event::poll(Duration::ZERO), Ok(true)) {
        if event::read().is_err() {
            break;
        }
    }
}

/// Leave the alternate screen so the user's editor can take over the terminal.
/// The outer error is a terminal failure that should end the TUI; the inner
/// error is an editor failure that the caller reports in the status bar.
fn run_editor(
    terminal: &mut Terminal<CrosstermBackend<io::Stdout>>,
    path: &Path,
    editor: Option<&[String]>,
) -> io::Result<Result<(), EditorFailure>> {
    disable_raw_mode()?;
    if let Err(error) = execute!(
        terminal.backend_mut(),
        DisableBracketedPaste,
        LeaveAlternateScreen,
        Show
    ) {
        let _ = enable_raw_mode();
        return Err(error);
    }
    #[cfg(unix)]
    let _sigint = sigint::Guard::ignore();
    let mut command = if let Some((program, args)) = editor.and_then(|argv| argv.split_first()) {
        let mut command = Command::new(program);
        command.args(args);
        command
    } else {
        let mut command = Command::new("sh");
        command
            .arg("-c")
            .arg(r#"exec $NOTEE_EDITOR "$1""#)
            .env("NOTEE_EDITOR", editor_command())
            .arg("notee-editor");
        command
    };
    let status = command.arg(path).status();
    restore_terminal(terminal)?;
    drain_pending_input();
    Ok(match status {
        Ok(status) if status.success() => Ok(()),
        Ok(status) => Err(editor_failure(status)),
        Err(error) => Err(EditorFailure::Other(error.to_string())),
    })
}

type TerminalCleanup = Arc<dyn Fn() + Send + Sync>;

/// Run `f` and restore the terminal on normal return, error, and panic. The
/// panic hook restores the terminal before the panic is resumed with the
/// previous hook, so the message is visible on the normal screen instead of
/// vanishing with the alternate screen. (The hook itself cannot modify the
/// panic hook — Rust panics if that happens while panicking — so restoration
/// happens right after `catch_unwind` catches the unwind.)
fn run_with_terminal_cleanup<T>(cleanup: TerminalCleanup, f: impl FnOnce() -> T) -> T {
    let previous_hook: Arc<dyn Fn(&panic::PanicHookInfo<'_>) + Send + Sync> =
        Arc::from(panic::take_hook());
    let hook_cleanup = Arc::clone(&cleanup);
    panic::set_hook(Box::new(move |_info| hook_cleanup()));
    let result = panic::catch_unwind(panic::AssertUnwindSafe(f));
    let _ = panic::take_hook();
    let previous = Arc::clone(&previous_hook);
    panic::set_hook(Box::new(move |info| previous(info)));
    (cleanup)();
    match result {
        Ok(value) => value,
        Err(payload) => panic::resume_unwind(payload),
    }
}

/// Run the interactive alternate-screen loop shared by the TUI and quick picker.
pub fn run_terminal<S>(
    state: &mut S,
    editor: Option<&[String]>,
    mut draw: impl FnMut(&mut S, &mut Frame),
    needs_fast_refresh: impl Fn(&S) -> bool,
    mut key: impl FnMut(&mut S, KeyEvent) -> TerminalAction,
    mut paste_target: impl FnMut(&mut S) -> Option<&mut String>,
    mut on_edited: impl FnMut(&mut S, Result<(), EditorFailure>),
) -> Result<(), NoteeError> {
    enable_raw_mode().map_err(|source| NoteeError::io("tty", source))?;
    let cleanup: TerminalCleanup = Arc::new(|| {
        let _ = disable_raw_mode();
        let _ = execute!(
            io::stdout(),
            DisableBracketedPaste,
            LeaveAlternateScreen,
            Show
        );
    });
    let result = run_with_terminal_cleanup(cleanup, || -> io::Result<()> {
        let mut stdout = io::stdout();
        execute!(stdout, EnterAlternateScreen, EnableBracketedPaste)?;
        let mut terminal = Terminal::new(CrosstermBackend::new(stdout))?;
        loop {
            terminal.draw(|frame| draw(state, frame))?;
            let poll_ms = if needs_fast_refresh(state) { 16 } else { 200 };
            if !event::poll(Duration::from_millis(poll_ms))? {
                continue;
            }
            let event = match event::read()? {
                Event::Key(key) => key,
                Event::Paste(text) => {
                    if let Some(target) = paste_target(state) {
                        target.extend(text.chars().map(|c| if c.is_control() { ' ' } else { c }));
                    }
                    continue;
                }
                _ => continue,
            };
            if event.kind != KeyEventKind::Press {
                continue;
            }
            match key(state, event) {
                TerminalAction::Continue => {}
                TerminalAction::Quit => break,
                TerminalAction::Edit(path) => {
                    let outcome = run_editor(&mut terminal, &path, editor)?;
                    on_edited(state, outcome);
                }
            }
        }
        Ok(())
    });
    result.map_err(|source| NoteeError::io("tty", source))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    // Both tests temporarily replace the process-wide panic hook.
    static PANIC_HOOK_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[test]
    fn terminal_cleanup_runs_on_normal_return() {
        let _guard = PANIC_HOOK_LOCK.lock().unwrap();
        let calls = Arc::new(AtomicUsize::new(0));
        let count = Arc::clone(&calls);
        let cleanup: TerminalCleanup = Arc::new(move || {
            count.fetch_add(1, Ordering::SeqCst);
        });
        let value = run_with_terminal_cleanup(cleanup, || 42);
        assert_eq!(value, 42);
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn terminal_cleanup_runs_before_panic_unwinds() {
        let _guard = PANIC_HOOK_LOCK.lock().unwrap();
        let calls = Arc::new(AtomicUsize::new(0));
        let count = Arc::clone(&calls);
        let cleanup: TerminalCleanup = Arc::new(move || {
            count.fetch_add(1, Ordering::SeqCst);
        });
        let result = panic::catch_unwind(panic::AssertUnwindSafe(|| {
            run_with_terminal_cleanup(cleanup, || {
                panic!("boom");
            })
        }));
        assert!(result.is_err());
        assert!(
            calls.load(Ordering::SeqCst) >= 1,
            "cleanup must run when the draw or key handler panics"
        );
    }
}
