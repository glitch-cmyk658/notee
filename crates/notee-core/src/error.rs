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
    Invalid(String),
    #[error("{path}: {message}")]
    Note { path: String, message: String },
    #[error("io error ({path}): {source}")]
    Io {
        path: String,
        #[source]
        source: std::io::Error,
    },
    #[error("python interpreter `{python}` not found")]
    PythonNotFound {
        python: String,
        #[source]
        source: std::io::Error,
    },
}

impl NoteeError {
    pub fn io(path: impl std::fmt::Display, source: std::io::Error) -> Self {
        Self::Io {
            path: path.to_string(),
            source,
        }
    }

    /// Stable machine-readable error kind for `--json` output.
    pub fn kind(&self) -> &'static str {
        match self {
            NoteeError::Parse { .. } => "parse",
            NoteeError::Input(_) => "input",
            NoteeError::Invalid(_) => "invalid",
            NoteeError::Note { .. } => "note",
            NoteeError::Io { .. } => "io",
            NoteeError::PythonNotFound { .. } => "python_not_found",
        }
    }
}
