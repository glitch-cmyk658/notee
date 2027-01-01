# TUI and quick notes

[简体中文](tui.md) · **English**

> Covers `notee tui` and `notee quick`. For the implementation history, see [history.md](history.md) (Chinese) §7.2, §7.11, and §7.12.

## Interface and key bindings

The default key bindings are listed below. You can change keys and adjust colors in [global settings](settings.en.md#shortcuts-and-colors); the on-screen hints update accordingly.

Both `notee` and `notee tui` look for a vault in this order. An explicit `--root DIR` takes priority over `NOTEE_ROOT`. If neither is set, NoteE searches the current directory and its parents for the nearest `.notee` marker. If it finds none, it opens the workspace picker.

> **Opening a vault registers it automatically**, even when NoteE finds it from the current directory. The daemon can then run scheduled notes in that vault. Only open [trusted vaults](../README.en.md#security-model).

- **Workspace picker**: lists registered vaults (most recently opened first, showing path, note count, collection count, last-opened time, and last collection); `j/k` (or arrow keys) select, and `Enter` enters and restores the last collection; `a` prompts for a directory path (supports `~`) to create/add a workspace and open it immediately — nonexistent directories are created recursively, and a missing `.notee` marker is added automatically before registering; `Esc` cancels input; `q` quits; when opened from inside a vault via `w`, `Esc`/`q` returns to the current vault.
- **Collection overview**: a horizontal row of collection tabs at the top (the current collection is bold and underlined; others have a thin underline), with `[Inbox]` (notes without `@property collection`) last; note cards below show title, tags, custom properties (`key=value`), relative time, and a body preview. Collections mainly come from each note's `@property collection`; pressing `c` in the TUI creates an empty collection (stored in the vault root `.notee-collections.json`; it is kept even with no notes and after restarting, and `quick`'s collection picker can select it too).
- Key bindings: `←/→` or `h/l` (`Tab`/`Shift+Tab`) switch collections; `/` [searches the current vault](#search-by-property) (a popup takes keywords or filters, `Enter` searches, `Esc` cancels; the result page shows matching notes and matched lines as `L<line>: <snippet>`, `j/k` or arrow keys select, `g/G` jump to the first/last item, `Enter` opens the reader scrolled to the first match, `e` edits, `/` changes the query, and `Esc`/`q` returns to the original list; in the reader, `q`/`Esc` returns to the search results); `t` opens the trigger overlay (lists every `@trigger` in the vault: status, next run, note title, expression; sorted by next run time; `j/k` or arrow keys select, `g/G` jump to first/last, `Enter` opens the corresponding note in the reader, `r` refreshes, `Esc`/`q` closes; the bottom of the overlay shows the selected note's path and the reason for `disabled`/`never`/`fired`); `j/k` (or arrow keys) select; `g/G` jump to first/last; `Enter` opens the read-only reader; `e` edits the current note (the selected note in the list, or the note being viewed in the reader; it prefers [global `tui.editor`](settings.en.md), falling back to `$VISUAL`/`$EDITOR`, then `nvim`; after the editor exits, NoteE reloads automatically and keeps the collection, selection, and reader scroll position); `n` creates a new note (a popup asks for a title, `Enter` creates, `Esc` cancels: the note goes into the current collection tab, and under `[Inbox]` no collection property is written; the filename is sanitized from the title, duplicates get `-2`, and only a `# Title` skeleton is created — write the body in the editor); `c` creates a new collection (a popup asks for a name, `Enter` creates it and switches to that collection tab, `Esc` cancels; empty collections are kept so you can later press `n` inside one; names cannot be empty, cannot use the reserved tab name `未收纳`, and are limited to 60 characters; entering an existing collection name switches to it directly without modifying the list file); `w` switches to the workspace picker (`Esc` returns to the current vault); `q` quits. `e`/`t`/`w` also work in the reader.
- When there are too many collection tabs or names are too long to fit on one line, the tab bar scrolls around the current collection, with `…` on either side to indicate hidden collections; a single collection name wider than the full row is truncated with `…`, and the current collection always stays visible.
- **Read-only reader and syntax highlighting**: in the reader, `j/k` scrolls, `PgUp/PgDn` (or `u`/`d`) pages, `g/G` jumps to the start/end, `e` edits the current note, and `q`/`Esc` returns to the list; Markdown syntax highlighting (headings are uniformly cyan and bold, `#` dark gray, bold/italic/strikethrough, inline code, `>` quotes with a cyan marker and dark-gray italic body, lists/tasks, fenced code blocks), directive lines (`@directive` bold magenta, double-quoted strings green, numbers yellow), and lightweight `@py`/Python code highlighting (keywords bold magenta, built-ins and types blue, function calls cyan, strings green, `True/False/None` and numbers yellow, comments dark-gray italic, multiline triple quotes; no extra dependencies), with color roles aligned with the Neovim side; `[[...]]` highlighting takes precedence, and the bottom shows the total link count.
- **Leave the shell in the workspace directory (like yazi's `--cwd-file`)**: `notee tui --cwd-file PATH` writes the current workspace root to `PATH` on exit (nothing is written if no workspace was entered). Wrapping the command in your shell lets you press `q` and stay in the selected workspace directory, as with yazi. For example, in fish:

  ```fish
  function notee
      if test (count $argv) -eq 0; or test "$argv[1]" = tui
          set -l tmp (mktemp -t notee-cwd.XXXXXX)
          command notee $argv --cwd-file="$tmp"
          set -l cwd (string trim -- (cat -- "$tmp" 2>/dev/null))
          rm -f -- "$tmp"
          if test -n "$cwd"; and test -d "$cwd"; and test "$cwd" != "$PWD"
              cd -- "$cwd"
          end
      else
          command notee $argv
      end
  end
  ```

- **Quick notes**: `notee quick` writes a draft in the current terminal using **your own Neovim configuration** (`nvim/quick.lua` only layers auto-save and hints through `-c`; it does not change colors, keymaps, or plugins; the draft auto-saves when leaving insert mode, losing focus, leaving the buffer, or exiting, plus a once-per-second fallback). After exiting Neovim (`:wq` / `:q`), choose a workspace and then a collection in the same terminal (existing collections — including empty collections created in the TUI — plus a new collection or no collection; after choosing a workspace, `←`/`h` returns to change vaults); pressing `Esc` to skip keeps the draft, so the next `quick` resumes it; after choosing a collection, the draft becomes a new note in that workspace root (the filename comes from the draft's title line, skipping `@` directives; if the draft already declares a collection, its `@property` is preserved), and the draft is cleared. Without `--root`, the draft lives in the global state directory at `~/.local/state/notee/quick-draft.md`, and the workspace list defaults to the vault containing the current cwd (or the most recently used vault if none); with `--root`/`NOTEE_ROOT`, workspace selection is skipped and the draft is stored in that vault's `.state/quick-draft.md`. Only one `quick` window can edit or file a given draft at a time. If Neovim exits with an error or NoteE cannot read the draft, the saved file is kept. Closing the terminal abruptly can lose changes made since the last autosave.
- Desktop/terminal integration (optional): NoteE does not bind to any desktop environment, window manager, or terminal emulator. To use a shortcut or floating window, bind your preferred terminal emulator to run `notee quick` or `notee tui` in your system settings or window manager (different terminals pass commands differently; some use `-e`, while others append the command directly):

  ```text
  <your terminal> -e notee quick
  <your terminal> -e notee tui
  ```

  To open a specific vault from a desktop shortcut, use `notee tui --root ~/notes`. For the workspace picker, start outside any vault with `NOTEE_ROOT` unset and omit `--root`. To make quick notes appear in a floating window, add a floating rule for the terminal window in your window manager. These are optional personal desktop configurations, not runtime dependencies of NoteE. `notee quick` must run in an interactive terminal (outside a TTY it reports an error and tells you to wrap it with your terminal emulator), but it is not a desktop window launcher.

## Today and tasks

In the collection list, press `A` to open Today. Use `←/→`, `h/l`, `Tab`, or press `A` again to switch to All tasks. The view aggregates every collection and unfiled note in the current workspace; each note counts as one task.

```markdown
@property collection="Releases" status="doing" due="2026-12-30"
# Record the demo
```

- **Today** shows notes with `status="todo"` or `status="doing"` that are overdue or due today. It uses the local calendar date: a task is overdue only after its due date has passed, and the view updates automatically across midnight.
- **All tasks** also includes tasks due in the future, sorted by due date from earliest to latest and by relative path within the same day. `due` accepts only a valid `YYYY-MM-DD`; tasks with an invalid or missing date go last with the reason shown.
- Use `j/k` to select, `Enter` to read, and `e` to edit the source. After changing the status to `done` and exiting the editor, the task disappears from both views. Notes without a status or with another status are not shown. Press `r` to reload after external changes.
- `Esc` or `q` returns from the reader to the task list; pressing it again returns to the original collection. The view only reads properties: it does not check body checkboxes, and it does not send notifications or run code because of `due`. Reminders and scheduled execution are still controlled by `remind` and `@trigger`.

## Stale report center

Press `P` in the collection list to check saved notes in the current workspace in the background. For example, a balance report reads `@depends budget = [[Budget]]`. After you change the budget from 100 to 120 and save, the center lists the report by its relative path and identifies the changed source for `budget`.

- **Stale** reports come first. The [preview check](#result-previews) found a change in the note, inputs, dependencies, query results or execution settings.
- **Review** covers other reports needing attention, including missing required inputs, unavailable dependencies, damaged previews and failed, timed out or unfinished runs. A stale report with a failed run counts only as stale and also shows the failure.
- Notes without a preview record and successful reports with unchanged inputs are hidden. If a note cannot be read or parsed, fix the scan error and press `r` to retry.

Select with `j/k` or the arrow keys, jump with `g/G` and press `Enter` to read. Checking never runs Python. To update a report, press `R` in the reader and [confirm the run](#run-the-current-note). Use `Esc` or `q` to return to the center, `r` to check again and `Esc` or `q` to return to collections. The list shows the last check and does not watch files.

## Result previews

The reader shows the last successful output and its time below the note. Press `Enter` to jump to it or `r` to verify again. Verification runs in the background without executing Python. Changes to query results or their order show as “Stale”. A failed run shows its error separately from the previous success. To verify required inputs, use [`notee preview --input`](cli.en.md).

## Run the current note

1. In the reader, press `R` and fill in each `@input` in declaration order. Press Enter to accept a default, or use Backspace to edit and Ctrl+U to clear. Required inputs cannot be empty. Terminals with bracketed paste convert pasted newlines to spaces; pasting does not replace the confirm key. Input values are stored in the workspace's `.state` and run history, so do not enter passwords.
2. Review each `@depends` variable, link and resolved path. Press Enter to advance through long lists. Check the note path and any `@output` files that may be overwritten, then press lowercase `y` to run the whole note. Press Esc while filling in or confirming to cancel. **Python runs with your user permissions and has no sandbox; only run trusted notes.** If the file has changed, the run is refused; after closing the result, review the content again.
3. While running, NoteE waits for completion or timeout; Esc and Ctrl+C do not abort the task. The result window shows status, duration, whether files were written, stdout, and errors. Use arrow keys or `j/k` to scroll, PgUp/PgDn to page, and `g/G` to jump to the start/end. Press Esc or `q` to return and refresh the vault.

Only notes containing `@py` are supported. Runs share execution history, `--python`, and [timeout settings](settings.en.md) with manual `notee run`, and do not send desktop notifications. You can change the key in global settings under `tui.keys.run`. If an existing config already binds `R` to another action, assign a free key for running.

## Search by property

Press `/`, enter a query, and press Enter. Search covers every collection in the current workspace. For example, a note might start with:

```text
@property collection="Projects" tag="Work" project="NoteE" owner="Alex Smith" status="todo"
```

| Input in the search box | Notes found |
| --- | --- |
| `status:todo` | All open tasks; opens at the top of the note |
| `project:NoteE owner:"Alex Smith"` | Notes matching both custom properties |
| `collection:Projects tag:Work tag:Personal meeting` | Notes in the Projects collection with either the Work or Personal tag and containing “meeting” |
| `owner:""` | Notes that explicitly contain `owner=""`, excluding notes without an owner property |
| `collection:""` | Unfiled notes |
| `"status:todo"` | Notes containing the literal text `status:todo` |

- Custom properties do not need to be registered. A `key:value` acts as a filter when the key starts with an ASCII letter or underscore and continues only with ASCII letters, digits, underscores, and hyphens. `sort` is reserved. Misspelled property names also act as filters and may return zero notes.
- Tags and collections may each repeat; within one kind, any match is sufficient. Different conditions must all match; values are case-sensitive and exact. Repeating the same custom-property key prompts you to change it. Quote values containing spaces with double quotes; inside quotes, use `\"` and `\\` for a double quote and a backslash.
- Keywords are split on whitespace, case-insensitive, and all must match. Double quotes prevent a colon from being treated as a filter separator while still splitting on whitespace. `12:30`, `https://example.org`, and `std::fs` can be searched directly. Only equality filters are supported.
- In the result page, press `/` to edit the original input or Ctrl+U to clear it. After editing a note and returning, the filter is applied again. The `notee search` command still requires keywords; use [CLI flags](cli.en.md) for filtering.
