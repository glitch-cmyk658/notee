#[derive(Clone, Copy, Debug, Default)]
pub enum Language {
    #[default]
    Chinese,
    English,
}

impl Language {
    pub fn text<'a>(self, zh: &'a str, en: &'a str) -> &'a str {
        match self {
            Self::Chinese => zh,
            Self::English => en,
        }
    }
}

macro_rules! localized {
    ($lang:expr, $zh:literal, $en:literal $(, $arg:expr)* $(,)?) => {
        match $lang {
            $crate::language::Language::Chinese => format!($zh $(, $arg)*),
            $crate::language::Language::English => format!($en $(, $arg)*),
        }
    };
}
pub(crate) use localized;

static DIAGNOSTICS: std::sync::OnceLock<Language> = std::sync::OnceLock::new();

/// Set the diagnostic language once for this process, including daemon workers.
pub fn initialize_diagnostics(resolve: impl FnOnce() -> Language) {
    DIAGNOSTICS.get_or_init(resolve);
}

/// Preserve each API's original default for callers without a process preference.
pub fn diagnostics(fallback: Language) -> Language {
    DIAGNOSTICS.get().copied().unwrap_or(fallback)
}
