# 在 Helix 和 Emacs 中使用 NoteE

**简体中文** · [English](editors.en.md)

把 `notee` 放进编辑器的 `PATH`，在带有 `.notee` 标记的笔记库里打开 Markdown 文件。编辑器会启动 `notee lsp`，通过标准输入输出与它通信。无需启动 daemon。

语言服务器提供 NoteE 语法诊断、指令和属性补全、指令与双链悬停说明、双链跳转。NoteE 专用语法高亮、断链高亮、`[[` 补全和 `:ce`、`:ck` 等命令由 [Neovim 插件](nvim.md)提供。

## Helix

在可信笔记库的根目录创建 `.helix/languages.toml`，从该目录启动 Helix。已有 Markdown 配置时合并到同一个语言条目。下面的列表只启用 NoteE，如需保留其他 Markdown 语言服务器，把它们的名字也放进列表。

```toml
[language-server.notee]
command = "notee"
args = ["lsp"]

[[language]]
name = "markdown"
roots = [".notee"]
language-servers = ["notee"]
```

在库根运行 `hx --health markdown`，确认能看到 `✓ notee`。有些发行版的命令叫 `helix`。如果只改了 `roots`，它不会限制哪些文件会启动服务器，所以建议把配置放在库内。

## Emacs + Eglot

在 Emacs 里求值下面这段配置。示例用内置的文本模式派生出独立的 `notee-mode`，无需安装 Markdown 扩展。切换后使用文本模式的编辑功能，其他 Markdown 文件保持原有模式。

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

打开库内笔记，执行 `M-x notee-mode`，再执行 `M-x eglot`。同一个库中其他笔记也可以手动切换到 `notee-mode`。项目根目录取最近的 `.notee` 所在目录。

## 试一试

在库根创建 `目标.md`，首行写 `# 目标正文`。再创建 `test.md`，写入以下内容。

```markdown
中文😀 [[目标]]
@input bad-name
```

| 操作 | Helix | Emacs | 预期结果 |
| --- | --- | --- | --- |
| 将光标放在「目标」上 | 普通模式按 `Space k` | 查看 Eldoc | 显示目标路径和标题 |
| 跳转到定义 | `gd` | `M-.` | 打开 `目标.md` |
| 返回后修改第二行 | `Ctrl-o` | `M-,` | 将 `bad-name` 改为 `good`，无须保存，变量名错误就会消失 |
| 在新行输入 `@pr` | 插入模式按 `Ctrl-x` | `M-x completion-at-point` | 选择 `property` 后得到 `@property` |

补全后再写上 ` tag="工作"`。单独的 `@property` 缺少参数，仍会报错。

实测环境为 Linux，库路径包含空格。Helix 25.07.1 在终端里操作，Emacs 31.1 用批处理连接 Eglot，检查了 Flymake 诊断、补全候选、悬停响应和 Xref 定义位置，未验证 Emacs 的弹窗和按键。两次测试都用 `NOTEE_PY_LSP=""` 关闭了 Python 代理。

## 排查连接问题

- 如果双链跳错库，检查编辑器继承的 `NOTEE_ROOT`。它会覆盖客户端传入的项目目录。其他支持自定义 stdio 服务器的编辑器也可以直接用 `notee --root "/绝对路径/笔记库" lsp`，每个库启动一个进程。
- 如果只有 `@py` 块没有 Python 补全，检查 [Python 语言服务设置](settings.md) 和编辑器的 `PATH`。代理需要 basedpyright 或 pyright，详情见 [CLI 文档](cli.md)。
