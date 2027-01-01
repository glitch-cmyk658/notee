use clap::ValueEnum;
use serde::Deserialize;

#[derive(Clone, Copy, Debug, Default, Deserialize, ValueEnum)]
#[serde(rename_all = "lowercase")]
pub enum Preference {
    #[default]
    Auto,
    #[value(name = "zh-CN")]
    #[serde(rename = "zh-CN")]
    Chinese,
    En,
}

pub use notee_core::language::Language;

impl Preference {
    pub fn resolve(self) -> Language {
        match self {
            Self::Chinese => Language::Chinese,
            Self::En => Language::English,
            Self::Auto => {
                let locale = ["LC_ALL", "LC_MESSAGES", "LANG"]
                    .into_iter()
                    .filter_map(std::env::var_os)
                    .find(|value| !value.is_empty())
                    .unwrap_or_default();
                let locale = locale.to_string_lossy();
                let code = locale
                    .split(['_', '-', '.', '@'])
                    .next()
                    .unwrap_or_default();
                if code.eq_ignore_ascii_case("zh") {
                    Language::Chinese
                } else {
                    Language::English
                }
            }
        }
    }
}

pub fn current() -> Language {
    notee_core::language::diagnostics(Language::default())
}

pub fn trigger_status_label(status: &str, language: Language) -> &str {
    match status {
        "armed" => language.text("已启用", "armed"),
        "disabled" => language.text("已禁用", "disabled"),
        "fired" => language.text("已触发", "fired"),
        "never" => language.text("无匹配", "never"),
        _ => status,
    }
}

pub fn initialize(preference: Option<Preference>) {
    notee_core::language::initialize_diagnostics(|| {
        preference
            .unwrap_or_else(|| {
                // Commands such as doctor and remind must also work with broken settings.
                crate::settings::global()
                    .map(|s| s.language)
                    .unwrap_or_default()
            })
            .resolve()
    });
}

// Both translations are checked by format!, but only the selected one is evaluated.
macro_rules! localized {
    ($lang:expr, $zh:literal, $en:literal $(, $arg:expr)* $(,)?) => {
        match $lang {
            crate::language::Language::Chinese => format!($zh $(, $arg)*),
            crate::language::Language::English => format!($en $(, $arg)*),
        }
    };
}

macro_rules! tr {
    ($zh:literal, $en:literal) => {
        crate::language::current().text($zh, $en)
    };
}

macro_rules! message {
    ($zh:literal, $en:literal $(, $arg:expr)* $(,)?) => {
        localized!(crate::language::current(), $zh, $en $(, $arg)*)
    };
}

pub fn help_preference() -> Option<Preference> {
    let mut args = std::env::args_os().skip(1).take_while(|s| s != "--");
    while let Some(arg) = args.next() {
        let Some(arg) = arg.to_str() else { continue };
        if arg == "--lang" {
            return Preference::from_str(args.next()?.to_str()?, false).ok();
        }
        if let Some(value) = arg.strip_prefix("--lang=") {
            return Preference::from_str(value, false).ok();
        }
    }
    None
}

/// Never hide a user collection behind the synthetic unfiled label.
pub fn inbox_label(base: &str, taken: impl Fn(&str) -> bool) -> String {
    let mut label = base.to_owned();
    while taken(&label) {
        label = format!("[{label}]");
    }
    label
}
