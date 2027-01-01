use std::collections::BTreeMap;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::style::Color;
use serde::Deserialize;
use unicode_width::UnicodeWidthChar;

// The existing handlers use the default character as the action identifier.
const ACTIONS: &[(&str, char)] = &[
    ("down", 'j'),
    ("up", 'k'),
    ("first", 'g'),
    ("last", 'G'),
    ("prev_collection", 'h'),
    ("next_collection", 'l'),
    ("page_up", 'u'),
    ("page_down", 'd'),
    ("edit", 'e'),
    ("new_note", 'n'),
    ("new_collection", 'c'),
    ("search", '/'),
    ("triggers", 't'),
    ("refresh", 'r'),
    ("workspaces", 'w'),
    ("add_workspace", 'a'),
    ("quit", 'q'),
    ("run", 'R'),
    ("agenda", 'A'),
    ("reports", 'P'),
];

#[derive(Default, Deserialize)]
#[serde(try_from = "BTreeMap<String, char>")]
pub struct Keys(BTreeMap<char, char>);

impl TryFrom<BTreeMap<String, char>> for Keys {
    type Error = String;
    fn try_from(mut values: BTreeMap<String, char>) -> Result<Self, String> {
        let mut used = BTreeMap::new();
        let mut bindings = BTreeMap::new();
        for &(action, default) in ACTIONS {
            // Preserve existing bindings when adding new default keys.
            if matches!(action, "run" | "agenda" | "reports")
                && !values.contains_key(action)
                && used.contains_key(&default)
            {
                continue;
            }
            let key = values.remove(action).unwrap_or(default);
            if key.is_whitespace() || key.width().unwrap_or(0) == 0 {
                return Err(message!(
                    "tui.keys.{action}：应为可见字符",
                    "tui.keys.{action}: expected a visible character"
                ));
            }
            if let Some(other) = used.insert(key, action) {
                return Err(message!(
                    "tui.keys：{action} 和 {other} 都使用了 {key:?}",
                    "tui.keys: {action} and {other} both use {key:?}"
                ));
            }
            if key != default {
                bindings.insert(default, key);
            }
        }
        if let Some(name) = values.keys().next() {
            return Err(message!(
                "未知的 tui.keys 操作：{name}",
                "unknown tui.keys action: {name}"
            ));
        }
        Ok(Self(bindings))
    }
}

impl Keys {
    pub fn get(&self, default: char) -> char {
        self.0.get(&default).copied().unwrap_or(default)
    }

    pub fn run_key(&self) -> Option<char> {
        self.optional_key('R')
    }

    pub fn optional_key(&self, default: char) -> Option<char> {
        let key = self.get(default);
        (!self
            .0
            .iter()
            .any(|(&id, &binding)| id != default && binding == key))
        .then_some(key)
    }

    // Called only outside text input, after handling Ctrl+C.
    pub fn translate(&self, mut event: KeyEvent) -> Option<KeyEvent> {
        if let KeyCode::Char(key) = event.code {
            if !KeyModifiers::SHIFT.contains(event.modifiers) {
                return None;
            }
            let &(_, default) = ACTIONS.iter().find(|&&(_, c)| self.get(c) == key)?;
            event.code = KeyCode::Char(default);
        }
        Some(event)
    }
}

#[derive(Clone, Copy, Deserialize)]
#[serde(try_from = "BTreeMap<String, String>")]
pub struct Theme {
    pub accent: Color,
    pub muted: Color,
    pub secondary: Color,
    pub warning: Color,
    pub error: Color,
    pub selected_bg: Color,
    pub popup_bg: Color,
}

impl Default for Theme {
    fn default() -> Self {
        Self {
            accent: Color::Cyan,
            muted: Color::DarkGray,
            secondary: Color::Gray,
            warning: Color::Yellow,
            error: Color::Red,
            selected_bg: crate::ui::SELECTED_BG,
            popup_bg: crate::ui::POPUP_BG,
        }
    }
}

impl TryFrom<BTreeMap<String, String>> for Theme {
    type Error = String;
    fn try_from(values: BTreeMap<String, String>) -> Result<Self, String> {
        let mut theme = Self::default();
        for (name, value) in values {
            let target = match name.as_str() {
                "accent" => &mut theme.accent,
                "muted" => &mut theme.muted,
                "secondary" => &mut theme.secondary,
                "warning" => &mut theme.warning,
                "error" => &mut theme.error,
                "selected_bg" => &mut theme.selected_bg,
                "popup_bg" => &mut theme.popup_bg,
                _ => {
                    return Err(message!(
                        "未知的 tui.theme 颜色：{name}",
                        "unknown tui.theme color: {name}"
                    ))
                }
            };
            let rgb = value
                .strip_prefix('#')
                .filter(|s| s.len() == 6 && s.bytes().all(|b| b.is_ascii_hexdigit()))
                .and_then(|s| u32::from_str_radix(s, 16).ok())
                .ok_or_else(|| {
                    message!(
                        "tui.theme.{name}：颜色格式应为 #RRGGBB",
                        "tui.theme.{name}: expected #RRGGBB"
                    )
                })?;
            let [_, r, g, b] = rgb.to_be_bytes();
            *target = Color::Rgb(r, g, b);
        }
        Ok(theme)
    }
}
