use std::env;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use crossterm::cursor::Show;
use crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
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

pub fn selected_bg() -> Style {
    Style::default().bg(SELECTED_BG)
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

pub fn draw_popup(frame: &mut Frame, width: u16, height: u16, title: &str, lines: Vec<Line>) {
    let popup = centered(frame.area(), width, height);
    frame.render_widget(Clear, popup);
    let block = Block::bordered()
        .title(title)
        .style(Style::default().bg(POPUP_BG));
    frame.render_widget(Paragraph::new(lines).block(block), popup);
}

/// Run the interactive alternate-screen loop shared by the TUI and quick picker.
pub fn run_terminal<S>(
    state: &mut S,
    mut draw: impl FnMut(&mut S, &mut Frame),
    mut key: impl FnMut(&mut S, KeyEvent) -> bool,
) -> Result<(), NoteeError> {
    enable_raw_mode().map_err(|source| NoteeError::io("tty", source))?;
    let mut stdout = io::stdout();
    if let Err(source) = execute!(stdout, EnterAlternateScreen) {
        let _ = disable_raw_mode();
        return Err(NoteeError::io("tty", source));
    }
    let mut terminal = match Terminal::new(CrosstermBackend::new(stdout)) {
        Ok(terminal) => terminal,
        Err(source) => {
            let _ = disable_raw_mode();
            return Err(NoteeError::io("tty", source));
        }
    };
    let result = (|| -> io::Result<()> {
        loop {
            terminal.draw(|frame| draw(state, frame))?;
            if !event::poll(Duration::from_millis(200))? {
                continue;
            }
            let Event::Key(event) = event::read()? else {
                continue;
            };
            if event.kind == KeyEventKind::Press && key(state, event) {
                break;
            }
        }
        Ok(())
    })();
    let _ = disable_raw_mode();
    let _ = execute!(terminal.backend_mut(), LeaveAlternateScreen, Show);
    let _ = terminal.show_cursor();
    result.map_err(|source| NoteeError::io("tty", source))
}
