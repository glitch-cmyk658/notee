# Using NoteE in Helix and Emacs

Put `notee` on the editor's `PATH` and open a Markdown file in a vault marked with `.notee`. The editor starts `notee lsp` and talks to it over stdin/stdout. No daemon needs to be running.

The language server provides NoteE syntax diagnostics, completion for directives and properties, hover documentation for directives and wiki links, and wiki-link go-to-definition. NoteE-specific syntax highlighting, broken-link highlighting, `[[` completion, and commands such as `:ce` and `:ck` are provided by the [Neovim plugin](nvim.en.md).

## Helix

Create `.helix/languages.toml` at the root of a trusted vault and start Helix from that directory. If you already have a Markdown configuration, merge NoteE into the same language entry. The list below enables only NoteE; add the names of any other Markdown language servers you want to keep.

```toml
[language-server.notee]
command = "notee"
args = ["lsp"]

[[language]]
name = "markdown"
roots = [".notee"]
language-servers = ["notee"]
```

Run `hx --health markdown` at the vault root and confirm that `✓ notee` appears. Some distributions name the command `helix`. Changing only `roots` does not restrict which files start the server, so keeping the configuration inside the vault is recommended.

## Emacs + Eglot

Evaluate the following configuration in Emacs. The example derives a separate `notee-mode` from the built-in text mode, so no Markdown extension is needed. After switching, you get text-mode editing features while other Markdown files keep their existing mode.

```elisp
(require 'eglot)
(define-derived-mode notee-mode text-mode "NoteE")
(add-to-list 'eglot-server-programs '(notee-mode . ("notee" "lsp")))
(defun notee-project (dir)
  (when-let* ((root (locate-dominating-file dir ".notee")))
    (cons 'transient root)))
(add-hook 'notee-mode-hook
          (lambda () (add-hook 'project-find-functions #'notee-project nil t)))
```

Open a note inside the vault, run `M-x notee-mode`, then run `M-x eglot`. Other notes in the same vault can also be switched to `notee-mode` manually. The project root is the nearest directory containing `.notee`.

## Try it

At the vault root, create `目标.md` with `# 目标正文` on the first line. Then create `test.md` with the following content.

```markdown
中文😀 [[目标]]
@input bad-name
```

| Action | Helix | Emacs | Expected result |
| --- | --- | --- | --- |
| Put the cursor on `目标` | `Space k` in normal mode | Inspect Eldoc | Shows the target path and title |
| Go to definition | `gd` | `M-.` | Opens `目标.md` |
| Return and edit line 2 | `Ctrl-o` | `M-,` | Change `bad-name` to `good`; the variable-name error disappears without saving |
| Type `@pr` on a new line | `Ctrl-x` in insert mode | `M-x completion-at-point` | Choose `property` to get `@property` |

After completing the directive, add ` tag="work"`. A bare `@property` is still an error because its arguments are missing.

The test environment was Linux with a space in the vault path. Helix 25.07.1 was exercised in a terminal; Emacs 31.1 was driven headlessly through Eglot. Flymake diagnostics, completion candidates, hover responses, and Xref definition locations were checked. Emacs popups and key bindings were not verified. Both runs used `NOTEE_PY_LSP=""` to disable the Python proxy.

## Troubleshooting the connection

- If a wiki link jumps to the wrong vault, check the `NOTEE_ROOT` inherited by the editor. It overrides the project directory passed by the client. Other editors that support custom stdio servers can also run `notee --root "/absolute/path/to/vault" lsp` directly, with one process per vault.
- If `@py` blocks have no Python completion, check the [Python language server settings](settings.en.md) and the editor's `PATH`. The proxy needs basedpyright or pyright; see the [CLI reference](cli.en.md) for details.
