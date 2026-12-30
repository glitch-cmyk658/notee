//! Read-only diagnostics. Never refresh the vault cache, acquire daemon locks or run notes.
use crate::{daemon::heartbeat, lsp_py, settings, workspace};
use notee_core::{now_ms, LinkIndex, ResolutionStatus, Vault};
use serde::Serialize;
use serde_json::json;
use std::{
    env, fs,
    path::{Path, PathBuf},
    process::ExitCode,
};

#[derive(Serialize, Clone, Copy, PartialEq)]
#[serde(rename_all = "lowercase")]
enum Level {
    Ok,
    Info,
    Warning,
    Error,
}

#[derive(Serialize)]
struct Check {
    root: Option<String>,
    name: &'static str,
    level: Level,
    message: String,
}

#[derive(Default)]
struct Report {
    root: Option<String>,
    checks: Vec<Check>,
}

impl Report {
    fn add(&mut self, name: &'static str, level: Level, message: impl Into<String>) {
        self.checks.push(Check {
            root: self.root.clone(),
            name,
            level,
            message: message.into(),
        });
    }

    fn print(self, json_mode: bool) -> std::io::Result<ExitCode> {
        use std::io::Write;
        let mut out = std::io::stdout().lock();
        let errors = self
            .checks
            .iter()
            .filter(|c| c.level == Level::Error)
            .count();
        let warnings = self
            .checks
            .iter()
            .filter(|c| c.level == Level::Warning)
            .count();
        if json_mode {
            writeln!(
                out,
                "{}",
                json!({"command":"doctor","ok":errors==0,"checks":self.checks,"errors":errors,"warnings":warnings})
            )?;
        } else {
            let mut previous = None;
            for item in &self.checks {
                if item.root.as_ref() != previous {
                    if let Some(root) = &item.root {
                        writeln!(out, "\n[{}]", clean(root))?;
                    }
                    previous = item.root.as_ref();
                }
                let icon = match item.level {
                    Level::Ok => "✓",
                    Level::Info => "·",
                    Level::Warning => "!",
                    Level::Error => "✗",
                };
                writeln!(out, "{icon} {}  {}", item.name, clean(&item.message))?;
            }
            writeln!(out, "\n{errors} 项错误，{warnings} 项警告")?;
        }
        Ok(ExitCode::from(u8::from(errors != 0)))
    }

    fn environment(&mut self, python: &str, py_enabled: bool) {
        use Level::{Info, Ok as Good, Warning};
        match executable(python) {
            Some(path) => match probe(&path, &["-I", "-S", "--version"]) {
                Some(v) if v.starts_with("Python 3.") => {
                    self.add("python", Good, format!("{} · {v}", path.display()))
                }
                _ => self.add(
                    "python",
                    Warning,
                    format!("{} 无法确认 Python 3 版本", path.display()),
                ),
            },
            None => self.add(
                "python",
                Warning,
                format!("找不到 {python}，无法检查或运行 @py"),
            ),
        }
        let override_cmd = env::var_os(lsp_py::PY_LSP_ENV);
        if override_cmd
            .as_ref()
            .map_or(!py_enabled, |v| v.to_string_lossy().trim().is_empty())
        {
            self.add("python-lsp", Info, "已禁用");
        } else if let Some(cmd) = lsp_py::python_lsp_command() {
            if let Some(path) = lsp_py::find_in_path(&cmd[0]) {
                self.add("python-lsp", Good, path.display().to_string());
            } else {
                self.add("python-lsp", Warning, "找不到 NOTEE_PY_LSP 指定的程序");
            }
        } else {
            self.add("python-lsp", Info, "未安装可选的 basedpyright / pyright");
        }
        if let Some(path) = executable("notify-send") {
            self.add("notify-send", Good, path.display().to_string());
            let owner = executable("busctl").and_then(|p| {
                probe(
                    &p,
                    &[
                        "--user",
                        "call",
                        "org.freedesktop.DBus",
                        "/org/freedesktop/DBus",
                        "org.freedesktop.DBus",
                        "NameHasOwner",
                        "s",
                        "org.freedesktop.Notifications",
                    ],
                )
            });
            match owner.as_deref() {
                Some("b true") => self.add("notifications", Good, "桌面通知服务已注册"),
                Some("b false") => {
                    self.add("notifications", Info, "桌面通知服务尚未注册，可能按需启动")
                }
                _ => self.add("notifications", Info, "无法通过 busctl 确认桌面通知服务"),
            }
        } else {
            self.add("notify-send", Warning, "未找到 notify-send，桌面通知不可用");
        }
    }

    fn vault(&mut self, root: &Path, timeouts: Option<settings::Timeouts>) {
        use Level::{Error, Info, Ok as Good, Warning};
        self.root = Some(root.to_string_lossy().into_owned());
        if !root.join(".notee").exists() {
            self.add("marker", Warning, "缺少 .notee 标记，自动发现可能失败");
        }
        match timeouts
            .unwrap_or(settings::Timeouts::Default(std::time::Duration::ZERO))
            .for_root(root)
        {
            Ok(_) if timeouts.is_none() => (),
            Ok(t) => self.add("timeout", Good, format!("执行超时 {} 秒", t.as_secs_f64())),
            Err(e) => self.add("timeout", Error, e.to_string()),
        }
        match Vault::check_cache(root) {
            Ok(true) => self.add("cache", Good, "索引格式与版本有效"),
            Ok(false) => self.add("cache", Info, "尚无索引缓存"),
            Err(e) => self.add("cache", Warning, format!("vault-index.json 无法使用：{e}")),
        }
        let properties = notee_core::properties_path(root);
        if fs::metadata(&properties).is_ok_and(|meta| !meta.is_file()) {
            self.add(
                "vault",
                Error,
                format!("{} 不是普通文件", properties.display()),
            );
            return;
        }
        let vault = match Vault::load_read_only(root) {
            Ok(v) => v,
            Err(e) => {
                self.add("vault", Error, e.to_string());
                return;
            }
        };
        for warning in vault.warnings() {
            self.add("note", Warning, warning);
        }
        let mut scheduled = false;
        for note in vault.notes().iter().filter(|n| !n.triggers.is_empty()) {
            scheduled = true;
            if !note.required_inputs.is_empty() {
                self.add(
                    "trigger",
                    Warning,
                    format!(
                        "{} 定时执行缺少 @input 默认值：{}",
                        note.rel_path.display(),
                        note.required_inputs.join(", ")
                    ),
                );
            }
        }
        self.scheduler(root, scheduled);
        let index = LinkIndex::from_vault(&vault);
        self.add(
            "vault",
            Info,
            format!(
                "已读取 {} 篇笔记，{} 个链接",
                index.stats.notes, index.stats.links
            ),
        );
        for note in index.notes {
            for link in note.links {
                let reason = match link.status {
                    ResolutionStatus::Broken => "坏链",
                    ResolutionStatus::Ambiguous => "多义链接",
                    ResolutionStatus::Ok if link.heading_missing => "缺少标题",
                    ResolutionStatus::Ok => continue,
                };
                self.add(
                    "link",
                    Warning,
                    format!(
                        "{}:{}:{} {reason} [[{}]]",
                        note.rel_path,
                        link.line,
                        link.start_col + 1,
                        link.raw
                    ),
                );
            }
        }
    }

    fn scheduler(&mut self, root: &Path, scheduled: bool) {
        use Level::{Info, Ok as Good, Warning};
        let lock = heartbeat::lock_path(root);
        if let Err(e) = regular_file(&lock) {
            self.add("daemon.lock", Warning, e);
        }
        let path = heartbeat::heartbeat_path(root);
        let inactive = if scheduled { Warning } else { Info };
        match regular_file(&path) {
            Err(e) => self.add("daemon", Warning, e),
            Ok(false) => self.add("daemon", inactive, "未发现 daemon 心跳"),
            Ok(true) => match heartbeat::read_heartbeat_at(&path) {
                None => self.add("daemon", Warning, "daemon.json 无法读取或格式无效"),
                Some(b) => match now_ms().checked_sub(b.heartbeat_ms) {
                    None => self.add("daemon", Warning, "心跳时间在未来"),
                    Some(age) => {
                        let fresh = age <= heartbeat::HEARTBEAT_FRESH_MS;
                        self.add(
                            "daemon",
                            if fresh { Good } else { inactive },
                            format!(
                                "心跳{}（{}前）",
                                if fresh { "正常" } else { "已过期" },
                                crate::daemon::format_age(age)
                            ),
                        );
                    }
                },
            },
        }
    }
}

fn clean(s: &str) -> String {
    s.replace(char::is_control, " ")
}
fn regular_file(path: &Path) -> Result<bool, String> {
    match fs::symlink_metadata(path) {
        Ok(m) if m.is_file() => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Ok(_) => Err(format!("{} 不是普通文件", path.display())),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

// Unlike the LSP fallback, execution and notification commands only search PATH.
fn executable(name: &str) -> Option<PathBuf> {
    let valid = lsp_py::process::is_executable;
    if name.contains('/') {
        return valid(Path::new(name)).then(|| name.into());
    }
    env::split_paths(&env::var_os("PATH")?)
        .map(|p| p.join(name))
        .find(|p| valid(p))
}

// Both probes return one short line. Bound time and output even for a bad executable.
#[cfg(unix)]
fn probe(path: &Path, args: &[&str]) -> Option<String> {
    use std::{
        io::Read,
        os::fd::OwnedFd,
        os::unix::net::UnixStream,
        process::{Command, Stdio},
        time::{Duration, Instant},
    };
    let (mut input, output) = UnixStream::pair().ok()?;
    input.set_nonblocking(true).ok()?;
    let mut cmd = Command::new(path);
    cmd.args(args)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .stdout(OwnedFd::from(output));
    let status = notee_core::exec::status_until(&mut cmd, Instant::now() + Duration::from_secs(2))
        .ok()??;
    if !status.success() {
        return None;
    }
    let mut buf = [0; 256];
    let n = input.read(&mut buf).ok()?;
    Some(std::str::from_utf8(&buf[..n]).ok()?.trim().to_owned())
}

#[cfg(not(unix))]
fn probe(_: &Path, _: &[&str]) -> Option<String> {
    None
}

pub fn run(root: Option<&Path>, python: &str, json_mode: bool) -> ExitCode {
    use Level::{Error, Ok as Good, Warning};
    let mut report = Report::default();
    let mut py_enabled = true;
    let timeouts = match settings::global().and_then(|g| {
        py_enabled = g.lsp.python;
        settings::Timeouts::from_global(&g)
    }) {
        Ok(t) => {
            report.add("settings", Good, "全局配置有效");
            Some(t)
        }
        Err(e) => {
            report.add("settings", Error, e.to_string());
            None
        }
    };
    report.environment(python, py_enabled);
    match workspace::resolve_scope(root) {
        Err(e) => report.add("workspace", Error, e.to_string()),
        Ok(scope) => {
            for warning in scope.warnings {
                report.add("workspace", Warning, warning);
            }
            report.add(
                "scope",
                Level::Info,
                format!("检查 {} 个工作区", scope.roots.len()),
            );
            for root in scope.roots {
                report.vault(&root, timeouts);
            }
        }
    }
    let failed = report.checks.iter().any(|c| c.level == Error);
    match report.print(json_mode) {
        Ok(code) => code,
        Err(e) if e.kind() == std::io::ErrorKind::BrokenPipe => ExitCode::from(u8::from(failed)),
        Err(e) => {
            eprintln!("notee doctor: {e}");
            ExitCode::FAILURE
        }
    }
}
