#[derive(Debug, thiserror::Error)]
pub enum AtnoteError {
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

impl AtnoteError {
    /// Stable machine-readable error kind for `--json` output.
    pub fn kind(&self) -> &'static str {
        match self {
            AtnoteError::Parse { .. } => "parse",
            AtnoteError::Input(_) => "input",
            AtnoteError::Invalid(_) => "invalid",
            AtnoteError::Note { .. } => "note",
            AtnoteError::Io { .. } => "io",
            AtnoteError::PythonNotFound { .. } => "python_not_found",
        }
    }
}
