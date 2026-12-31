use crate::language::{diagnostics, localized, Language};

#[derive(Debug, thiserror::Error)]
pub enum NoteeError {
    #[error("{path}:{line}: {message}")]
    Parse {
        path: String,
        line: usize,
        message: String,
    },
    #[error("{0}")]
    Input(String),
    #[error("{0}")]
    Dependency(String),
    #[error("{0}")]
    Invalid(String),
    #[error("{path}: {message}")]
    Note { path: String, message: String },
    #[error("{} ({path}): {source}", language.text("读写错误", "io error"))]
    Io {
        language: Language,
        path: String,
        #[source]
        source: std::io::Error,
    },
    #[error("{}", localized!(*language, "找不到 Python 解释器 `{python}`", "python interpreter `{python}` not found"))]
    PythonNotFound {
        python: String,
        language: Language,
        #[source]
        source: std::io::Error,
    },
}

impl NoteeError {
    pub fn io(path: impl std::fmt::Display, source: std::io::Error) -> Self {
        Self::io_in(diagnostics(Language::English), path, source)
    }

    pub(crate) fn io_in(
        language: Language,
        path: impl std::fmt::Display,
        source: std::io::Error,
    ) -> Self {
        Self::Io {
            language,
            path: path.to_string(),
            source,
        }
    }

    /// Stable machine-readable error kind for `--json` output.
    pub fn kind(&self) -> &'static str {
        match self {
            NoteeError::Parse { .. } => "parse",
            NoteeError::Dependency(_) => "dependency",
            NoteeError::Input(_) => "input",
            NoteeError::Invalid(_) => "invalid",
            NoteeError::Note { .. } => "note",
            NoteeError::Io { .. } => "io",
            NoteeError::PythonNotFound { .. } => "python_not_found",
        }
    }
}
