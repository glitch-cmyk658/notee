use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::{Parser, Subcommand};
use notee_core::{
    check_note, inspect_note, resolve_root, run_note, CheckOptions, NoteInfo, NoteeError,
    RunOptions, TriggerRun,
};
use serde::Serialize;
use serde_json::json;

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
    about = "Executable Markdown notes: plain text by default, @py blocks compiled and run explicitly",
    after_help = "Running `notee` without a subcommand opens the TUI (same as `notee tui`)."
)]
struct Cli {
    /// Single-workspace scope for triggers/history/daemon; for notes, the vault root
    #[arg(long, global = true, value_name = "DIR")]
    root: Option<PathBuf>,

    /// Python interpreter to use
    #[arg(long, global = true, value_name = "CMD", default_value = "python3")]
    python: String,

    /// Execution timeout in seconds (overrides settings, default 30)
    #[arg(long, global = true, value_name = "SECS")]
    timeout: Option<f64>,

    /// Emit one JSON object on stdout (machine interface)
    #[arg(long, global = true, hide = true)]
    json: bool,

    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand, Debug)]
enum Command {
    /// Create ./notee-demo/ and run its built-in Python task board once
    Demo,
    /// Diagnose the environment and workspaces without changing notes or caches
    Doctor,
    /// Write a quick note in the current terminal, then file it into a collection
    Quick,
    /// Set a reminder in one line, list reminders, or cancel one
    #[command(
        after_help = "Examples:\n  notee remind 17:00 去看电路实验\n  notee remind tomorrow 09:30 交作业\n  notee remind daily 08:00 吃药\n  notee remind\n  notee remind cancel 3"
    )]
    Remind {
        /// 17:00 内容 | tomorrow 09:30 内容 | daily 08:00 内容 | cancel <编号>
        #[arg(value_name = "ARGS", num_args = 0..)]
        args: Vec<String>,
    },
    /// Open the interactive terminal UI (workspace picker, collection overview, reader)
    Tui {
        /// Write the current workspace root here on exit (for shell integration)
        #[arg(long = "cwd-file", value_name = "PATH", hide = true)]
        cwd_file: Option<PathBuf>,
    },
    /// Compile and run the note's @py blocks
    Run {
        /// Path to the note (.md)
        note: PathBuf,
        /// Value for an `@input name` declaration; repeat for multiple inputs
        #[arg(long = "input", value_name = "KEY=VALUE")]
        inputs: Vec<String>,
        /// Send a desktop notification with the result (same path as @trigger; trigger state is untouched)
        #[arg(long)]
        notify: bool,
    },
    /// Parse the note and syntax-check its @py blocks without executing code
    Check {
        /// Path to the note (.md)
        note: PathBuf,
    },
    /// Full-text search across notes (defaults to every registered workspace)
    Search {
        /// Words to search for (all must match, case-insensitive); use --regex for a pattern
        #[arg(value_name = "QUERY", required = true, num_args = 1..)]
        query: Vec<String>,
        /// Treat QUERY as one case-insensitive regular expression
        #[arg(long)]
        regex: bool,
        /// Only notes in this collection (repeatable, OR; "" means 未收纳)
        #[arg(long = "collection", value_name = "NAME")]
        collection: Vec<String>,
        /// Only notes with this tag (repeatable, OR)
        #[arg(long = "tag", value_name = "TAG")]
        tag: Vec<String>,
        /// Only notes whose custom property equals KEY=VALUE (repeatable, AND)
        #[arg(long = "property", value_name = "KEY=VALUE")]
        property: Vec<String>,
        /// Maximum number of matching notes to show
        #[arg(long, default_value_t = 50)]
        limit: usize,
    },
    /// List @trigger declarations with next run time and daemon status
    Triggers,
    /// Show recent execution history from .state/history.jsonl
    History {
        /// Show at most this many recent entries
        #[arg(long, default_value_t = 20)]
        limit: usize,
    },
    /// List registered workspaces, or add/remove one
    Workspace {
        #[command(subcommand)]
        action: Option<WorkspaceAction>,
    },
    /// Run the @trigger scheduler daemon (normally managed by systemd)
    Daemon {
        /// Internal test hook: evaluate only the current minute once and exit
        #[arg(long, hide = true)]
        once: bool,
    },
    /// Run the language server on stdio (live syntax diagnostics, hover, completion, definition)
    Lsp,
    /// Parse a note and print its metadata (internal editor API)
    #[command(hide = true)]
    Inspect {
        /// Path to the note (.md)
        note: PathBuf,
    },
    /// Emit the vault wikilink index (internal editor API)
    #[command(hide = true)]
    Links {
        /// Read this note's current contents from stdin (unsaved editor buffer overlay)
        #[arg(long = "stdin-note", value_name = "NOTE")]
        stdin_note: Option<PathBuf>,
    },
}

#[derive(Subcommand, Debug)]
enum WorkspaceAction {
    /// Register an existing directory as a workspace (creates .notee if missing)
    Add {
        /// Directory to register
        path: PathBuf,
    },
    /// Remove a workspace from the registry (files are left untouched)
    Remove {
        /// Registered workspace path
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
    let cli = Cli::parse();
    let root = cli.root.as_deref();
    let Some(command) = cli.command.as_ref() else {
        if cli.json {
            return fail(
                "tui",
                &NoteeError::Invalid("`--json` 需要子命令".to_string()),
                true,
            );
        }
        return match tui::run(root, None, &cli.python, cli.timeout) {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => fail("tui", &error, false),
        };
    };
    let direct = match command {
        Command::Doctor => return doctor::run(root, &cli.python, cli.json),
        Command::Tui { cwd_file } => Some((
            "tui",
            tui::run(root, cwd_file.as_deref(), &cli.python, cli.timeout),
        )),
        Command::Quick => Some(("quick", quick::run_quick(root))),
        Command::Workspace { action } => {
            Some(("workspace", run_workspace(action.as_ref(), cli.json)))
        }
        Command::Daemon { once } => Some((
            "daemon",
            daemon::run_daemon(root, *once, cli.json, &cli.python, cli.timeout),
        )),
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
    match execute(&cli) {
        Ok(outcome) => {
            if cli.json {
                println!(
                    "{}",
                    serde_json::to_string(&outcome).unwrap_or_else(|_| "{}".into())
                );
            } else {
                print_human(&outcome);
                if matches!(command, Command::Demo) {
                    demo::guidance(outcome.ok);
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
        Command::Demo => demo::run(cli, timeouts),
        Command::Check { note } => {
            let (root, note_abs) = resolve_root(note, cli.root.as_deref())?;
            let timeout = timeouts.for_root(&root)?;
            let report = check_note(
                &note_abs,
                &CheckOptions {
                    python: cli.python.clone(),
                    timeout,
                },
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
            let report = match run_note(
                &note_abs,
                &RunOptions {
                    root,
                    python: cli.python.clone(),
                    timeout,
                    inputs,
                    trigger: None,
                },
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
        | Command::Doctor
        | Command::Quick
        | Command::Remind { .. }
        | Command::Workspace { .. }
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
        eprintln!("notee: 警告: 桌面通知发送失败（notify-send 不可用、超时或返回非零）");
    }
}

fn run_workspace(action: Option<&WorkspaceAction>, json_mode: bool) -> Result<(), NoteeError> {
    match action {
        Some(WorkspaceAction::Add { path }) => workspace::add_workspace_cli(path, json_mode),
        Some(WorkspaceAction::Remove { path }) => workspace::remove_workspace_cli(path, json_mode),
        None => workspace::print_workspace_list(json_mode),
    }
}

fn run_inspect(root: Option<&Path>, note: &Path, json_mode: bool) -> Result<(), NoteeError> {
    let (_vault_root, note_abs) = resolve_root(note, root)?;
    let info = inspect_note(&note_abs)?;
    if json_mode {
        let mut payload = serde_json::to_value(&info).map_err(|error| {
            NoteeError::Invalid(format!("failed to serialize inspect output: {error}"))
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
    println!("note: {}", info.note);
    println!("title: {}", info.title);
    println!("blocks: {}", info.blocks);
    if let Some(collection) = &info.collection {
        println!("collection: {collection}");
    }
    if !info.tags.is_empty() {
        println!("tags: {}", info.tags.join(", "));
    }
    for (key, value) in &info.properties {
        println!("property: {key} = {value:?}");
    }
    for input in &info.inputs {
        match &input.default {
            Some(default) => println!("input: {} = {default:?}", input.name),
            None => println!("input: {} (required)", input.name),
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
        println!("query: {} ({})", query.var, parts.join(", "));
    }
    for trigger in &info.triggers {
        println!("trigger: {trigger}");
    }
    if let Some(output) = &info.output {
        println!("output: {output}");
    }
}

fn parse_inputs(raw: &[String]) -> Result<BTreeMap<String, String>, NoteeError> {
    let mut inputs = BTreeMap::new();
    for item in raw {
        let (key, value) = item
            .split_once('=')
            .ok_or_else(|| NoteeError::Input(format!("--input expects KEY=VALUE, got `{item}`")))?;
        if key.is_empty() {
            return Err(NoteeError::Input(format!(
                "--input has an empty key: `{item}`"
            )));
        }
        if inputs.insert(key.to_string(), value.to_string()).is_some() {
            return Err(NoteeError::Input(format!("duplicate --input key `{key}`")));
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
