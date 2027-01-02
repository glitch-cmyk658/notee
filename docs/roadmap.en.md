# Roadmap

> Current focus, completed iterations, candidate directions, and explicit non-goals. Detailed analysis of candidates is in [analysis/candidates.md](analysis/candidates.md) and [analysis/reactive-links.md](analysis/reactive-links.md) (both Chinese); cost and memory estimates are in [analysis/performance.md](analysis/performance.md) (Chinese).

## Current focus

- **[Wiki-link dependencies](cli.en.md#single-note-inputs)** are implemented in source builds. `@depends before = [[Baseline]]` reads the upstream note's text and properties. `notee deps baseline.md --reverse` lists reports that use it directly. Running a report still requires an explicit action.

- **[Stale report center](tui.en.md#stale-report-center)** is available in source builds. Press `P` in the TUI collection list to check saved reports without running Python.

- **[Result previews](tui.en.md#result-previews)** are implemented in source builds. The CLI, TUI, and Neovim can show the last successful output, verify inputs and query results, and distinguish stale results from failures. See the [measurements](analysis/performance.md) and the [wiki-link dependency design](analysis/reactive-links.md) (both Chinese).

- **Post-v0.1.0 review** ([analysis/review-v0.1.0.md](analysis/review-v0.1.0.md), Chinese): v0.1.1 fixed draft protection, same-name note creation, output paths, and consistency with scheduled execution, and completed a [single-vault performance recheck](analysis/performance.md). Next is validating the Arch package and submitting to the AUR.

- **Prebuilt releases**: run `./scripts/package.sh` from the repository root on Linux x86_64 to produce archives and SHA-256 files in `target/dist/`. Pushing a `vMAJOR.MINOR.PATCH` tag matching the Cargo version triggers the [release workflow](../.github/workflows/release.yml), which creates a draft after full checks, installation, and sample tests. Review the tag, attachments, and notes manually before publishing.

- **Install script**: the [installer](../install.sh) covers user/system installs, the nvim plugin, the systemd user service, desktop entry, and icon. Desktop entry, terminal launch, notification delivery, and the user service were verified in [isolated KDE and GNOME sessions](testing.md#kde-与-gnome-桌面实测) (Chinese). After a full login, the Plasma notification-service readiness timing and automatic start after re-login still need confirmation.
- **User configuration file v1**: [global and workspace settings](settings.en.md) cover the default editor, execution timeout, TUI keys and colors, scheduled-note notification policy, and the Python language-server switch, separate from the workspace registry. No embedded scripting language, plugin system, or event hooks.
- **[Today and tasks](tui.en.md#today-and-tasks)** lists tasks due today, overdue, and future tasks by property.
- **[TUI structured search](tui.en.md#search-by-property)**: `/` combines keywords, tags, collections, and custom properties, or filters by them alone.
- **[Run from the reader](tui.en.md#run-the-current-note)**: press `R` to fill inputs, confirm execution, and view the result.
- **[Other editors](editors.en.md)**: `notee lsp` diagnostics, completion, hover, and wiki-link navigation have been verified in Helix and Emacs Eglot.
- **[Environment and workspace self-check](cli.en.md#environment-and-workspace-self-check)**: `notee doctor` checks registered vaults read-only and accepts `--root` to narrow to one vault.

## Versions and completed iterations

| Version | Contents |
|---|---|
| v0.1 (done) | Rust workspace; parser; `@property` / `@input` / `@query` / `@trigger` (parse validation) / `@output`; whole-note Python compilation and execution, shared context, line mapping, timeout killing the process group; state files; `check` / `run` / `--json` / `--input`; tests and docs |
| v0.2 (done) | nvim plugin: run/check/clear, output split + quickfix + input prompts; wiki-link highlighting, `<CR>`/`gd` jump, `<C-o>` back, `n` create (with collection), `<C-b>` backlinks float; link resolution scheme A; Lua in-memory index; `<C-b>` reference selection and `:links` stats |
| v0.3 (done) | ratatui TUI: collection overview, Inbox, read-only reader with Markdown/Python highlighting; `notee quick` quick notes + collection filing; optional external desktop/terminal shortcut integration; Rust core link-resolution module |
| v0.4 (done) | `@trigger` daemon + systemd user service; `notee triggers` next run/status; run history `.state/history.jsonl` (manual + scheduled, ~500 entries); one-shot `at`, daily `every day`, five-field cron; mandatory `@input` defaults for scheduled notes; no SQLite (deferred for now) |
| v0.4 maintenance 1 (done, 2026-12-23) | Temporary-file output capture fixes grandchild-held pipes and broken timeouts; `.state/vault-index.json` parse cache; `notee inspect --json` unified metadata entry point; nvim plugin removes CursorMoved keymap polling, marksman filtering can be disabled and is fail-open, missing blink does not claim keys; platform and dependency docs filled in |
| v0.4 maintenance 2 (done, 2026-12-24) | `notee links --json` link index (notes/lookup/stats + `--stdin-note` overlay) and `LinkIndex`/lenient parsing; nvim links/completion/stats fully switched to the Rust index; JSON contract tests; `scripts/check.sh` one-command check |
| 2026-12-24 additions (done) | Global TUI workspace picker and registry (config/state JSON, shallow home scan); in-vault `w` switches workspaces and `t` opens the trigger overlay; `notee triggers` human output adds titles and sorts by next run; `notee tui` works from any directory |
| 2026-12-25 simplification (done) | Source (excluding tests) reduced from 11,208 to 8,344 lines (−25.6%, as of 2026-12-25): TUI split into `tui.rs` (state/render) + `ui.rs` (terminal loop/popups) + `highlight.rs` (syntax highlighting); removed TUI search, collection-jump overlay, reader link browsing, external editing, workspace filtering/adding/removing/rescanning, nvim hover statusline/`K` preview/`NoteePreview`/`status()`; removed the `@notify` directive and made every `@trigger` run notify automatically; reminder notes without `@py` no longer start Python; `quick` filenames skip directives, preserve existing `@property`, and autosave uses events + a 1-second timer |
| 2026-12-25 global workspaces (done) | `triggers`/`history`/`links`/`daemon` default to all registered workspaces (`--root` narrows to one, cwd no longer restricts); added `notee workspace [add | remove]`; `quick` without `--root` asks for a workspace then a collection; daemon rereads the registry every minute; `tui --cwd-file` leaves the final directory for shell wrappers (like yazi); removed first-run home scans and `pick-draft` |
| 2026-12-25 TUI note creation (done) | Workspace picker `a` adds/creates a workspace (`~`/relative paths, recursively creates missing directories, adds a missing `.notee`, registers and opens it); list `n` prompts for a title and creates a note in the current collection/Inbox (shared `note_file` reuses quick's filename sanitization/uniqueness); `prepare_workspace` shared with CLI `workspace add` |
| 2026-12-27 command layering and trigger reliability (done) | Hid internal machine interfaces (`inspect`/`links`/`--json`/`--cwd-file`/`daemon --once`), removed `--last`, bare `notee` opens the TUI; `triggers` shows daemon heartbeat and last result; `run --notify` tests notifications early; daemon writes heartbeats and catches up the latest missed run within 24h |
| 2026-12-27 one-line reminders (done) | `notee remind 17:00 TEXT` / `tomorrow` / `daily` / list / `cancel <ID>`; global reminder file and independent heartbeat; daemon delivery with latest-occurrence catch-up; no vault/workspace dependency |
| 2026-12-27 TUI collection creation (done) | List `c` prompts for a name, creates a collection, and switches to it; empty collections persist in `.notee-collections.json`; `quick` collection picker and `workspace` counts include empty collections |
| 2026-12-27 TUI edit-and-return (done) | List/reader `e` opens the current note with `$VISUAL`/`$EDITOR` (default `nvim`); returns by reloading and keeping collection/selection/reader scroll; failures show a message and the TUI stays usable |
| 2026-12-27 LSP live syntax checks (done) | `notee lsp` (stdio JSON-RPC, no extra dependencies): live diagnostics for all NoteE syntax errors, directive/wiki-link hover, `@`/`@property`/`@query` completion, wiki-link definition; parser adds `parse_note_errors` multi-error collection; `LinkIndex::build_with_overlays`; nvim plugin starts automatically inside vaults |
| 2026-12-28 `@py` Python LSP proxy (done) | `notee lsp` proxies basedpyright/pyright: virtual Python document (`@py` blocks including unclosed blocks, injected `@input: str` and `@query: list[_NoteeQueryNote]`), line/URI/diagnostic/completion-edit mapping, header definitions mapped back to `@input`/`@query` directive lines, non-code diagnostic filtering, `basic` mode, async background startup (5-second timeout) with crash cleanup, merged NoteE + Python diagnostics, request allowlist/cancel/timeout, one-time degraded warning when no server is found; nvim `lsp_active*` covers `@py` code lines (including BOM); `NOTEE_PY_LSP` override/disable |
| 2026-12-28 stability fixes (done) | Per-vault daemon flock (concurrent skip, heartbeat written while holding the lock), history write degradation warning + file lock + threshold trimming, TUI/quick panic terminal recovery, vault-index ctime, security model and notify docs aligned; releases/CI/version bumps deferred |
| 2026-12-28 variable validation and `@output` boundaries (done) | Parse-time rejection of Python keywords/reserved names and duplicate `@input`/`@query` names (shared with LSP), `@output` symlinked-parent escape checks, README at-least-once semantics and long-paragraph cleanup, DESIGN private-path cleanup and line-count snapshot notes |
| 2026-12-28 custom properties and full-text search (done) | Arbitrary `@property key="value"`; `.notee-properties.json` `orders`; `@query` property conditions and custom sorting; `inspect`/`links`/`@py` expose `properties`; LSP completion and TUI cards updated; `notee search` (registered workspaces, `--regex`/`--collection`/`--tag`/`--property`/`--limit`/`--json`) and TUI `/` search (results page, reader jumps to matched line) |
| 2026-12-28 concurrency and crash recovery (done) | Collection manifest flock serializes read-modify-write; concurrent per-vault daemon threads (slow notes do not block other vaults or `notee remind`; an in-flight vault silently skips the minute and catches up later); Python LSP crash restart (up to 2 times, budget resets after 30 stable seconds, keeps diagnostics until degradation); daemon lock tests use a deterministic `release` file handshake |
| 2026-12-28 nvim `:NoteeSearch` (done) | Calls `notee search --json` for the current vault, shows matches in a floating list (`j/k`, `<CR>` jump, `q` close), and fills quickfix; supports `--regex`/`--collection`/`--tag`/`--property`/`--limit` and an empty-query prompt; float/jump helpers moved to `ui.lua` and shared with links |
| 2026-12-28 nvim float highlighting and `:ns` alias (done) | `open_float` supports segmented highlights and uses `Visual` for the selected row; search/link stats/backlinks floats and the `:ce` output panel are highlighted; `:NoteeSearch` gains the `:ns` alias (including arguments) |
| 2026-12-29 large-file split and nvim decoupling (done) | Rust `tui`/`lsp`/`workspace`/`lsp_py`/`daemon`/`highlight` split into submodules; nvim third-party APIs consolidated under `notee/adapters/`, new `notee.integration` host API, blink keymaps/auto-menu conservatively disabled by default; Lua `links`/`syntax`/`complete` split into submodules; all tests pass |
| 2026-12-29 deferred-item cleanup (done) | `@py` injects `__note__` (`_NoteeNote`) with reserved-name validation; TUI long collection tabs scroll/truncate; removed the 10ms `try_wait` polling loop in `exec.rs` (Unix thread wait + timeout channel, timeout kills the process group); docs and tests updated |

## Later (candidates, unscheduled)

These are alternative features and a suggested order. Command syntax and behavior are illustrative; scope and version are undecided.

### Note linkage

The Neovim source version now supports [`:NoteeRefresh`](nvim.en.md) for one direct report at a time. A regular save never runs Python.

| Feature | Use case |
|---|---|
| Section-level dependencies | Use `@depends data = [[Lab Notes#Experiment 3]]` to read only the section under one heading. |
| Result diff | Compare two runs of the same report to find what changed. |
| Automatic recalculation | Consider save-triggered recalculation only if real use shows refreshes are often missed, and only for reports explicitly authorized by the user on this machine. |

For the boundary between saving and automatic execution, see section 5 of the [wiki-link dependency design draft](analysis/reactive-links.md) (Chinese). A file change alone must never authorize running Python.

### Everyday note-taking

| Feature | Use case |
|---|---|
| Wiki-link refactoring | When renaming or moving a note, preview affected references and update them in the editor after confirmation. |
| LSP quick fixes | Choose a fix in the editor to add a missing `@end` or correct a misspelled directive. |
| Note templates | Create journals, weekly reports, lab notes, or tasks from preset formats. |
| Daily note | Run `notee daily` to open today's note directly. |
| Favorites and recent notes | Pin frequently used notes and quickly return to recently read content. |
| Saved searches | Store common filters as dynamic views, such as listing currently unfinished tasks each time you open them. |

For the implementation challenges of LSP quick fixes and section-level dependencies, see the [candidate analysis](analysis/candidates.md) (Chinese).

### Capability extensions

| Feature | Use case |
|---|---|
| HTML export | Use `notee export --html` to export notes, computed results, and wiki links as a browsable static site. |
| MCP service | Let AI tools such as Codex search, read, and analyze a vault. Compare a lightweight `notee mcp` service with the existing `--json` interface plus an `AGENTS.md` template. |
| Property type system | Declare types such as dates, numbers, booleans, and enums and validate entered values. |
| Python virtual environment management | Select a separate Python environment per workspace to isolate project dependencies. |
| Chart support | Preview charts generated by Python in terminals that support images. |

### Suggested development order

| Order | Feature | Rough effort |
|---|---|---|
| 1 | Save and refresh (single-report Neovim version ready for user testing) | Medium to large |
| 2 | Stale report center (TUI version ready for user testing) | Medium |
| 3 | Wiki-link refactoring | Medium to large |
| 4 | LSP quick fixes | Medium |
| 5 | Note templates and daily notes | Small to medium |
| 6 | Section-level dependencies | Medium to large |
| 7 | HTML export | Medium to large |
| 8 | MCP service | Medium |

### TUI command line and graph tools (candidates, unscheduled)

While reading a monthly report, press `:` to open a prompt at the bottom and type `:graph deps` to see which ledgers it reads. An optional desktop window could draw the graph. Over SSH or on a headless machine, users could still list relationships, query paths, and export data. All command names below are proposals.

- Keep keyboard shortcuts and offer completion and `:help`. Use `:reports` to open the report center, `:run` to follow the existing confirmation flow, and `:plot` to view existing charts.
- Use `:graph` for the vault and `:graph local` for the current note’s neighborhood. Wiki-link arrows point from the referring note to its target. An `@depends` arrow points from a data source to the report that reads it. If a monthly report reads a ledger and an annual report reads the monthly report, the annual report gets the monthly report’s source text. Arrows imply neither result propagation nor automatic execution order.
- Color nodes by collection, tag, or report status, or use graph coloring to distinguish neighbors. Explore shortest paths and strongly connected components to find connections and cycles. Export to NetworkX to experiment with centrality and community detection. Browsing relationships never runs note code.

### Reusing NoteE in other clients (candidates, unscheduled)

Prioritize the TUI and shared interfaces. A VS Code or Zed extension should be able to show the same tasks due today as the TUI in its sidebar. Desktop widgets, launchers, and other terminal clients could reuse those queries too.

- Share date validation, task filtering, reasons for flagging reports, and sorting between the TUI and CLI. Keep key bindings, layout, and localization in the UI. Return structured statuses and reasons in JSON.
- `notee workspace --json` already lists registered vaults. Possible additions include `notee agenda --json`, `notee reports --json`, `notee config --json` (effective settings), and `notee graph --json` (nodes and typed directed edges). Consider allowing searches with property filters alone.
- Document how Neovim uses `inspect`, `links`, `deps`, and run confirmation alongside the LSP. Today, `--review-id` checks the path and source of the note being run. `--bind` checks dependency paths. Neither freezes dependency contents.
- Consider three interface tiers (Internal, Experimental, Stable). Publish examples and a JSON format version for experimental interfaces. Make compatibility commitments and document migrations once real clients have tested them.

## Even later

### Desktop GUI exploration (unscheduled)

Revisit a full desktop client when community demand is clearer. Keep using existing editors for now. Graph and chart windows can be explored independently.

After updating an expense, follow a backlink to the travel journal that mentions the ledger. Switch to the dependency graph to see which monthly reports read it. Select a stale report, fill in its inputs, and confirm the run to see the updated spending chart beside the source text.

- **Customizable workspace**. Draw on Codex and Claude Code to bring notes, a command prompt, run history, and results into one workspace. Explore Obsidian-style customization with themes, draggable and dockable panels, and saved layouts for writing, analysis, and dashboards.
- **Wiki-link graph**. Switch between a vault overview and the current note’s neighborhood. Filter or color nodes by tag or collection and click a node to open the note.
- **Run dependency graph**. Draw arrows from data notes to reports that read them via `@depends`. Highlight stale reports and failed runs. Browsing the graph never runs Python.

The desktop client could reuse local Markdown files and the NoteE core. Editing, running notes, and viewing results would work offline, with AI interactions as an optional extension.

#### Seven ideas to explore

The first three ideas are good starting points for a GUI prototype. Can people build everyday tools with their own Markdown and Python? Notes and scripts would stay local and remain readable and editable outside the GUI.

| Idea | Use case |
|---|---|
| Infinite canvas with runnable notes | Drag monthly ledgers and an annual report onto a canvas. Draw a connection, preview the proposed `@depends` edit, and confirm it before writing to Markdown. Run the report separately to see a chart beside its node. |
| Notes as small apps | Generate a form from `@input` fields. A mortgage calculator could use an amount field, a term dropdown, and an interest rate slider. Pin favorite tools to the sidebar. |
| Custom dashboards | Arrange today’s tasks, spending trends, and server status on one page. Show when each result was last updated. Notes with a configured `@trigger` could refresh on schedule. |
| Timeline and replay | Compare inputs and outputs across runs and scrub through changes to notes and the graph. Full replay would require versioned snapshots of notes and dependency data. |
| Per-workspace customization | Use warm paper tones and a calendar for a journal, or equations, tables, and a dependency canvas for a lab. Apply theme packs and CSS snippets per workspace and import or export layouts. |
| Desktop widgets | Pin a countdown, task list, or system monitor to the desktop. Display results updated by the daemon without opening the main window. |
| Shareable note apps | Bundle notes, dependencies, layouts, and assets to share a budget tracker or lab analysis workflow. Disable Python and scheduled triggers on import until the user reviews the bundle and explicitly authorizes execution on that device. |

### Other directions

AI CLI session protocols, SQLite caching (revisit when data grows), functional `@query` expressions, web/mobile clients, sync adapters, plugin security metadata, and similar items.

## Explicit non-goals (for now)

Inline evaluation, live compilation, single-line execution, `:ce` executing a single block, an embedded REPL, a custom editor, cloud sync services, accounts, Notion-style block editing, drawing an interactive graph directly in the terminal, a plugin marketplace at the start, automatically batch-rewriting user Markdown in the background to maintain wiki links, and automatically executing reactive downstream notes on startup catch-up or during batch external writes.
