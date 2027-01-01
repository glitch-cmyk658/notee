# Scheduled triggers, daemon, and reminders

> For the command reference, see [cli.en.md](cli.en.md); for the implementation history, see [history.md](history.md) (Chinese) §7.3, §7.9, and §7.10.

## @trigger, daemon, and run history

Add `@trigger` to a note, and the resident `notee daemon` runs it at the scheduled time through the same pipeline as a manual run: the same Python compile/execute path, timeout, `@output`, and state files.

```markdown
@trigger every day 08:00
@input who="world"

@py
print(f"Good morning, {who}")
@end
```

There are three forms, all using local time:

| Form | Meaning |
|---|---|
| `@trigger at 21:30` | One-shot: fires the next time 21:30 arrives; the same note content will not fire again until the note changes |
| `@trigger every day 21:30` | Fires every day at 21:30 |
| `@trigger cron="30 21 * * *"` | Standard five-field cron (minute hour day month weekday); supports `*`, lists, `a-b` ranges, and `/step`; Sunday can be `0` or `7`; when both day and weekday are restricted, uses Vixie cron's "either matches" semantics |

- A note can declare multiple `@trigger` lines; when several triggers are due in the same minute, the note runs only once.
- **Every `@input` in a scheduled note must have a default value**; notes without defaults are skipped and shown as `disabled` in `notee triggers`.
- **Desktop notifications**: for each scheduled `@trigger`, the daemon calls `notify-send --app-name=NoteE`. Installed builds use the NoteE icon, falling back to the system `dialog-information` icon if unavailable. The notification is sent automatically (the `@notify` directive was removed and is no longer needed). The title is the note title. The body prefers the first nonempty stdout line (leading `#` stripped, at most 200 characters), falls back to the written `@output` file name, then to `定时提醒 · <trigger>` (localized as "scheduled reminder · <trigger>"); failed runs and pre-execution errors show `运行失败：…` ("run failed: …"). A reminder note with no `@py` block (only a title and `@trigger`) succeeds directly without starting Python. Manual `notee run` / nvim `:ce` runs do not notify; `notee run note.md --notify` sends a test notification through the same path (pre-execution errors such as parse errors, missing required `@input`, a missing note, or a malformed `--input` also send a "run failed" notification; global usage errors such as `--timeout` only report a CLI error; trigger state is not consumed). A working `notify-send` and notification service (such as Noctalia) are required. Each send waits at most 3 seconds and terminates the sender on timeout. That limit does not affect how long the banner is displayed. If sending fails, scheduled `@trigger` runs silently skip the notification, `run --notify` reports failure, and `notee remind` warns and retries the next minute.
- **Check an alarm ahead of time**: `notee triggers` shows each trigger's status and next run time, plus **that trigger's own last run result** (falling back to the note's most recent manual run marked `(manual)` when no scheduled record exists). At the top it shows whether the daemon is running, the heartbeat age, and whether the current workspaces are being watched; when the daemon is not running it warns that `@trigger` will not fire automatically. To verify an action or notification immediately, use `notee run note.md --notify` instead of waiting.
- **Missed runs catch up once**: every minute the daemon writes a heartbeat to each watched vault's `.state/daemon.json` (`heartbeat_ms` means it is alive; `evaluated_ms` means the last fully evaluated minute). After sleep, shutdown, or a daemon pause, startup/wakeup looks back to `evaluated_ms` for occurrences missed within the last 24 hours and fires only the most recent one per trigger (it does not replay every missed minute). Catch-up runs carry `（补发）` / `(late)` in history and prefix the notification body with `补发 · `. A one-shot `at` note created or modified after a missed time does not backfill the past occurrence (creation/edit within the current minute still fires on time); it waits for the next `next_run_ms`.
- **Only one daemon runs per vault at a time**: each tick acquires `<vault>/.state/daemon.lock` (flock); if the lock is unavailable, that vault is skipped with a warning (a global daemon skips only that vault and continues with the others; `daemon --once` uses the same lock). Thus starting `notee daemon --root DIR` or `--once` while the systemd service is running will not double-fire triggers. Only the lock-holding daemon writes the heartbeat; locks and heartbeats for different vaults are independent.
- Commands:

  ```bash
  notee triggers                              # @triggers + daemon heartbeat + last result for all registered workspaces (--root DIR for one vault)
  notee run ~/notes/circuits.md --notify      # Try a run immediately and send the same notification as @trigger
  notee daemon                                # Resident scheduler for all registered workspaces (usually managed by systemd)
  notee history --limit 10                    # Recent run history (manual + scheduled; aggregates all workspaces by default)
  ```

- Derived data lives under `.state/` (excluded from note scanning):
  - `.state/<relative-note-path>.json`: latest run state; `trigger` holds the trigger expression, or `null` for a manual run.
  - `.state/history.jsonl`: one appended line per completed run (manual `run`/`:ce` and scheduled runs), keeping roughly 500–550 entries (trimmed to the latest 500 when exceeding 550; appends and trimming use a file lock so concurrent daemon and manual runs do not lose records). Captured stdout/stderr in history is capped at 16 KiB per run; full output remains in the latest state file. History is derived data: write failures only warn on stderr and do not affect the run result or trigger state.
  - `.state/triggers.json`: scheduler state (last fired minute per trigger, content fingerprint for one-shot `at`); deleting it can at most re-arm a one-shot trigger and never affects note content.
  - `.state/daemon.json`: the current vault's daemon heartbeat (`version`/`pid`/`heartbeat_ms`/`evaluated_ms`), used by `notee triggers` to judge watch status and by catch-up after restart; deleting it only makes the running daemon rewrite it next minute (or, after a restart, consider only the current minute).
  - `.state/daemon.lock`: per-vault scheduler lock (flock, released automatically on process exit); daemons that cannot acquire it skip that vault.
  - `.state/vault-index.json`: the Rust-side parse cache shared by `@query`, the TUI, `quick` collection selection, `triggers`/daemon, `links`, and `search` (relative path, size, mtime, ctime, title, body, collections/tags/custom properties, triggers, required inputs). It is validated by file size + mtime + ctime (Unix); Markdown remains the source of truth, and a deleted/corrupt/outdated index rebuilds automatically. If a backup/restore preserving mtime or a coarse-timestamp filesystem leaves stale results, delete the file to rebuild it.
- The vault-root `.notee-collections.json` records only empty collections created explicitly in the TUI (`{"version":1,"collections":["…"]}`), so collections with no notes remain in the collection tabs and `quick`'s collection picker, and `notee workspace` counts include them. A corrupt or too-new file reports an error and is never overwritten. Collections that contain notes continue to follow `@property collection` in those notes.
- The optional `.notee-properties.json` at the vault root declares comparison/sort order for custom properties: `{"version":1,"orders":{"priority":["P3","P2","P1"],"status":["todo","doing","done"]}}` (arrays run low to high and affect only `@query` conditions and sorting; unknown values sort after declared values; a missing file or `version:0` is treated as 1, while `>1` or invalid syntax is rejected with an error; without this file, numbers compare numerically and everything else compares as strings).
- Long-running operation: `notee daemon` is a normal foreground process and does not depend on a particular init system or desktop environment. Run it from your own startup mechanism (session script, tmux, etc.). If you use systemd, the repository includes an optional user-service template at [`packaging/notee-daemon.service`](../packaging/notee-daemon.service):

  ```bash
  cp packaging/notee-daemon.service ~/.config/systemd/user/
  # Edit /path/to/notee and /path/to/vault
  systemctl --user daemon-reload
  systemctl --user enable --now notee-daemon.service
  journalctl --user -u notee-daemon.service -f
  ```

  One service instance is enough: without `--root`, the daemon rereads the workspace registry every minute and watches all registered vaults (a newly registered vault joins on the next minute; a removed vault stops being watched). Add `--root DIR` to watch a single vault. `notee workspace` can inspect/add/remove the registry at any time. The same daemon also delivers `notee remind` reminders; reminders do not depend on workspaces, so even with no registered vaults the daemon keeps delivering them (it only notes that no workspaces are registered). Scheduled runs for each vault execute on independent threads, so a long-running note in one vault does not delay other vaults or reminder delivery (a vault whose previous tick is still running skips the minute and catches up on the next one).

## One-line reminders (`notee remind`)

For when you do not want to create a note or open a vault:

```bash
notee remind 17:00 Take medicine        # Today at 17:00; moves to tomorrow if already past
notee remind tomorrow 09:30 Submit work # Tomorrow at 09:30 (also accepts "明天 09:30 交作业")
notee remind daily 08:00 Breakfast      # Every day at 08:00 (also accepts "每天 08:00 吃药")
notee remind                            # List current reminders (with IDs) and service status
notee remind cancel 3                   # Cancel reminder 3
```

- Times use 24-hour `HH:MM` (`8:00` also works) and must come first (`daily`/`tomorrow`/`每天`/`明天` may optionally precede the time). All words after the time form the reminder text; quotes are usually unnecessary (use shell quoting to preserve extra spaces or words beginning with `-` or containing other special characters). If the text looks like an option (starts with `-`) or is literally `--json`, put `--` before it: `notee remind 17:00 -- -xcontent`. Without a prefix, the time means the next `HH:MM`: today if still in the future, otherwise tomorrow.
- Reminders live independently in `~/.local/state/notee/reminders.json` (honoring `XDG_STATE_HOME`) and do not depend on any vault or workspace. They are separate from note `@trigger` entries and do not affect each other.
- The resident daemon (`notee-daemon.service` or `notee daemon`) sends desktop notifications on time through the same `notify-send` pipeline as `@trigger`: the title is the reminder text, and the body is `定时提醒 · 每天 08:00` / `定时提醒 · 今天 17:00` (localized equivalents). The top of `notee remind` shows whether the reminder service is running and explicitly warns that notifications will not appear when it is not; adding a reminder while the service is stopped also warns on stderr.
- Missed reminders catch up: after sleep, shutdown, or a daemon pause, a one-shot reminder fires once the next time the daemon runs; daily reminders fire only the most recent missed occurrence (they do not replay every missed day). Catch-up notification bodies start with `补发 · `, and the daily reminder list shows the last fired time (`上次 时间`). If `notify-send` fails (for example, the notification service is not ready), the reminder is not swallowed: the daemon warns and retries every minute until delivery succeeds, then removes a one-shot reminder or records the daily reminder's last minute.
- One-shot reminders disappear from the list after firing; daily reminders stay, with stable, non-reused IDs (after cancelling #2, the rest remain #1/#3/#4).
- With multiple daemons, reading, notifying, and writing back reminders are serialized with a file lock so notifications are not duplicated. The daemon writes the reminder-service heartbeat every minute to `~/.local/state/notee/remind-daemon.json`.
