use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;

use clap::{Parser, Subcommand};
use notee_core::{
    check_note, inspect_note, resolve_root, run_note, CheckOptions, NoteInfo, NoteeError,
    RunOptions,
};
use serde_json::json;

mod daemon;
mod links;
mod notify;
mod quick;
mod tui;
mod workspace;

#[derive(Parser, Debug)]
#[command(
    name = "notee",
    version,
    about = "Executable Markdown notes: plain text by default, @py blocks compiled and run explicitly"
)]
struct Cli {
    /// Vault root (default: nearest ancestor with a .notee marker, else the note's directory)
    #[arg(long, global = true, value_name = "DIR")]
    root: Option<PathBuf>,

    /// Python interpreter to use
    #[arg(long, global = true, value_name = "CMD", default_value = "python3")]
    python: String,

    /// Execution timeout in seconds
    #[arg(long, global = true, value_name = "SECS", default_value_t = 30.0)]
    timeout: f64,

    /// Emit one JSON object on stdout
    #[arg(long, global = true)]
    json: bool,

    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand, Debug)]
enum Command {
    /// Parse the note and syntax-check its @py blocks without executing code
    Check {
        /// Path to the note (.md)
        note: PathBuf,
    },
    /// Compile and run the note's @py blocks
    Run {
        /// Path to the note (.md)
        note: PathBuf,
        /// Value for an `@input name` declaration; repeat for multiple inputs
        #[arg(long = "input", value_name = "KEY=VALUE")]
        inputs: Vec<String>,
    },
    /// Parse a note and print its metadata (inputs, queries, triggers, output)
    Inspect {
        /// Path to the note (.md)
        note: PathBuf,
    },
    /// Open the interactive terminal UI (collection overview, reader, editor)
    Tui,
    /// Write a quick note in the current terminal, then file it into a collection
    Quick,
    /// Internal: collection picker used by `notee quick`
    PickDraft,
    /// Run the @trigger scheduler daemon
    Daemon {
        /// Evaluate triggers once for the current minute and exit
        #[arg(long)]
        once: bool,
    },
    /// Show recent execution history from .state/history.jsonl
    History {
        /// Show at most this many recent entries
        #[arg(long, default_value_t = 20)]
        limit: usize,
    },
    /// List @trigger declarations in the vault with their next run time
    Triggers,
    /// Emit the vault wikilink index (notes, headings, links, backlinks, stats)
    Links {
        /// Read this note's current contents from stdin (unsaved editor buffer overlay)
        #[arg(long = "stdin-note", value_name = "NOTE")]
        stdin_note: Option<PathBuf>,
    },
}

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

fn main() -> ExitCode {
    let cli = Cli::parse();
    let direct = match &cli.command {
        Command::Tui => Some(("tui", tui::run(cli.root.as_deref()))),
        Command::Quick => Some(("quick", quick::run_quick(cli.root.as_deref()))),
        Command::PickDraft => Some(("pick-draft", quick::run_pick_draft(cli.root.as_deref()))),
        Command::Daemon { once } => Some((
            "daemon",
            timeout_duration(&cli).and_then(|timeout| {
                daemon::run_daemon(cli.root.as_deref(), *once, cli.json, &cli.python, timeout)
            }),
        )),
        Command::Inspect { note } => {
            Some(("inspect", run_inspect(cli.root.as_deref(), note, cli.json)))
        }
        Command::History { limit } => Some((
            "history",
            daemon::run_history(cli.root.as_deref(), *limit, cli.json),
        )),
        Command::Triggers => Some((
            "triggers",
            daemon::run_triggers(cli.root.as_deref(), cli.json),
        )),
        Command::Links { stdin_note } => Some((
            "links",
            links::run_links(cli.root.as_deref(), stdin_note.as_deref(), cli.json),
        )),
        _ => None,
    };
    if let Some((command_name, result)) = direct {
        return match result {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                if cli.json {
                    let payload = json!({
                        "ok": false,
                        "command": command_name,
                        "error": {
                            "kind": error.kind(),
                            "message": error.to_string(),
                        },
                    });
                    println!(
                        "{}",
                        serde_json::to_string(&payload)
                            .unwrap_or_else(|_| "{\"ok\":false}".to_string())
                    );
                } else {
                    eprintln!("notee: {error}");
                }
                ExitCode::from(1)
            }
        };
    }
    let json_mode = cli.json;
    let command_name = match &cli.command {
        Command::Check { .. } => "check",
        Command::Run { .. } => "run",
        Command::Tui
        | Command::Quick
        | Command::PickDraft
        | Command::Inspect { .. }
        | Command::Daemon { .. }
        | Command::History { .. }
        | Command::Triggers
        | Command::Links { .. } => unreachable!(),
    };

    match execute(&cli) {
        Ok(outcome) => {
            if json_mode {
                print_json(&outcome);
            } else {
                print_human(&outcome);
            }
            if outcome.ok {
                ExitCode::SUCCESS
            } else {
                ExitCode::from(1)
            }
        }
        Err(error) => {
            if json_mode {
                let payload = json!({
                    "ok": false,
                    "command": command_name,
                    "error": {
                        "kind": error.kind(),
                        "message": error.to_string(),
                    },
                });
                println!(
                    "{}",
                    serde_json::to_string(&payload)
                        .unwrap_or_else(|_| "{\"ok\":false}".to_string())
                );
            } else {
                eprintln!("notee: {error}");
            }
            ExitCode::from(1)
        }
    }
}

fn execute(cli: &Cli) -> Result<Outcome, NoteeError> {
    let timeout = timeout_duration(cli)?;

    match &cli.command {
        Command::Check { note } => {
            let (_root, note_abs) = resolve_root(note, cli.root.as_deref())?;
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
        Command::Run { note, inputs } => {
            let inputs = parse_inputs(inputs)?;
            let (root, note_abs) = resolve_root(note, cli.root.as_deref())?;
            let report = run_note(
                &note_abs,
                &RunOptions {
                    root,
                    python: cli.python.clone(),
                    timeout,
                    inputs,
                    trigger: None,
                },
            )?;
            Ok(Outcome {
                ok: report.ok,
                command: "run",
                note: note_abs.display().to_string(),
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
            })
        }
        Command::Tui
        | Command::Quick
        | Command::PickDraft
        | Command::Inspect { .. }
        | Command::Daemon { .. }
        | Command::History { .. }
        | Command::Triggers
        | Command::Links { .. } => {
            unreachable!("direct commands are handled before execute")
        }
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
    for input in &info.inputs {
        match &input.default {
            Some(default) => println!("input: {} = {default:?}", input.name),
            None => println!("input: {} (required)", input.name),
        }
    }
    for query in &info.queries {
        println!(
            "query: {} (collection={:?}, tag={:?}, sort={})",
            query.var, query.collections, query.tags, query.sort
        );
    }
    for trigger in &info.triggers {
        println!("trigger: {trigger}");
    }
    if let Some(output) = &info.output {
        println!("output: {output}");
    }
    if let Some(notify) = &info.notify {
        if notify.is_empty() {
            println!("notify: (default body from stdout first line)");
        } else {
            println!("notify: {notify}");
        }
    }
}

fn timeout_duration(cli: &Cli) -> Result<Duration, NoteeError> {
    if !cli.timeout.is_finite() || cli.timeout <= 0.0 {
        return Err(NoteeError::Invalid(
            "--timeout must be a positive number of seconds".to_string(),
        ));
    }
    Ok(Duration::from_secs_f64(cli.timeout))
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

fn print_json(outcome: &Outcome) {
    let payload = json!({
        "ok": outcome.ok,
        "command": outcome.command,
        "note": outcome.note,
        "blocks": outcome.blocks,
        "stdout": outcome.stdout,
        "stderr": outcome.stderr,
        "exit_code": outcome.exit_code,
        "duration_ms": outcome.duration_ms,
        "state_path": outcome.state_path,
        "output_path": outcome.output_path,
        "output_written": outcome.output_written,
        "inputs": outcome.inputs,
        "error": outcome.error,
    });
    println!(
        "{}",
        serde_json::to_string(&payload).unwrap_or_else(|_| "{}".to_string())
    );
}
