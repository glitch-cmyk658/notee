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

impl Check {
    // Keep the stable check name in JSON and translate only the terminal label.
    fn label(&self) -> &str {
        let zh = match self.name {
            "settings" => "配置",
            "scope" => "检查范围",
            "workspace" => "工作区",
            "vault" => "笔记库",
            "marker" => "根目录标记",
            "timeout" => "超时",
            "cache" => "索引缓存",
            "note" => "笔记",
            "trigger" => "触发器",
            "link" => "链接",
            "daemon" => "守护进程",
            "daemon.lock" => "守护进程锁",
            "notifications" => "桌面通知",
            "python" => "Python",
            "python-lsp" => "Python 语言服务",
            other => other,
        };
        crate::language::current().text(zh, self.name)
    }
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
                writeln!(out, "{icon} {}  {}", item.label(), clean(&item.message))?;
            }
            writeln!(
                out,
                "{}",
                message!(
                    "\n{errors} 项错误，{warnings} 项警告",
                    "\nErrors: {errors}, warnings: {warnings}"
                )
            )?;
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
                    message!(
                        "{} 无法确认 Python 3 版本",
                        "{} could not confirm Python 3 version",
                        path.display()
                    ),
                ),
            },
            None => self.add(
                "python",
                Warning,
                message!(
                    "找不到 {python}，无法检查或运行 @py",
                    "Cannot find {python} to check or run @py"
                ),
            ),
        }
        let override_cmd = env::var_os(lsp_py::PY_LSP_ENV);
        if override_cmd
            .as_ref()
            .map_or(!py_enabled, |v| v.to_string_lossy().trim().is_empty())
        {
            self.add("python-lsp", Info, tr!("已禁用", "Disabled"));
        } else if let Some(cmd) = lsp_py::python_lsp_command() {
            if let Some(path) = lsp_py::find_in_path(&cmd[0]) {
                self.add("python-lsp", Good, path.display().to_string());
            } else {
                self.add(
                    "python-lsp",
                    Warning,
                    tr!(
                        "找不到 NOTEE_PY_LSP 指定的程序",
                        "Executable specified by NOTEE_PY_LSP not found"
                    ),
                );
            }
        } else {
            self.add(
                "python-lsp",
                Info,
                tr!(
                    "未安装可选的 basedpyright / pyright",
                    "Optional basedpyright / pyright not installed"
                ),
            );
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
                Some("b true") => self.add(
                    "notifications",
                    Good,
                    tr!(
                        "桌面通知服务已注册",
                        "Desktop notification service registered"
                    ),
                ),
                Some("b false") => self.add(
                    "notifications",
                    Info,
                    tr!(
                        "桌面通知服务尚未注册，可能按需启动",
                        "Notification service not registered, may start on demand"
                    ),
                ),
                _ => self.add(
                    "notifications",
                    Info,
                    tr!(
                        "无法通过 busctl 确认桌面通知服务",
                        "Cannot verify notification service via busctl"
                    ),
                ),
            }
        } else {
            self.add(
                "notify-send",
                Warning,
                tr!(
                    "未找到 notify-send，桌面通知不可用",
                    "notify-send missing, desktop notifications unavailable"
                ),
            );
        }
    }

    fn vault(&mut self, root: &Path, timeouts: Option<settings::Timeouts>) {
        use Level::{Error, Info, Ok as Good, Warning};
        self.root = Some(root.to_string_lossy().into_owned());
        if !root.join(".notee").exists() {
            self.add(
                "marker",
                Warning,
                tr!(
                    "缺少 .notee 标记，自动发现可能失败",
                    "Missing .notee marker, automatic discovery may fail"
                ),
            );
        }
        match timeouts
            .unwrap_or(settings::Timeouts::Default(std::time::Duration::ZERO))
            .for_root(root)
        {
            Ok(_) if timeouts.is_none() => (),
            Ok(t) => self.add(
                "timeout",
                Good,
                message!("执行超时 {} 秒", "Execution timeout: {}s", t.as_secs_f64()),
            ),
            Err(e) => self.add("timeout", Error, e.to_string()),
        }
        match Vault::check_cache(root) {
            Ok(true) => self.add(
                "cache",
                Good,
                tr!("索引格式与版本有效", "Valid index format and version"),
            ),
            Ok(false) => self.add("cache", Info, tr!("尚无索引缓存", "No cached index yet")),
            Err(e) => self.add(
                "cache",
                Warning,
                message!(
                    "vault-index.json 无法使用：{e}",
                    "Cannot use vault-index.json: {e}"
                ),
            ),
        }
        let properties = notee_core::properties_path(root);
        if fs::metadata(&properties).is_ok_and(|meta| !meta.is_file()) {
            self.add(
                "vault",
                Error,
                message!(
                    "{} 不是普通文件",
                    "{} is not a regular file",
                    properties.display()
                ),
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
                    message!(
                        "{} 定时执行缺少 @input 默认值：{}",
                        "{}: scheduled run needs defaults for @input: {}",
                        note.rel_path.display(),
                        note.required_inputs.join(", ")
                    ),
                );
            }
        }
        self.scheduler(root, scheduled);
        let index = LinkIndex::from_vault(&vault);
        let notes = index.stats.notes;
        let links = index.stats.links;
        let note_word = if notes == 1 { "note" } else { "notes" };
        let link_word = if links == 1 { "link" } else { "links" };
        self.add(
            "vault",
            Info,
            localized!(
                crate::language::current(),
                "已读取 {notes} 篇笔记，{links} 个链接",
                "Read {notes} {note_word} and {links} {link_word}"
            ),
        );
        for note in index.notes {
            for link in note.links {
                let reason = match link.status {
                    ResolutionStatus::Broken => tr!("坏链", "Broken link"),
                    ResolutionStatus::Ambiguous => tr!("多义链接", "Ambiguous link"),
                    ResolutionStatus::Ok if link.heading_missing => {
                        tr!("缺少标题", "Missing heading")
                    }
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
            Ok(false) => self.add(
                "daemon",
                inactive,
                tr!("未发现 daemon 心跳", "No daemon heartbeat"),
            ),
            Ok(true) => match heartbeat::read_heartbeat_at(&path) {
                None => self.add(
                    "daemon",
                    Warning,
                    tr!(
                        "daemon.json 无法读取或格式无效",
                        "Unreadable or invalid daemon.json"
                    ),
                ),
                Some(b) => match now_ms().checked_sub(b.heartbeat_ms) {
                    None => self.add(
                        "daemon",
                        Warning,
                        tr!("心跳时间在未来", "Heartbeat is in the future"),
                    ),
                    Some(age) => {
                        let fresh = age <= heartbeat::HEARTBEAT_FRESH_MS;
                        self.add(
                            "daemon",
                            if fresh { Good } else { inactive },
                            message!(
                                "心跳{}（{}前）",
                                "Heartbeat: {} ({} ago)",
                                if fresh {
                                    tr!("正常", "fresh")
                                } else {
                                    tr!("已过期", "stale")
                                },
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
        Ok(_) => Err(message!(
            "{} 不是普通文件",
            "{} is not a regular file",
            path.display()
        )),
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
            report.add(
                "settings",
                Good,
                tr!("全局配置有效", "Valid global settings"),
            );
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
            let count = scope.roots.len();
            let scope_message = if count == 1 {
                message!("检查 {} 个工作区", "Checking {} workspace", count)
            } else {
                message!("检查 {} 个工作区", "Checking {} workspaces", count)
            };
            report.add("scope", Level::Info, scope_message);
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
