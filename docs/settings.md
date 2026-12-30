# 用户配置

两个文件都可以省略。NoteE 仅读取它们，不会创建、改写或合并回磁盘。

## 全局默认值

在 `~/.config/notee/settings.toml` 中写入以下内容。若 `XDG_CONFIG_HOME` 为绝对路径，则使用 `$XDG_CONFIG_HOME/notee/settings.toml`。

```toml
[tui]
editor = ["nvim", "-p"]

[execution]
timeout_secs = 45
```

在 TUI 编辑笔记时（默认按 `e`），数组第一项是程序，其余项是参数，NoteE 最后追加笔记的绝对路径。参数按字面传递，不展开 `~`、环境变量或通配符。未配置时依次使用 `$VISUAL`、`$EDITOR`、`nvim`。`notee quick` 的自动保存依赖 Neovim，仍用 `NOTEE_NVIM` 或 `nvim`。

## 快捷键和配色

在全局 `settings.toml` 里添加需要修改的项，重启 `notee tui` 生效。以下示例用 `o` 编辑、`s` 搜索，并修改强调色和选中行背景。

```toml
[tui.keys]
edit = "o"
search = "s"

[tui.theme]
accent = "#89b4fa"
selected_bg = "#313244"
```

每个动作绑定一个可见的非空白字符，区分大小写。改键会替换原字符，在支持该动作的所有页面生效。不能和其他动作重复，包括未修改的默认键。要交换两个键，在同一份配置里同时修改两项。输入框仍按原样输入文字，方向键、Tab、Shift+Tab、PgUp、PgDn、Enter、Esc 和 Ctrl+C 保留。

| 动作 | 默认键 |
|---|---|
| 下移、上移、首项、末项 | `down = "j"`、`up = "k"`、`first = "g"`、`last = "G"` |
| 上一个、下一个合集 | `prev_collection = "h"`、`next_collection = "l"` |
| 上一页、下一页 | `page_up = "u"`、`page_down = "d"` |
| 编辑、新建笔记、新建合集 | `edit = "e"`、`new_note = "n"`、`new_collection = "c"` |
| [今日与待办](tui.md#今日与待办) | `agenda = "A"`（旧配置已占用 A 时保留原绑定，可另设入口键） |
| [阅读器运行](tui.md#运行当前笔记) | `run = "R"`（已有其他动作占用 R 时保留旧绑定，需另设运行键） |
| 搜索、触发器、刷新触发器 | `search = "/"`、`triggers = "t"`、`refresh = "r"` |
| 切换、添加工作区 | `workspaces = "w"`、`add_workspace = "a"` |
| 返回上层或退出 | `quit = "q"` |

颜色使用带引号的 `#RRGGBB`，建议使用支持真彩色的终端。如果没有颜色，检查环境变量 `NO_COLOR`，可用 `env -u NO_COLOR notee tui` 临时验证。可设置强调色 `accent`、辅助提示 `muted`、次要文字 `secondary`、警告和输入文字 `warning`、错误 `error`、选中行背景 `selected_bg`、弹窗背景 `popup_bg`。省略的颜色沿用原配色。阅读器正文语法高亮、`notee quick` 和外部编辑器保持原样。

## 定时通知和 Python 语言服务

这两项只读全局 `settings.toml`。例如，只在定时笔记运行失败时通知，同时关闭编辑器里的 Python 语言服务。

```toml
[daemon]
notifications = "failures"

[lsp]
python = false
```

| `daemon.notifications` | 定时笔记的桌面通知 |
|---|---|
| `"all"`（默认） | 每次触发都通知，包括只有标题和 `@trigger` 的提醒笔记 |
| `"failures"` | 仅运行失败时通知，纯提醒笔记成功触发时也会静音 |
| `"off"` | 全部静音，包括执行失败 |

通知策略只影响弹窗。笔记仍按时执行并记录结果，静音期间的通知不会在恢复后补发。需要单独提醒时可用 `notee remind`，它和手动 `notee run --notify` 都不受此项影响。

`lsp.python` 默认开启。设为 `false` 后重启 `notee lsp`（或重开编辑器），不再自动启动 Python 语言服务器，也不提示缺少服务器。NoteE 指令诊断、补全、双链跳转以及笔记的 Python 执行照常可用。环境变量 `NOTEE_PY_LSP` 优先于此开关，非空时使用指定命令，空串沿用原有禁用并提示一次的行为。

## 单个工作区

如果只有报表库需要多等一会儿，在该库根目录创建 `.notee.toml`。

```toml
[execution]
timeout_secs = 120
```

保留原有的 `.notee` 工作区标记。`.notee.toml` 不能代替它，也无须修改工作区登记表 `config.json`。目前库内只允许设置执行超时，不能指定要启动的编辑器。

## 如何生效

- `run`、`check`、阅读器运行和 `daemon` 依次采用显式 `--timeout`、工作区值、全局值、内置 30 秒。超时以秒为单位，可以写小数，必须是平台能表示的有限正时长。桌面通知的超时独立计算。
- 例如上面的报表库使用 120 秒，其他库使用 45 秒。在报表库临时执行 `notee --timeout 10 run report.md` 时使用 10 秒，两份配置都不改动。显式指定超时时，`run` 和 `check` 跳过两份配置。TUI 和 `daemon` 仍读取全局文件以获取界面配置或通知策略，跳过工作区配置。
- TUI 在启动时读取全局配置。常驻 daemon 每分钟调度时重读全局配置和各库配置，全局配置有误时暂停笔记调度，独立提醒仍会投递。配置修复后下一轮自动重试。对于工作区配置，一个库配置有误时会报告错误并跳过该库，其他库继续运行。
- 读取配置时，语法错误、未知字段或无效值会报错。使用 UTF-8 普通文件，最大 1 MiB。Unix 下工作区配置不跟随符号链接。程序不会从笔记子目录逐级合并配置。
