use std::collections::BTreeMap;
use std::io::Write;
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

use clap::{Parser, Subcommand};
use notee_core::{check_note, resolve_root, run_note, CheckOptions, NoteeError, RunOptions};
use serde_json::json;

mod daemon;
mod quick;
mod tui;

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
    /// Open the interactive terminal UI (collection overview, reader, editor)
    Tui,
    /// Open a floating quick-note editor, then file the draft into a collection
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
        Command::History { limit } => Some((
            "history",
            daemon::run_history(cli.root.as_deref(), *limit, cli.json),
        )),
        Command::Triggers => Some((
            "triggers",
            daemon::run_triggers(cli.root.as_deref(), cli.json),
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
        | Command::Daemon { .. }
        | Command::History { .. }
        | Command::Triggers => unreachable!(),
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
        | Command::Daemon { .. }
        | Command::History { .. }
        | Command::Triggers => {
            unreachable!("direct commands are handled before execute")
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
