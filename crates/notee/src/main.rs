use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::{Parser, Subcommand};
use notee_core::{
    exec::{check_note_at_in, inspect_note_in, run_bound_note_in},
    resolve_root, CheckOptions, NoteInfo, NoteeError, RunOptions, TriggerRun,
};
use serde::Serialize;
use serde_json::json;

#[macro_use]
mod language;
mod daemon;
mod demo;
mod doctor;
mod highlight;
mod links;
mod lsp;
mod lsp_py;
mod lsp_rpc;
mod note_file;
mod notify;
mod quick;
mod remind;
mod search;
mod settings;
mod tui;
mod ui;
mod workspace;

#[derive(Parser, Debug)]
#[command(
    name = "notee",
    version,
    about = tr!("可执行的 Markdown 笔记。默认按纯文本处理，显式运行 @py 代码块。","Executable Markdown notes: plain text by default, @py blocks compiled and run explicitly"),
    after_help = tr!("直接运行 notee 打开终端界面，等同于 notee tui。","Running `notee` without a subcommand opens the TUI (same as `notee tui`).")
)]
struct Cli {
    #[arg(help = tr!("显示语言，默认读取 settings.toml 或跟随系统","Display language (defaults to settings.toml or system locale)"))]
    #[arg(long, global = true, value_enum)]
    lang: Option<language::Preference>,

    #[arg(help = tr!("限定工作区或指定笔记库的根目录","Single-workspace scope for triggers/history/daemon; for notes, the vault root"))]
    #[arg(long, global = true, value_name = "DIR")]
    root: Option<PathBuf>,

    #[arg(help = tr!("指定 Python 解释器","Python interpreter to use"))]
    #[arg(long, global = true, value_name = "CMD", default_value = "python3")]
    python: String,

    #[arg(help = tr!("执行超时秒数，覆盖配置，默认 30 秒","Execution timeout in seconds (overrides settings, default 30)"))]
    #[arg(long, global = true, value_name = "SECS")]
    timeout: Option<f64>,

    #[arg(help = tr!("输出 JSON","Emit one JSON object on stdout (machine interface)"))]
    #[arg(long, global = true, hide = true)]
    json: bool,

    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand, Debug)]
enum Command {
    #[command(hide = true)]
    PrintLanguage,
    #[command(about = tr!("在当前目录创建 notee-demo/ 并运行一次内置的 Python 任务看板","Create ./notee-demo/ and run its built-in Python task board once"))]
    Demo,
    #[command(about = tr!("只读检查环境和工作区，不修改笔记和缓存","Diagnose the environment and workspaces without changing notes or caches"))]
    Doctor,
    #[command(about = tr!("在当前终端速记并归入合集","Write a quick note in the current terminal, then file it into a collection"))]
    Quick,
    #[command(about = tr!("添加、列出或取消提醒","Set a reminder in one line, list reminders, or cancel one"))]
    #[command(
        after_help = tr!("示例：\n  notee remind 17:00 去看电路实验\n  notee remind tomorrow 09:30 交作业\n  notee remind daily 08:00 吃药\n  notee remind\n  notee remind cancel 3", "Examples:\n  notee remind 17:00 Take a break\n  notee remind tomorrow 09:30 Submit homework\n  notee remind daily 08:00 Breakfast\n  notee remind\n  notee remind cancel 3")
    )]
    Remind {
        #[arg(help = tr!("17:00 内容 | tomorrow 09:30 内容 | daily 08:00 内容 | cancel <编号>","17:00 TEXT | tomorrow 09:30 TEXT | daily 08:00 TEXT | cancel <ID>"))]
        #[arg(value_name = "ARGS", num_args = 0..)]
        args: Vec<String>,
    },
    #[command(about = tr!("打开终端界面，选择工作区、浏览合集和阅读笔记","Open the interactive terminal UI (workspace picker, collection overview, reader)"))]
    Tui {
        #[arg(help = tr!("退出时将当前工作区路径写入文件","Write the current workspace root here on exit (for shell integration)"))]
        #[arg(long = "cwd-file", value_name = "PATH", hide = true)]
        cwd_file: Option<PathBuf>,
    },
    #[command(about = tr!("编译并运行笔记中的 @py 代码块","Compile and run the note's @py blocks"))]
    Run {
        #[arg(help = tr!("笔记路径 (.md)","Path to the note (.md)"))]
        note: PathBuf,
        #[arg(help = tr!("为 @input 指定值，可重复使用","Value for an `@input name` declaration; repeat for multiple inputs"))]
        #[arg(long = "input", value_name = "KEY=VALUE")]
        inputs: Vec<String>,
        #[arg(long = "bind", value_name = "NAME=PATH", help = tr!("核对 @depends 的库内相对路径，可重复使用","Confirm an @depends vault-relative path, repeat for multiple bindings"))]
        bindings: Vec<String>,
        #[arg(long, hide = true)]
        review_id: Option<String>,
        #[arg(help = tr!("发送运行结果到桌面通知，不修改定时触发状态","Send a desktop notification with the result (same path as @trigger; trigger state is untouched)"))]
        #[arg(long)]
        notify: bool,
    },
    #[command(about = tr!("查看 @depends 数据来源或直接使用这篇笔记的报告","List @depends sources or notes using this source directly"))]
    Deps {
        note: PathBuf,
        #[arg(long, help = tr!("列出直接引用这份数据的笔记","List notes that use this note as data"))]
        reverse: bool,
    },
    #[command(about = tr!("查看上次成功输出并核对输入，不运行代码","View the last successful output and verify inputs without running code"))]
    Preview {
        #[arg(help = tr!("笔记路径 (.md)","Path to the note (.md)"))]
        note: PathBuf,
        #[arg(long = "input", value_name = "KEY=VALUE", conflicts_with = "cached",
            help = tr!("核对 @input 的值，可重复使用","Verify an @input value, repeatable"))]
        inputs: Vec<String>,
        #[arg(long, help = tr!("只读取预览，跳过输入核对","Read the preview without verifying inputs"))]
        cached: bool,
    },
    #[command(about = tr!("解析笔记并检查 @py 语法，不执行代码","Parse the note and syntax-check its @py blocks without executing code"))]
    Check {
        #[arg(help = tr!("笔记路径 (.md)","Path to the note (.md)"))]
        note: PathBuf,
    },
    #[command(about = tr!("全文搜索笔记，默认搜索所有已登记工作区","Full-text search across notes (defaults to every registered workspace)"))]
    Search {
        #[arg(help = tr!("所有关键词都必须匹配，忽略大小写。用 --regex 指定正则表达式","Words to search for (all must match, case-insensitive); use --regex for a pattern"))]
        #[arg(value_name = "QUERY", required = true, num_args = 1..)]
        query: Vec<String>,
        #[arg(help = tr!("将查询视为一条忽略大小写的正则表达式","Treat QUERY as one case-insensitive regular expression"))]
        #[arg(long)]
        regex: bool,
        #[arg(help = tr!("限定合集，可重复，匹配任一项，空字符串表示未收纳","Only notes in this collection (repeatable, OR; \"\" means unfiled)"))]
        #[arg(long = "collection", value_name = "NAME")]
        collection: Vec<String>,
        #[arg(help = tr!("限定标签，可重复，匹配任一项","Only notes with this tag (repeatable, OR)"))]
        #[arg(long = "tag", value_name = "TAG")]
        tag: Vec<String>,
        #[arg(help = tr!("筛选自定义属性，可重复，须全部匹配","Only notes whose custom property equals KEY=VALUE (repeatable, AND)"))]
        #[arg(long = "property", value_name = "KEY=VALUE")]
        property: Vec<String>,
        #[arg(help = tr!("最多显示多少篇笔记","Maximum number of matching notes to show"))]
        #[arg(long, default_value_t = 50)]
        limit: usize,
    },
    #[command(about = tr!("列出 @trigger、下次运行时间和后台服务状态","List @trigger declarations with next run time and daemon status"))]
    Triggers,
    #[command(about = tr!("显示最近的执行历史","Show recent execution history from .state/history.jsonl"))]
    History {
        #[arg(help = tr!("最多显示多少条记录","Show at most this many recent entries"))]
        #[arg(long, default_value_t = 20)]
        limit: usize,
    },
    #[command(about = tr!("列出、登记或移出工作区","List registered workspaces, or add/remove one"))]
    Workspace {
        #[command(subcommand)]
        action: Option<WorkspaceAction>,
    },
    #[command(about = tr!("运行 @trigger 定时服务，通常由 systemd 管理","Run the @trigger scheduler daemon (normally managed by systemd)"))]
    Daemon {
        #[arg(help = tr!("只检查当前分钟并退出","Internal test hook: evaluate only the current minute once and exit"))]
        #[arg(long, hide = true)]
        once: bool,
    },
    #[command(about = tr!("通过标准输入输出启动语言服务器，提供诊断、悬停提示、补全和跳转","Run the language server on stdio (live syntax diagnostics, hover, completion, definition)"))]
    Lsp,
    #[command(about = tr!("解析笔记并打印元数据","Parse a note and print its metadata (internal editor API)"))]
    #[command(hide = true)]
    Inspect {
        #[arg(help = tr!("笔记路径 (.md)","Path to the note (.md)"))]
        note: PathBuf,
    },
    #[command(about = tr!("输出双链索引","Emit the vault wikilink index (internal editor API)"))]
    #[command(hide = true)]
    Links {
        #[arg(help = tr!("从标准输入读取未保存的笔记内容","Read this note's current contents from stdin (unsaved editor buffer overlay)"))]
        #[arg(long = "stdin-note", value_name = "NOTE")]
        stdin_note: Option<PathBuf>,
    },
}

#[derive(Subcommand, Debug)]
enum WorkspaceAction {
    #[command(about = tr!("登记已有目录，必要时创建 .notee 标记","Register an existing directory as a workspace (creates .notee if missing)"))]
    Add {
        #[arg(help = tr!("待登记的目录","Directory to register"))]
        path: PathBuf,
    },
    #[command(about = tr!("移出工作区，保留原文件","Remove a workspace from the registry (files are left untouched)"))]
    Remove {
        #[arg(help = tr!("已登记的工作区路径","Registered workspace path"))]
        path: PathBuf,
    },
}

#[derive(Serialize)]
struct Outcome {
    ok: bool,
    command: &'static str,
    note: String,
    blocks: usize,
    stdout: String,
    stderr: String,
    exit_code: Option<i32>,
    duration_ms: u64,
    state_path: Option<String>,
    output_path: Option<String>,
    output_written: Option<bool>,
    inputs: Option<BTreeMap<String, String>>,
    error: Option<String>,
}

impl Outcome {
    fn from_run(command: &'static str, note: &Path, report: notee_core::RunReport) -> Self {
        Self {
            ok: report.ok,
            command,
            note: note.display().to_string(),
            blocks: report.blocks,
            stdout: report.stdout,
            stderr: report.stderr,
            exit_code: report.exit_code,
            duration_ms: report.duration_ms,
            state_path: Some(report.state_path.display().to_string()),
            output_path: report.output_path.map(|path| path.display().to_string()),
            output_written: Some(report.output_written),
            inputs: Some(report.inputs),
            error: report.error,
        }
    }
}

fn fail(command: &str, error: &NoteeError, json_mode: bool) -> ExitCode {
    if json_mode {
        let payload = json!({
            "ok": false,
            "command": command,
            "error": {"kind": error.kind(), "message": error.to_string()},
        });
        println!(
            "{}",
            serde_json::to_string(&payload).unwrap_or_else(|_| "{\"ok\":false}".into())
        );
    } else {
        eprintln!("notee: {error}");
    }
    ExitCode::from(1)
}

fn main() -> ExitCode {
    let cli = Cli::try_parse().unwrap_or_else(|error| {
        if error.kind() == clap::error::ErrorKind::DisplayHelp {
            // clap renders help before returning the parsed global options.
            language::initialize(language::help_preference());
            return Cli::parse();
        }
        error.exit()
    });
    language::initialize(cli.lang);
    let root = cli.root.as_deref();
    let Some(command) = cli.command.as_ref() else {
        if cli.json {
            return fail(
                "tui",
                &NoteeError::Invalid(
                    tr!("`--json` 需要子命令", "`--json` requires a subcommand").to_string(),
                ),
                true,
            );
        }
        return match tui::run(root, None, &cli.python, cli.timeout, cli.lang) {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => fail("tui", &error, false),
        };
    };
    let direct = match command {
        Command::PrintLanguage => {
            println!("{}", tr!("zh-CN", "en"));
            return ExitCode::SUCCESS;
        }
        Command::Doctor => return doctor::run(root, &cli.python, cli.json),
        Command::Tui { cwd_file } => Some((
            "tui",
            tui::run(
                root,
                cwd_file.as_deref(),
                &cli.python,
                cli.timeout,
                cli.lang,
            ),
        )),
        Command::Quick => Some(("quick", quick::run_quick(root))),
        Command::Workspace { action } => {
            Some(("workspace", run_workspace(action.as_ref(), cli.json)))
        }
        Command::Daemon { once } => Some((
            "daemon",
            daemon::run_daemon(root, *once, cli.json, &cli.python, cli.timeout),
        )),
        Command::Deps { note, reverse } => Some(("deps", run_deps(&cli, note, *reverse))),
        Command::Preview {
            note,
            inputs,
            cached,
        } => Some(("preview", run_preview(&cli, note, inputs, *cached))),
        Command::Inspect { note } => Some(("inspect", run_inspect(root, note, cli.json))),
        Command::History { limit } => {
            Some(("history", daemon::run_history(root, *limit, cli.json)))
        }
        Command::Triggers => Some(("triggers", daemon::run_triggers(root, cli.json))),
        Command::Search {
            query,
            regex,
            collection,
            tag,
            property,
            limit,
        } => Some((
            "search",
            search::run_search(
                root,
                search::SearchArgs {
                    query: query.clone(),
                    regex: *regex,
                    collection: collection.clone(),
                    tag: tag.clone(),
                    property: property.clone(),
                    limit: *limit,
                },
                cli.json,
            ),
        )),
        Command::Remind { args } => Some(("remind", remind::run_remind(args, cli.json))),
        Command::Links { stdin_note } => Some((
            "links",
            links::run_links(root, stdin_note.as_deref(), cli.json),
        )),
        Command::Lsp => Some(("lsp", lsp::run(root))),
        _ => None,
    };
    if let Some((name, result)) = direct {
        return match result {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => fail(name, &error, cli.json),
        };
    }
    let name = match command {
        Command::Demo => "demo",
        Command::Check { .. } => "check",
        Command::Run { .. } => "run",
        _ => unreachable!("direct commands are handled before execute"),
    };
    let result = if matches!(command, Command::Demo) {
        demo::run(&cli).map(|(outcome, lang)| (outcome, Some(lang)))
    } else {
        execute(&cli).map(|outcome| (outcome, None))
    };
    match result {
        Ok((outcome, demo_language)) => {
            if cli.json {
                println!(
                    "{}",
                    serde_json::to_string(&outcome).unwrap_or_else(|_| "{}".into())
                );
            } else {
                print_human(&outcome);
                if let Some(lang) = demo_language {
                    demo::guidance(lang, outcome.ok);
                }
            }
            if outcome.ok {
                ExitCode::SUCCESS
            } else {
                ExitCode::from(1)
            }
        }
        Err(error) => fail(name, &error, cli.json),
    }
}

fn execute(cli: &Cli) -> Result<Outcome, NoteeError> {
    let timeouts = settings::Timeouts::load(cli.timeout)?;

    let Some(command) = cli.command.as_ref() else {
        unreachable!("bare `notee` is handled in main");
    };
    match command {
        Command::Check { note } => {
            let (root, note_abs) = resolve_root(note, cli.root.as_deref())?;
            let timeout = timeouts.for_root(&root)?;
            let report = check_note_at_in(
                &note_abs,
                Some(&root),
                &CheckOptions {
                    python: cli.python.clone(),
                    timeout,
                },
                language::current(),
            )?;
            Ok(Outcome {
                ok: report.ok,
                command: "check",
                note: note_abs.display().to_string(),
                blocks: report.blocks,
                stdout: report.stdout,
                stderr: report.stderr,
                exit_code: report.exit_code,
                duration_ms: report.duration_ms,
                state_path: None,
                output_path: None,
                output_written: None,
                inputs: None,
                error: report.error,
            })
        }
        Command::Run {
            note,
            inputs,
            bindings,
            review_id,
            notify,
        } => {
            let notify_meta = if *notify {
                Some(notification_meta(note))
            } else {
                None
            };
            let inputs = match parse_inputs(inputs) {
                Ok(inputs) => inputs,
                Err(error) => {
                    if let Some(meta) = &notify_meta {
                        send_manual_notification(note, meta, None, Some(error.to_string()));
                    }
                    return Err(error);
                }
            };
            let (root, note_abs) = match resolve_root(note, cli.root.as_deref()) {
                Ok(resolved) => resolved,
                Err(error) => {
                    if let Some(meta) = &notify_meta {
                        send_manual_notification(note, meta, None, Some(error.to_string()));
                    }
                    return Err(error);
                }
            };
            let timeout = timeouts.for_root(&root).inspect_err(|error| {
                if let Some(meta) = &notify_meta {
                    send_manual_notification(&note_abs, meta, None, Some(error.to_string()));
                }
            })?;
            let assertions = parse_pairs(bindings, "--bind").inspect_err(|error| {
                if let Some(meta) = &notify_meta {
                    send_manual_notification(&note_abs, meta, None, Some(error.to_string()));
                }
            })?;
            let report = match run_bound_note_in(
                &note_abs,
                &RunOptions {
                    root,
                    python: cli.python.clone(),
                    timeout,
                    inputs,
                    trigger: None,
                },
                &assertions,
                review_id.as_deref(),
                language::current(),
            ) {
                Ok(report) => report,
                Err(error) => {
                    if let Some(meta) = &notify_meta {
                        send_manual_notification(&note_abs, meta, None, Some(error.to_string()));
                    }
                    return Err(error);
                }
            };
            if let Some(meta) = &notify_meta {
                send_manual_notification(&note_abs, meta, Some(report.clone()), None);
            }
            Ok(Outcome::from_run("run", &note_abs, report))
        }
        Command::Tui { .. }
        | Command::PrintLanguage
        | Command::Doctor
        | Command::Demo
        | Command::Quick
        | Command::Remind { .. }
        | Command::Workspace { .. }
        | Command::Deps { .. }
        | Command::Preview { .. }
        | Command::Inspect { .. }
        | Command::Daemon { .. }
        | Command::History { .. }
        | Command::Triggers
        | Command::Links { .. }
        | Command::Search { .. }
        | Command::Lsp => {
            unreachable!("direct commands are handled before execute")
        }
    }
}

fn notification_meta(note: &Path) -> (String, String) {
    let Ok(text) = fs::read_to_string(note) else {
        return (String::new(), "manual".to_string());
    };
    let doc = notee_core::parse_note_lenient(&text);
    let title = notee_core::note_title(&doc, note);
    let trigger = doc
        .triggers
        .first()
        .map(notee_core::trigger_display)
        .unwrap_or_else(|| "manual".to_string());
    (title, trigger)
}

fn send_manual_notification(
    note: &Path,
    meta: &(String, String),
    report: Option<notee_core::RunReport>,
    error: Option<String>,
) {
    let run = TriggerRun {
        note: note.display().to_string(),
        title: meta.0.clone(),
        trigger: meta.1.clone(),
        report,
        error,
        late_minutes: 0,
    };
    if !notify::notify_fired(&run) {
        eprintln!("{}",tr!("notee: 警告: 桌面通知发送失败（notify-send 不可用、超时或返回非零）","notee: warning: desktop notification failed (notify-send missing, timed out or exited unsuccessfully)"));
    }
}

fn run_workspace(action: Option<&WorkspaceAction>, json_mode: bool) -> Result<(), NoteeError> {
    match action {
        Some(WorkspaceAction::Add { path }) => workspace::add_workspace_cli(path, json_mode),
        Some(WorkspaceAction::Remove { path }) => workspace::remove_workspace_cli(path, json_mode),
        None => workspace::print_workspace_list(json_mode),
    }
}

fn run_deps(cli: &Cli, note: &Path, reverse: bool) -> Result<(), NoteeError> {
    use notee_core::{depends, exec::read_note_in, preview::review_id};
    let (root, note) = resolve_root(note, cli.root.as_deref())?;
    let lang = language::current();
    if reverse {
        let consumers = depends::consumers(&root, &note, lang)?;
        if cli.json {
            println!(
                "{}",
                json!({"ok": true, "command": "deps", "note": note.to_string_lossy(), "consumers": consumers})
            );
        } else if consumers.is_empty() {
            println!(
                "{}",
                tr!(
                    "没有直接使用这篇笔记的 @depends",
                    "No direct @depends users"
                )
            );
        } else {
            for item in consumers {
                println!(
                    "{:?}:{} · @depends {} = [[{}]]",
                    item.source, item.line, item.var, item.target
                );
            }
        }
    } else {
        let (path, source, doc) = read_note_in(&note, lang)?;
        let dependencies = depends::inspect(&root, &path, &doc, lang)?;
        if cli.json {
            println!(
                "{}",
                json!({"ok": true, "command": "deps", "note": path.to_string_lossy(),
                "review_id": review_id(&path, &source), "dependencies": dependencies})
            );
        } else if dependencies.is_empty() {
            println!("{}", tr!("没有 @depends 声明", "No @depends declarations"));
        } else {
            for item in dependencies {
                println!("{}", item.description(lang));
            }
        }
    }
    Ok(())
}

fn run_preview(cli: &Cli, note: &Path, inputs: &[String], cached: bool) -> Result<(), NoteeError> {
    let (root, note) = resolve_root(note, cli.root.as_deref())?;
    let lang = language::current();
    let mut preview = notee_core::preview::Preview::read(&root, &note, lang);
    if !cached {
        preview.verify(&cli.python, &parse_inputs(inputs)?, None, lang);
    }
    if cli.json {
        println!(
            "{}",
            json!({"ok": true, "command": "preview", "note": note.to_string_lossy(),
            "preview": preview})
        );
    } else {
        println!("{}", preview.display(lang));
    }
    Ok(())
}

fn run_inspect(root: Option<&Path>, note: &Path, json_mode: bool) -> Result<(), NoteeError> {
    let (_vault_root, note_abs) = resolve_root(note, root)?;
    let info = inspect_note_in(&note_abs, language::current())?;
    if json_mode {
        let mut payload = serde_json::to_value(&info).map_err(|error| {
            NoteeError::Invalid(message!(
                "序列化笔记信息失败：{error}",
                "failed to serialize inspect output: {error}"
            ))
        })?;
        if let Some(object) = payload.as_object_mut() {
            object.insert("ok".to_string(), json!(true));
            object.insert("command".to_string(), json!("inspect"));
        }
        println!(
            "{}",
            serde_json::to_string(&payload).unwrap_or_else(|_| "{}".to_string())
        );
    } else {
        print_note_info(&info);
    }
    Ok(())
}

fn print_note_info(info: &NoteInfo) {
    let lang = language::current();
    println!("{} {}", localized!(lang, "笔记：", "note:"), info.note);
    println!("{} {}", localized!(lang, "标题：", "title:"), info.title);
    println!(
        "{} {}",
        localized!(lang, "代码块：", "blocks:"),
        info.blocks
    );
    if let Some(collection) = &info.collection {
        println!("{} {collection}", localized!(lang, "合集：", "collection:"));
    }
    if !info.tags.is_empty() {
        println!(
            "{} {}",
            localized!(lang, "标签：", "tags:"),
            info.tags.join(", ")
        );
    }
    for (key, value) in &info.properties {
        println!(
            "{} {key} = {value:?}",
            localized!(lang, "属性：", "property:")
        );
    }
    for input in &info.inputs {
        match &input.default {
            Some(default) => println!(
                "{} {} = {default:?}",
                localized!(lang, "输入：", "input:"),
                input.name
            ),
            None => println!(
                "{} {} {}",
                localized!(lang, "输入：", "input:"),
                input.name,
                localized!(lang, "（必填）", "(required)")
            ),
        }
    }
    for query in &info.queries {
        let mut parts = Vec::new();
        if !query.collections.is_empty() {
            parts.push(format!("collection={:?}", query.collections));
        }
        if !query.tags.is_empty() {
            parts.push(format!("tag={:?}", query.tags));
        }
        for condition in &query.properties {
            parts.push(format!(
                "{}{}{:?}",
                condition.key,
                condition.op.as_str(),
                condition.values
            ));
        }
        parts.push(format!("sort={}", query.sort));
        println!(
            "{} {} ({})",
            localized!(lang, "查询：", "query:"),
            query.var,
            parts.join(", ")
        );
    }
    for trigger in &info.triggers {
        println!("{} {trigger}", localized!(lang, "触发器：", "trigger:"));
    }
    if let Some(output) = &info.output {
        println!("{} {output}", localized!(lang, "输出：", "output:"));
    }
}

fn parse_inputs(raw: &[String]) -> Result<BTreeMap<String, String>, NoteeError> {
    parse_pairs(raw, "--input")
}

fn parse_pairs(raw: &[String], flag: &str) -> Result<BTreeMap<String, String>, NoteeError> {
    let mut inputs = BTreeMap::new();
    for item in raw {
        let (key, value) = item.split_once('=').ok_or_else(|| {
            NoteeError::Input(message!(
                "{flag} 应为 KEY=VALUE，实际为 `{item}`",
                "{flag} expects KEY=VALUE, got `{item}`"
            ))
        })?;
        if key.is_empty() {
            return Err(NoteeError::Input(message!(
                "{flag} 的键名不能为空：`{item}`",
                "{flag} has an empty key: `{item}`"
            )));
        }
        if inputs.insert(key.to_string(), value.to_string()).is_some() {
            return Err(NoteeError::Input(message!(
                "{flag} 的键名 `{key}` 重复",
                "duplicate {flag} key `{key}`"
            )));
        }
    }
    Ok(inputs)
}

fn print_human(outcome: &Outcome) {
    if !outcome.stdout.is_empty() {
        let mut stdout = std::io::stdout().lock();
        let _ = stdout.write_all(outcome.stdout.as_bytes());
        let _ = stdout.flush();
    }
    if !outcome.stderr.is_empty() {
        let mut stderr = std::io::stderr().lock();
        let _ = stderr.write_all(outcome.stderr.as_bytes());
        let _ = stderr.flush();
    }
    if !outcome.ok {
        if let Some(error) = &outcome.error {
            eprintln!("notee: {error}");
        }
    }
}
