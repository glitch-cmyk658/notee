# Neovim plugin and LSP

> Plugin sources live in [`nvim/`](../nvim/). For the implementation history, see [history.md](history.md) (Chinese) §7.1, §7.13, and §7.14.

## Installation and features

**Installation** (lazy.nvim):

```lua
{
  dir = "/path/to/notee/nvim",
  name = "notee",
  lazy = false,
  config = function()
    require("notee").setup()
  end,
}
```

Mark a notes directory as a vault by placing an empty `.notee` file in it (for example, `~/notes/.notee`).

**Bundled playground**

The repository includes a standalone sample vault at [`playground/`](../playground/) (with `.notee`, sample notes, and the executable note `code-demo.md`). To try it directly:

```bash
cp -r playground ~/notee-playground
cd ~/notee-playground && nvim welcome.md
```

`welcome.md` is a feature checklist organized by action and expected result (wiki links, completion, backlinks, `:links`, `:NoteeSearch`, executable notes, the TUI and search, quick notes, scheduled triggers, and run history). `code-demo.md` runs with `:ce`; `prompt-demo.md` demonstrates `@input` prompts; `trigger-demo.md` uses `cron="* * * * *"` to demonstrate `notee triggers` / `notee daemon` / `history`; `reference.md` includes custom properties, `.notee-properties.json`, and `notee search` examples.

**Commands** (available in Markdown buffers inside a vault; long names also work):

| Command | Effect |
|---|---|
| `:ce` | Compile and run the current note (prompts for missing required `@input` values) |
| `:ck` | Syntax-check only; does not execute |
| `:co` | Close the output split and clear quickfix entries written by this plugin |
| `:NoteeRun` / `:NoteeCheck` / `:NoteeClear` | Long forms of the three commands above |
| `:NoteeDeps` / `:NoteeDependents` | Read-only view of `@depends` sources on disk or reports that directly use the current note |
| `:NoteeRefresh` | Save the current note and choose one direct `@depends` report to run |
| `:NoteePreview` | Read-only verification and a view of the last successful result and recent errors in the output split, without saving or running the note |
| `:NoteeBacklinks` | Toggle the backlinks floating window |
| `:links` / `:NoteeLinks` | Link statistics float: totals/resolved/broken/ambiguous/missing headings/orphans, per-collection stats, and broken links (`<CR>` jumps to the source line) |
| `:NoteeSearch` / `:ns` | Full-text search in the current vault (`notee search` arguments: `--regex`/`--collection`/`--tag`/`--property`/`--limit`; prompts when no query is given). Results go to quickfix and appear in a floating list (`j/k` select, `<CR>` jump to the match, `q`/`<Esc>` close; paths, line numbers, matched words, and hints use distinct highlights, and the selected row is highlighted) |

After changing a budget from 100 to 120, run `:NoteeRefresh` and choose the balance report by its vault-relative path. Selecting it authorizes running its Python, even when there is only one choice. Required inputs and binding checks work as in `:ce`. The output opens in a split while you stay in the budget note. Save any edits to the report first. If the data note or report changes on disk while you choose a report, enter inputs or confirm dependencies, the refresh stops. Review the changes before running `:NoteeRefresh` again. Cancelling keeps the data note saved and skips execution. A normal `:w` never runs Python. The list excludes indirect dependencies, ordinary links and `@query` matches.

When running a report with [`@depends`](cli.en.md#single-note-inputs), `:ce` first saves the current note and lists variables, links, and actual paths on the first binding or when a target changes. The default is cancel; choose run to execute. If the vault contains unsaved notes, it warns that this run reads only from disk. Upstream scripts are never executed.

When opening a note that has been run, virtual lines below the first line show the last result, then verify inputs asynchronously. If the current note is unsaved, or the vault containing a report with queries or dependencies has unsaved NoteE notes, it shows "not verified". Virtual lines are never written into Markdown. Disable automatic display with `require("notee").setup({ preview = false })`; `:NoteePreview` remains available.

Run results appear in a scrollable scratch split at the bottom; on failure, note line numbers from the Python traceback go into quickfix (`:copen`). Close the output area with `q` / `<Esc>`.

**Host configuration API and defaults**

The plugin's third-party integrations (blink.cmp, render-markdown.nvim, marksman) all live under `nvim/lua/notee/adapters/` and degrade silently when missing or incompatible. A personal Neovim configuration only needs a few public functions from `notee.integration`:

| API | Purpose |
|---|---|
| `require("notee.integration").complete(buf, row, col)` | Returns the current completion context: `"link"` (unclosed `[[wiki link`), `"lsp"` (`@` directive line or `@py` code), or `nil` (ordinary prose / fence / not applicable); `buf`/`row`/`col` default to the current buffer and cursor |
| `require("notee.integration").markdown_handlers()` | `custom_handlers` table for render-markdown.nvim; a no-op when render-markdown is not installed |
| `require("notee").setup(opts)` | Plugin configuration |

`setup(opts)` defaults: `bin = "notee"`, `timeout = 30`, `output_height = 12`, `preview = true`, `keymaps = true` (wiki-link/command/run keymaps), `complete_keymaps = false` (insert-mode completion keys, requiring blink.cmp), `complete_auto_show = false` (automatically open the blink menu in `[[` context), `marksman_filter = true`, `lsp = true`. `complete_keymaps` / `complete_auto_show` are conservatively off by default: enable them explicitly in your config if you want the plugin to take over Tab/CR insertion keys and open menus automatically:

```lua
require("notee").setup({
  complete_keymaps = true,
  complete_auto_show = true,
})
```

`notee.complete.active()` / `active_at()` / `lsp_active()` / `lsp_active_at()` and `notee.markdown.custom_handlers()` remain for compatibility with old configs/tests; prefer `notee.integration` in new configuration.

**Syntax highlighting**

- Vault notes automatically get NoteE-aware highlighting without LSP: column-0 `@` directive lines (`@property`/`@trigger`/`@py`/`@end`, etc.) highlight directive names (`NoteeDirective`, linking to `Keyword` by default), double-quoted strings (`NoteeString` → `String`), and numbers (`NoteeNumber` → `Number`); code inside `@py ... @end` blocks is delegated to Python Tree-sitter (keywords, strings, comments, numbers, builtins, function calls, etc., with `hl_group` falling back through `@capture.python`). It does not execute code and does not require LSP.
- The buffer is scanned with the Rust parser's structural rules: directives only at column 0 and never inside fences or `@py` blocks, `\@` is not a directive, fences allow at most 3 leading spaces, trailing whitespace is allowed on `@end`, and an unclosed `@py` runs to end of file. Characters inside `@py` code that `markdown_inline` mistakes for links/code spans/emphasis (such as `[str(health), "--no-color"]`) are overpainted with deduplicated Python captures, and `conceal = false` restores hidden brackets, backticks, underscores, and similar characters. All highlight priorities stay below diagnostics (150), so LSP error underlines and virtual text still show. Colors use `nocombine` wrapper groups and refresh with `ColorScheme`.
- Refresh: `TextChanged`/`TextChangedI` use a 60ms debounce; `InsertLeave`/`BufWritePost`/`BufReadPost` refresh immediately; timers are cleaned up when the buffer closes. Without a Python Tree-sitter parser/query, it degrades silently to highlighting directive lines only. Rendering plugins such as `render-markdown.nvim` need `conceallevel` set to 2 during rendering (`win_options = { conceallevel = { rendered = 2 } }`), because `conceallevel=3` would hide the restored characters.
- With `render-markdown.nvim`, also set `opts.custom_handlers = require("notee.integration").markdown_handlers()` in the plugin's `opts`: it reuses the built-in Markdown node rendering but skips heading nodes inside `@py ... @end` blocks, preventing column-zero `# comment` lines from being drawn as Markdown headings (border, background band, and `#` icon). Normal headings and other nodes render unchanged. Without render-markdown, this module is a no-op and does not affect other features.

**Live syntax checking (LSP)**

- When opening a Markdown note in a `.notee` vault, the plugin automatically starts `notee --root <vault> lsp` (LSP client name `notee`). On open/edit/save, the `notee` parser reports all directive errors at once (unknown `@xxx`, invalid `@property`/`@input`/`@query`/`@trigger`/`@output` arguments, unclosed `@py` blocks, etc.). Diagnostics use source `notee`, are underlined inline, and enter `vim.diagnostic` (LazyVim shows virtual text and signs by default); they disappear as soon as the note is fixed and are cleared when the buffer closes.
- `@depends` diagnoses missing, ambiguous, duplicate, and self-referential targets as well as changes to bound targets. Unsaved titles also participate in diagnostics. In Python, query variables have the type `_NoteeQueryNote`, and `gd` jumps back to the declaration line.
- `notee lsp` now also forwards Python inside `@py` blocks to basedpyright/pyright for live diagnostics, completion, hover, and go-to-definition: all `@py` blocks in the note (including unclosed blocks without `@end`) are assembled into one virtual Python file at their original line numbers. The header injects `__name__`/`__file__`, `__note__` (`_NoteeNote` with fields `title`/`collection`/`tags`/`properties: dict[str, str]`/`path`), `@input` variables (`str`), and `@query` variables (`list[_NoteeQueryNote]` with fields `title`/`text`/`collection`/`tags`/`properties: dict[str, str]`/`path`). Line numbers, URIs, completion edit ranges, and diagnostics all map back to the note. Python diagnostics (source `basedpyright`) are merged with NoteE's own and published only when mapped to `@py` code lines; header errors, injected-variable false positives, and errors falling on prose/`@end`/fences are filtered and never forwarded outside blocks. Go-to-definition on injected variables or `_NoteeQueryNote` fields lands on the corresponding `@input`/`@query` directive line. The server uses basedpyright `basic` mode and starts in the background (5-second initialization timeout, never blocking NoteE's own diagnostics/hover/completion). Unexpected exits restart it automatically (up to 2 times, reopening the virtual document). If restarts keep failing or the server cannot be found/started, old Python diagnostics are cleared, one `window/showMessage` notice is shown, and the feature degrades without affecting NoteE. Disable the Python proxy silently with `lsp.python = false` in [global settings](settings.en.md); restart the LSP to apply. The environment variable takes precedence: set `NOTEE_PY_LSP` to a command or `NOTEE_PY_LSP=""` to disable it. Completion items that would modify the file header (for example, auto-imports) are dropped so they cannot corrupt the note; only hover/definition/completion are proxied, while rename/references/signatureHelp are not forwarded. `:ck`/`:ce` remain whole-note compile checks outside the editor; broken links are handled by the plugin's own highlighting (`NoteeLinkBroken`) and marksman filtering, without duplicate LSP diagnostics.
- `K` on an `@` directive shows that directive's syntax help; on a `[[wiki link]]`, it shows the target note's path/title/collection and heading-anchor line number, or why the target is missing/ambiguous; on `@py` code, it shows Python hover (injected `@input`/`@query` variables include their types); `gd` jumps to Python definitions (injected variables jump back to their `@input`/`@query` lines).
- Typing `@` at the start of a line completes directive names; after `@property`/`@query`, it completes `collection`/`tag` (`@query` also has `sort`) and custom property keys seen in the vault; after `=`/`!=`/`>`/`>=`/`<`/`<=`, it completes values (collections include empty collections and the explicit manifest, tags come from vault notes, custom property values come from `.notee-properties.json` `orders` and observed note values, and `sort` lists all sort modes plus custom property `key`/`-key`). Trigger characters are `@`, `=`, `"`, and `,`; after `@property `, press `<C-Space>` to trigger the menu manually for a key or after a space if your config (such as LazyVim) excludes space from trigger characters. `@` lines inside fences do not trigger directive completion or hover; code lines inside `@py` blocks are handled by the Python proxy (`.`, `[`, `"`, `'` are Python completion triggers; use `<C-Space>` manually, and auto-import items that would rewrite the header are filtered out). `[[...]]` candidates continue to come from the plugin's own blink source. `notee.integration.complete()` returns `"lsp"` on NoteE directive lines and `@py` code lines (and `nil` for fences and ordinary prose; old `notee.complete.lsp_active()` / `lsp_active_at()` remain). If your host config disables blink in Markdown by default (for example, only allowing the `[[` context), allow the `"lsp"` context too and restrict its sources to `{ "lsp" }` (see the blink example below), so NoteE directive completion and Python completion inside `@py` both use the LSP source; otherwise LSP completion still works but blink will not pop up.
- The server is a small hand-written LSP subset with no extra crate dependencies and uses full document sync; its workspace index reuses `LinkIndex`, and all currently open unsaved buffers participate as overlays in wiki-link resolution. `setup({ lsp = false })` disables automatic startup entirely (and the Python proxy); client exit/`shutdown` closes the basedpyright child process, and notes without `@py` blocks never start a Python server.

**Wiki links** (`[[Note name]]`, `[[Note name|display text]]`, `[[Note name#Heading]]`, `[[#Heading in current note]]`):

- Resolution rules: file name (without `.md`) first, then title (the first body line); case-insensitive; multiple candidates produce an ambiguity warning.
- `<CR>` / `gd`: jump; `<C-o>`: return to the previous location.
- `n` (on an unresolved link): choose a collection (existing / new / leave in Inbox), create the target note, and open it; if you choose a collection, `@property collection="..."` is written before the title.
- `<C-b>`: backlinks floating window; `j/k` select a reference, `<CR>` jumps to the source line.
  - Smart completion while typing links (with [blink.cmp](https://github.com/saghen/blink.cmp); insert-mode keymaps and automatic menus are off by default and must be enabled in `setup()` with `complete_keymaps = true`, `complete_auto_show = true`):
  - After an unclosed `[[`, file-name completion appears (only `.md` file names, excluding the current note; duplicate names show their directory on the right); `Tab` accepts. If the line does not yet end in `]]`, completion inserts it automatically and leaves the cursor before `]]`, ready for `#Heading`.
  - Typing `#` after a file name completes that note's Markdown headings (`#`/`##`... text); typing `[[#` completes headings in the current note.
  - While completion is open, `↑` / `↓` (and `<C-p>` / `<C-n>` / `<S-Tab>`) only move the menu selection without writing into the buffer; `Tab` / `<C-y>` / `<CR>` when selected accepts, and `<C-e>` closes; when the menu is closed, those keys fall back to their defaults. `<C-space>` opens it manually. Insert-mode keymaps are installed by the plugin inside note buffers, so they work even if blink is off for Markdown by default (blink.cmp must be installed; without it the plugin does not take over Tab).
  - Accepting a heading completion normalizes the link to `[[filename#Heading]]` (removing spaces around `#`). If marksman LSP is installed, the plugin filters its false-positive `Link to non-existent ...` diagnostics for resolved NoteE links (such as links with spaces or title fallbacks); jumping and validation follow NoteE. This compatibility shim is fail-open and can be disabled with `setup({ marksman_filter = false })` so the plugin never touches LSP handlers.
  - Add `notee` as a source in your blink config and allow link contexts in Markdown:

    ```lua
    -- blink.cmp opts
    local function notee_context(buf, row, col)
      local ok, integration = pcall(require, "notee.integration")
      if not ok then return nil end
      local called, kind = pcall(integration.complete, buf, row, col)
      return called and kind or nil
    end

    enabled = function()
      if vim.bo.filetype:match("^markdown") then
        return notee_context() ~= nil
      end
      -- ...your existing checks
    end,
    sources = {
      default = function()
        local kind = notee_context()
        if kind == "link" then
          return { "notee" }
        end
        if kind == "lsp" then
          return { "lsp" }
        end
        -- ...your existing sources
      end,
      providers = {
        notee = { name = "NoteE", module = "notee.complete.blink" },
      },
    },
    ```

    `integration.complete()`'s `"lsp"` context covers `@` directive lines and `@py` code lines; with source `{ "lsp" }`, blink shows the proxied Python completions too (trigger characters `.`/`[`/`"`/`'` are provided by `notee lsp`).
    Also, for `↑`/`↓` to select without inserting, `completion.list.selection.auto_insert` must return `false` whenever `notee.integration.complete(...) ~= nil`, and `completion.ghost_text.enabled` must also return `false` (otherwise selecting a candidate previews/inserts it directly).
    If your config has a 250ms delayed autocomplete timer, return early when `require("notee.integration").complete() == "link"`; otherwise the menu reopens 250ms after accepting a completion (`notee.complete` already triggers completion inside links).
- Required `@input` resolution for `:ce` uses `notee inspect --json`. The link index, title/collection extraction, scheme A resolution, backlinks, and link statistics are all built from the Rust `Vault`/`LinkIndex` via `notee links --json`, with the current buffer's unsaved contents passed through the `--stdin-note` overlay. The nvim side keeps only a 5-second in-memory cache, the current-buffer overlay, and rendering/interaction; it no longer maintains a second Lua index or scheme A resolver (invalidated and loaded buffers refreshed on disk writes/renames/deletes). For keymaps, the plugin reattaches its buffer-local mappings in a scheduled callback after `LspAttach` instead of polling on every `CursorMoved`; `setup({ keymaps = false })` disables all plugin keymaps.
