//! Read-only preferences. The workspace registry has a separate write path.
mod appearance;
pub use appearance::Theme;

use std::env;
use std::fs;
use std::io::{ErrorKind, Read};
use std::path::Path;
use std::time::{Duration, Instant};

use notee_core::NoteeError;
use serde::{de::DeserializeOwned, Deserialize};

const WORKSPACE_FILE: &str = ".notee.toml";

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Global {
    pub language: crate::language::Preference,
    pub tui: Tui,
    daemon: Daemon,
    pub lsp: Lsp,
    execution: Execution,
}

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Daemon {
    notifications: Notifications,
}

#[derive(Clone, Copy, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Notifications {
    #[default]
    All,
    Failures,
    Off,
}

#[derive(Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Lsp {
    pub python: bool,
}

impl Default for Lsp {
    fn default() -> Self {
        Self { python: true }
    }
}

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Tui {
    #[serde(skip)]
    pub language: crate::language::Language,
    #[serde(skip)]
    pub python: Option<String>,
    #[serde(skip)]
    pub timeout: Option<f64>,
    pub keys: appearance::Keys,
    pub theme: Theme,
    pub editor: Option<Vec<String>>,
}

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Workspace {
    execution: Execution,
}

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Execution {
    timeout_secs: Option<f64>,
}

fn read<T: Default + DeserializeOwned>(path: &Path) -> Result<T, NoteeError> {
    let io = |source| NoteeError::io(path.display().to_string(), source);
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        let flags = if path.ends_with(WORKSPACE_FILE) {
            libc::O_NOFOLLOW
        } else {
            0
        };
        options.custom_flags(libc::O_NONBLOCK | flags);
    }
    let file = match options.open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(T::default()),
        Err(e) => return Err(io(e)),
    };
    const LIMIT: u64 = 1024 * 1024;
    if !file.metadata().map_err(io)?.is_file() {
        return Err(NoteeError::Invalid(message!(
            "{}：应为普通文件",
            "{}: expected a regular file",
            path.display()
        )));
    }
    let mut text = String::new();
    file.take(LIMIT + 1).read_to_string(&mut text).map_err(io)?;
    if text.len() as u64 > LIMIT {
        return Err(NoteeError::Invalid(message!(
            "{}：配置文件超过 1 MiB",
            "{}: settings exceed 1 MiB",
            path.display()
        )));
    }
    toml::from_str(&text)
        .map_err(|e| NoteeError::Invalid(message!("{}：配置无效：{e}", "{}: {e}", path.display())))
}

pub fn global() -> Result<Global, NoteeError> {
    let Some(base) = env::var_os("XDG_CONFIG_HOME")
        .map(std::path::PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| {
            crate::workspace::home_dir()
                .ok()
                .map(|home| home.join(".config"))
        })
    else {
        return Ok(Global::default());
    };
    let path = base.join("notee/settings.toml");
    let settings: Global = read(&path)?;
    if let Some(argv) = &settings.tui.editor {
        if argv.first().is_none_or(|s| s.trim().is_empty()) || argv.iter().any(|s| s.contains('\0'))
        {
            return Err(NoteeError::Invalid(message!(
                "{}：tui.editor 需要指定程序，可附加参数",
                "{}: tui.editor requires a program and optional arguments",
                path.display()
            )));
        }
    }
    Ok(settings)
}

fn duration(seconds: f64, name: &str) -> Result<Duration, NoteeError> {
    if !seconds.is_finite() || seconds <= 0.0 {
        return Err(NoteeError::Invalid(message!(
            "{name} 必须是正数（单位为秒）",
            "{name} must be a positive number of seconds"
        )));
    }
    Duration::try_from_secs_f64(seconds)
        .ok()
        .filter(|d| !d.is_zero() && Instant::now().checked_add(*d).is_some())
        .ok_or_else(|| {
            NoteeError::Invalid(message!(
                "{name} 的值 {seconds} 超出支持范围",
                "{name} {seconds} is outside the supported range"
            ))
        })
}

#[derive(Clone, Copy)]
pub enum Timeouts {
    Explicit(Duration),
    Default(Duration),
}

impl Timeouts {
    pub fn load(explicit: Option<f64>) -> Result<Self, NoteeError> {
        if let Some(seconds) = explicit {
            return duration(seconds, "--timeout").map(Self::Explicit);
        }
        Self::from_global(&global()?)
    }

    // Read both options from one snapshot, even if --timeout pins the duration.
    pub fn for_daemon(pinned: Option<Self>) -> Result<(Self, Notifications), NoteeError> {
        let settings = global()?;
        let timeouts = match pinned {
            Some(value) => value,
            None => Self::from_global(&settings)?,
        };
        Ok((timeouts, settings.daemon.notifications))
    }

    pub(crate) fn from_global(settings: &Global) -> Result<Self, NoteeError> {
        let seconds = settings.execution.timeout_secs.unwrap_or(30.0);
        duration(seconds, "settings.toml: execution.timeout_secs").map(Self::Default)
    }

    pub fn for_root(self, root: &Path) -> Result<Duration, NoteeError> {
        let default = match self {
            Self::Explicit(value) => return Ok(value),
            Self::Default(value) => value,
        };
        let path = root.join(WORKSPACE_FILE);
        let local: Workspace = read(&path)?;
        match local.execution.timeout_secs {
            Some(seconds) => duration(
                seconds,
                &format!("{}: execution.timeout_secs", path.display()),
            ),
            None => Ok(default),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn workspace_override_is_per_root_and_never_selects_a_program() {
        let a = tempfile::tempdir().unwrap();
        let b = tempfile::tempdir().unwrap();
        let file = a.path().join(WORKSPACE_FILE);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(&file, "[execution]\ntimeout_secs = 1.25").unwrap();
        let opts = Timeouts::Default(Duration::from_secs(42));
        assert_eq!(
            opts.for_root(a.path()).unwrap(),
            Duration::from_millis(1250)
        );
        assert_eq!(opts.for_root(b.path()).unwrap(), Duration::from_secs(42));
        fs::write(&file, "[tui]\neditor = ['other']").unwrap();
        assert!(opts
            .for_root(a.path())
            .unwrap_err()
            .to_string()
            .contains("tui"));
        assert_eq!(
            Timeouts::load(Some(2.0))
                .unwrap()
                .for_root(a.path())
                .unwrap(),
            Duration::from_secs(2)
        );
    }

    #[test]
    fn rejects_unusable_timeouts() {
        for value in [0., -1., f64::NAN, f64::INFINITY, 1e-20, 1e300] {
            assert!(duration(value, "timeout").is_err());
        }
    }
}
