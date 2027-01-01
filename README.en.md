# <img src="packaging/notee.svg" width="40" height="40" align="absmiddle" alt=""> NoteE

[简体中文](README.md) · **English**

**Put your Markdown notes to work.**

![Browse tasks, mark one as done in Neovim, and run the board to see what’s left.](docs/assets/desktop.gif)

*Recorded in Chinese with niri and Ghostty. The demo runs the board with `:ce` in Neovim. A separate `notee run board.md --notify` command sends the final desktop notification.*

Your tasks are scattered across several notes. Which one do you open in the morning to decide what to do first?

Write a [task board](examples/tasks-en/board.md) that finds open tasks and lists them in priority order. Update each task in its own note, then run the board again for a fresh list.

```markdown
# What should I work on today?

@query tasks = collection="Tasks" status!="done" sort=-priority

@py
print(f"Open tasks: {len(tasks)}")
for task in tasks:
    print(f"- {task['title']}")
@end
```

With the [three sample tasks](examples/tasks-en/), the board prints

```text
Open tasks: 2
- Record the demo
- Publish the next release
```

NoteE is a local Markdown notebook for Linux. Write in any editor, then search, browse, and run notes in the terminal or directly in Neovim. Write regular Markdown as usual. Only code between `@py` and `@end` goes to Python.

[Quick start](#quick-start) · [Installation](#installing-and-uninstalling-on-linux) · [Syntax](#syntax-reference) · [Commands](#common-commands) · [Documentation](#documentation)

## Quick start

![The terminal demo shows two open tasks. After one is marked done, the board lists just one.](docs/assets/tasks.gif)

On Linux x86_64, you can use a [prebuilt package](#prebuilt-packages) if one is available for your release.

To build from source on Linux, install Git, Bash, stable Rust, and Python 3.9+. These commands install NoteE under `~/.local` without sudo or background services.

> **Only run notes you trust.** Python runs with your user permissions and has no sandbox. `check` checks syntax and cannot determine whether code is safe. Read the [security model](#security-model) before scheduling notes.

```bash
git clone https://github.com/glitch-cmyk658/notee.git
cd notee
./install.sh
export PATH="$HOME/.local/bin:$PATH"
cd ..
notee demo --lang en
```

Try the demo outside your personal vault. It creates `notee-demo/` in the current directory, writes three task notes and a board, then immediately runs the built-in board ([English](examples/tasks-en/board.md) / [简体中文](examples/tasks/board.md)) with Python. You should see two open tasks. The demo leaves the vault unregistered and starts no background services.

By default, NoteE uses Simplified Chinese for Chinese locales and English elsewhere. This applies to the terminal interface, demo notes, command messages, and desktop notifications. The example above selects English for this run. Open the interface with `notee --lang en` or `notee --lang zh-CN`. To set a default, add `language = "en"` or `language = "zh-CN"` before the first table in [global settings](docs/settings.en.md#language).

If `notee-demo` already exists, the command stops without writing or running anything. To run the board again, review its code and run `notee run notee-demo/board.md` if you trust it.

To try the demo without installing, run `cargo run --locked -p notee -- demo --lang en` from the repository root.

### Complete a task

Open [`notee-demo/demo.md`](examples/tasks-en/demo.md).

```markdown
# Record the demo

@property collection="Tasks" status="todo" priority="3"
```

Change `status="todo"` to `status="done"` and save. With a current source build, try `notee preview notee-demo/board.md`. You’ll see the previous result marked “Stale”. The TUI reader and Neovim’s `:NoteePreview` also show the preview. Viewing it never runs Python.

Run `notee run notee-demo/board.md` to recalculate.

```text
Open tasks: 1
- Publish the next release
```

`@property` describes the current note. `@query` passes matching notes to Python. In this example, higher numbers mean higher priority. The board prints to the terminal and leaves the notes unchanged.

### Adapt the board to your workflow

- **Get a morning task list.** Add `@trigger every day 08:00` on its own line in the board. Follow the [scheduling guide](docs/daemon.en.md) to configure the workspace and daemon. The desktop notification shows the first nonempty line of output, such as “Open tasks: 2”.
- **Pick up where you left off.** Ask your AI assistant to write Markdown handoff notes with `@property collection="Handoffs"`. Use `@query notes = collection="Handoffs" sort=-mtime` and print the titles in Python. The next run includes new handoffs, most recently modified first.
- **Run a note in the reader.** [Press `R` to enter inputs](docs/tui.en.md#run-the-current-note), verify the path, and press `y` to run. The result opens in a popup. Only run trusted notes.
- **See what’s due.** Add `@property status="todo" due="2026-12-30"` with your own due date. Press `A` in the collection list for overdue tasks and tasks due today, then `→` for [all open tasks](docs/tui.en.md#today-and-tasks).
- **Find reports that need updating.** Press `P` in the collection list to open the [stale report center](docs/tui.en.md#stale-report-center), see what changed and press `Enter` to read a report.
- **Capture an idea.** Use [`notee quick`](docs/tui.en.md) to write in Neovim and choose a collection on exit. Open `notee` and press `/` to search full text or [filter by property](docs/tui.en.md#search-by-property) with `status:todo`. In [Neovim](docs/nvim.en.md), search with `:NoteeSearch` and follow `[[wiki links]]`.

## Installing and uninstalling on Linux

### Arch Linux (x86_64)

The packages are not yet on the AUR. Once published, choose either `paru -S notee-bin` for the prebuilt binary or `paru -S notee` to build from source.

To try a local build now, run these commands from the repository root with Rust, Python and Arch’s `base-devel` installed. The first command compiles your working tree and generates both PKGBUILDs. The second packages and installs the resulting binary.

```bash
./scripts/arch.sh
(cd target/arch/local/notee-bin && makepkg -Cfsi)
```

To test the source package, replace `notee-bin` with `notee` in the second command. Both packages install under `/usr` and include a desktop entry, icon, Neovim plugin and disabled systemd user service. Remove previous `install.sh` installations with the original installer first to avoid loading an older copy. Uninstall the Arch package with `paru -R notee-bin` or `paru -R notee` as appropriate.

### Prebuilt packages

Download the matching `linux-x86_64.tar.gz` archive and `.tar.gz.sha256` file from [GitHub Releases](https://github.com/glitch-cmyk658/notee/releases) into an empty directory. Packages target Linux x86_64 with glibc, built on Ubuntu 24.04. You need Bash and Python 3.9+. You can skip Rust. For older systems or other architectures, build from source.

Replace `v0.1.1` with your version below. Stop if verification fails. The checksum detects corruption. Also verify that both files came from the official repository.

```bash
pkg=notee-v0.1.1-linux-x86_64
sha256sum -c "$pkg.tar.gz.sha256" &&
  tar -xzf "$pkg.tar.gz" &&
  cd "$pkg" &&
  ./install.sh
```

After installation, review the [built-in board](examples/tasks-en/board.md). If you trust it, return to the parent directory and run the [demo](#quick-start).

```bash
export PATH="$HOME/.local/bin:$PATH"
cd ..
notee demo --lang en
```

### Installation options

Run the installer as a regular user from a trusted checkout or extracted package. Source builds also require stable Rust. The default installation under `~/.local` includes `bin/notee`, a desktop launcher that opens the terminal interface, and an icon. Make sure `~/.local/bin` is on your PATH. Choose the command that fits your setup.

```bash
./install.sh --dry-run           # Preview and check conflicts without building or writing
./install.sh                     # Install or upgrade for your user
./install.sh --nvim              # Include the native Neovim package
./install.sh --daemon            # Include the systemd user unit
./install.sh --all               # Include both optional components
./install.sh --system --all      # Install under /usr/local with sudo after building
./install.sh --uninstall         # Remove the user installation
./install.sh --system --uninstall
```

- The installer checks the global `language` setting first, then the system locale. Pass `--lang en` or `--lang zh-CN` for this installation. Use `--lang auto` to skip the setting and follow the system locale.
- To reuse a build, pass `--binary ./target/release/notee`. For packaging, set `DESTDIR` to an absolute staging path to avoid sudo. The installer uses standard Linux paths. If you customize XDG data directories, include the corresponding `share` directory in your search path.
- Upgrades keep previously installed options. The installer checks files against `share/notee/install.json` under the installation prefix. It stops on unmanaged files, symlinks, or local edits. Inspect and move conflicts aside before retrying. Uninstalling preserves notes, settings, runtime data, and empty directories.
- `--nvim` installs to `share/nvim/site/pack/notee/start/notee`. Add `require("notee").setup()` to your own Neovim configuration. The installer leaves it untouched. Skip this option if a plugin manager already loads NoteE.
- `--daemon` only installs the user unit. Once you trust every registered vault, run `systemctl --user daemon-reload` and `systemctl --user enable --now notee-daemon.service` to start scheduling. Restart an active service after upgrading. Before uninstalling, run `systemctl --user disable --now notee-daemon.service`, then reload systemd after removal. See the [daemon guide](docs/daemon.en.md).

<details>
<summary>Platform support, optional dependencies, and index cache</summary>

Use `--python` to select a Python interpreter.

- **Timeouts.** Linux is the primary target. On Linux and other Unix systems, `run` and `check` terminate the entire child process group on timeout. On non-Unix platforms such as Windows, only the direct child is terminated. Descendants may survive.
- **Terminal.** Use any Linux terminal for `tui`, `quick`, and `daemon`. NoteE requires no particular desktop or window manager. Configure desktop shortcuts and floating windows with your preferred terminal. `quick` uses `nvim` unless you set `NOTEE_NVIM`.
- **Output capture.** NoteE captures output in temporary files. If `subprocess.Popen(...)` starts a background process that inherits stdout or stderr, `notee run` can still return when the main Python process exits. Outside timeout handling, NoteE leaves these background processes running.
- **Notifications.** Install `notify-send` (libnotify) and run a notification service such as Noctalia. If delivery is unavailable, scheduled notes silently skip the notification, `notee run --notify` reports failure, and `notee remind` warns and retries the next minute. Reminders may contain private data. Desktop notifications may appear on the lock screen.
- **Neovim.** The plugin requires Neovim 0.10+ for `vim.system` and `notee` on PATH. Wiki link completion uses blink.cmp. Without it the plugin leaves insert-mode mappings alone. Enable completion mappings and automatic menus explicitly in [setup](docs/nvim.en.md) if desired. Both `complete_keymaps` and `complete_auto_show` default to `false`.
- **Editor integrations.** Marksman and render-markdown.nvim are optional. Adapters in `notee/adapters/` handle missing plugins or changes to private APIs. Disable the Marksman false-positive filter with `setup({ marksman_filter = false })`. The plugin starts the bundled `notee lsp` for live syntax checks in vault notes. Disable it with `setup({ lsp = false })`.
- **Python in Neovim.** For completion, hover, navigation, and diagnostics in `@py` blocks, `notee lsp` looks for `basedpyright-langserver` first, then `pyright-langserver`. Install with `uv tool install basedpyright`. If neither is available, NoteE warns once and keeps its own features active. Set `NOTEE_PY_LSP` to override the command or to an empty string to disable it.
- **Highlighting.** Without the Python Tree-sitter parser and queries, only directives are highlighted. For render-markdown.nvim, set `win_options = { conceallevel = { rendered = 2 } }` because level 3 can hide brackets and underscores. Add `custom_handlers = require("notee.integration").markdown_handlers()` so Python comments starting in column zero stay comments.
- **Vault index.** The Rust core validates `.state/vault-index.json` using file size, mtime, and, on Unix, ctime. Missing, corrupt, or outdated indexes rebuild automatically. You can still read notes if cache writes fail. Delete the index to rebuild stale results after restoring backups that preserve mtime or using storage with coarse timestamps.

</details>

## Settings

Use `~/.config/notee/settings.toml` to configure language, terminal editor, shortcuts, colors, execution timeout, scheduled notifications, and Python language support. For a vault with slow reports, set a longer timeout in `.notee.toml` at its root. Both files are optional. See [examples and precedence](docs/settings.en.md).

## Security model

Python runs with your user permissions, without a sandbox. It can access files, use the network, and launch processes. Output path restrictions and `--timeout` help prevent mistakes and hangs. They provide no isolation.

You can run a note with `notee run` or Neovim’s `:ce`. In the source version, [`:NoteeRefresh`](docs/nvim.en.md) saves the data note and runs the dependent report you select. **Enabling `notee daemon` allows scheduled execution across all registered workspaces.** Any note with an `@trigger` is eligible if every declared `@input` has a default.

**Opening a vault in the TUI registers it automatically.** This includes starting `notee` or `notee tui` inside a vault or any of its subdirectories, setting `NOTEE_ROOT`, or passing `--root DIR` to the TUI. You can also register a workspace with `notee workspace add`, by pressing `a` in the workspace picker, or by filing a quick note.

Only open trusted vaults in the TUI. Keep untrusted downloads and shared or synced notes of unknown origin out of registered vaults. There is no separate trust prompt for each workspace or note.

## Syntax reference

| Syntax | Meaning |
|---|---|
| `@py` ... `@end` | Python block. All blocks in a note share a namespace. |
| `@property collection="Study" tag="todo","other" status="doing"` | Assign one collection, multiple tags, and custom properties. Later values replace earlier ones for the same key. Tags accumulate without duplicates. |
| `@input date` / `@input date="2026-12-23"` | Inputs without defaults are required. Pass `--input date=...`. Neovim’s `:ce` discovers required inputs with `notee inspect --json`. |
| `@depends before = [[Baseline]]` | Read one whole note as a Python dictionary. Confirm its path on first use with [`--bind`](docs/cli.en.md#single-note-inputs). Available in source builds. |
| `@query todos = collection="Work" tag="todo","other" priority>="P2" status!="done" sort=-priority` | Query the vault and expose the results to Python as `todos`, a `list[dict]`. |
| `@trigger at 21:30` / `@trigger every day 21:30` / `@trigger cron="30 21 * * *"` | Schedule in local time with `notee daemon`. All inputs need defaults. |
| `@output result.md` | On success, atomically write stdout relative to the note’s directory. Paths cannot contain `..`. The parent must stay inside the vault after resolving symlinks. |

### Directives and variables

- Start directives in column zero. Use `\@` at the start of a line for literal text. Unknown directives cause compilation errors. NoteE ignores examples inside Markdown fences made of three backticks or tildes.
- Separate arguments with whitespace, double-quote values containing spaces, and separate multiple values with commas, as in `tag="a","b"`.
- Use unique ASCII identifiers across `@input`, `@query`, and `@depends`. Python keywords, `__name__`, `__file__`, and `__note__` are reserved. Duplicate names fail during parsing.
- Errors inside Python blocks point to the original note and line. A syntax error in any block prevents all blocks from running.

### Queries and properties

- Queries exclude the current note. Different conditions combine with AND. Multiple values for one field combine with OR. Property comparisons support `=`, `!=`, `>`, `>=`, `<`, and `<=`. A missing property never matches, even with `!=`.
- Custom keys start with an ASCII letter or underscore and may continue with ASCII letters, digits, underscores, or hyphens. The keys `collection`, `tag`, and `sort` are reserved. Values are strings.
- Comparisons use numeric order when both values are numeric and string order otherwise. To define an ascending order for an enumerated property, put `{"version":1,"orders":{"priority":["P3","P2","P1"]}}` in `.notee-properties.json` at the vault root. Unknown values follow declared values. Use `sort=key` for ascending or `sort=-key` for descending order. Missing values always come last.
- Each query result includes `title`, `text`, `collection`, `tags`, `properties` (`dict[str, str]`), and `path`.
- Python receives the current note as `__note__` with the same fields except `text`. Open `__file__` to read its body.

## Common commands

```text
notee                         # Open the terminal UI (same as notee tui)
notee tui [--root DIR]        # Choose a workspace, browse collections, or read notes
notee quick [--root DIR]      # Write in Neovim, then choose a workspace and collection
notee run <note.md> [--input KEY=VALUE ...] [--bind NAME=PATH ...] [--notify]
notee deps <note.md> [--reverse]
notee preview <note.md> [--input KEY=VALUE ... | --cached]
notee check <note.md>         # Check syntax without running the note
notee search QUERY... [--regex] [--collection NAME] [--tag TAG] [--property KEY=VALUE]
notee doctor                  # Check environment, workspaces, links, and schedules (read-only)
notee triggers                # Show trigger status, next runs, and daemon heartbeat
notee history [--limit N]     # List recent runs
notee daemon                  # Schedule @trigger notes, usually under systemd
notee remind 17:00 "Call Sam" # Also supports tomorrow, daily, and cancel
notee workspace [add DIR | remove DIR]
notee lsp                     # Start the stdio language server (automatic in Neovim)
```

See the [CLI reference](docs/cli.en.md) for all options, exit codes, JSON contracts, and internal interfaces.

## Documentation

The CLI, settings, TUI, Neovim, editor, daemon, and roadmap guides are available in English. `DESIGN.md`, `docs/history.md`, `docs/testing.md`, and the notes under `docs/analysis/` remain in Simplified Chinese.

| Guide | Topics |
|---|---|
| [DESIGN.md](DESIGN.md) (Chinese) | Architecture, core concepts, syntax, execution, state, and security |
| [docs/cli.en.md](docs/cli.en.md) | CLI reference, exit codes, JSON contracts, and internal interfaces |
| [docs/settings.en.md](docs/settings.en.md) | Language, editor, shortcuts, timeouts, and configuration precedence |
| [docs/tui.en.md](docs/tui.en.md) | Terminal interface, reader, full-text search, and `notee quick` |
| [docs/nvim.en.md](docs/nvim.en.md) | Neovim plugin, configuration API, and `notee lsp` |
| [docs/editors.en.md](docs/editors.en.md) | LSP setup and verification for Helix and Emacs |
| [docs/daemon.en.md](docs/daemon.en.md) | Scheduled notes, daemon, run history, and `notee remind` |
| [docs/roadmap.en.md](docs/roadmap.en.md) | Releases, next steps, candidates, and exclusions |
| [docs/history.md](docs/history.md) (Chinese) | Implementation history, formerly DESIGN §§7.1–7.20 |
| [docs/testing.md](docs/testing.md) (Chinese) | Test matrix and automated checks |
| [docs/analysis/reactive-links.md](docs/analysis/reactive-links.md) (Chinese) | Result previews and wiki link dependencies |
| [docs/analysis/candidates.md](docs/analysis/candidates.md) (Chinese) | Other proposals and their implementation and runtime costs (unscheduled) |
| [docs/analysis/performance.md](docs/analysis/performance.md) (Chinese) | Binary size, memory, and `.state` storage measurements and estimates |

## Development

Run formatting, linting, workspace tests including JSON contracts, the build, seven headless Neovim suites, and installer tests together.

```bash
./scripts/check.sh
```

To run checks individually, use the commands below. Neovim tests prefer `target/debug/notee` when available.

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo build --workspace
nvim --headless -u NONE --cmd 'set rtp+=./nvim' -l nvim/tests/headless.lua
nvim --headless -u NONE --cmd 'set rtp+=./nvim' -l nvim/tests/run_headless.lua
nvim --headless -u NONE --cmd 'set rtp+=./nvim' -l nvim/tests/preview_headless.lua
nvim --headless -u NONE --cmd 'set rtp+=./nvim' -l nvim/tests/depends_headless.lua
nvim --headless -u NONE --cmd 'set rtp+=./nvim' -l nvim/tests/complete_headless.lua
nvim --headless -u NONE --cmd 'set rtp+=./nvim' -l nvim/tests/lsp_headless.lua
nvim --headless -u NONE --cmd 'set rtp+=./nvim' -l nvim/tests/syntax_headless.lua
./scripts/test-install.sh
```

## License

MIT OR Apache-2.0
