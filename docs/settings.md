# 用户配置

**简体中文** · [English](settings.en.md)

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

## 语言

在全局 `settings.toml` 的第一段表头（如 `[tui]`）之前写入：

```toml
language = "auto"
```

可选 `"zh-CN"`、`"en"` 和默认的 `"auto"`。自动模式依次查看 `LC_ALL`、`LC_MESSAGES`、`LANG`，采用首个非空值。中文环境（如 `zh_CN.UTF-8`）使用简体中文，其他环境（包括 `C` 或未设置）使用英文。

语言设置适用于终端界面、`quick` 速记、`demo` 示例、命令帮助说明、工作区、搜索、诊断、提醒、定时任务、历史记录和桌面通知。英文界面的 `[Inbox]` 表示未收纳，遇到同名合集时会额外加一层方括号。

- `notee --lang zh-CN` 打开中文界面。`notee demo --lang en` 生成英文示例。`--lang auto` 临时恢复自动判断。工作区配置不支持设置语言。
- `check`、`inspect`、`run` 和终端阅读器运行前检查会用所选语言报告首个 NoteE 指令语法错误，保留原始行号。工作区和配置校验、搜索、笔记执行、合集与属性清单、触发器状态的错误和警告也会随语言切换。操作系统、第三方库和 Python 返回的详细错误保留原文。
- Neovim 插件在 `setup()` 时调用配置的 `notee` 获取语言，用于搜索、链接、运行面板、命令和快捷键说明。若程序缺失、版本过旧或查询超时，插件按系统语言显示。修改语言后请重开 Neovim。
- `notee lsp` 启动时确定 NoteE 指令诊断、指令和链接悬停提示、补全说明及 Python 语言服务器连接提示的语言。修改设置后请重启语言服务器或重开编辑器。Python 语言服务器返回的诊断保留原文。
- `run --notify` 使用当前命令的语言。定时笔记和独立提醒使用 daemon 启动时选定的语言，修改全局语言后需重启 daemon。单次添加提醒时传入的 `--lang` 不会写入提醒。
- `history`、`triggers` 和终端触发器列表按当前语言显示状态。历史记录里的错误详情保留运行时的原文。
- 笔记、提醒正文和 Python 输出保持原文。`--json` 的字段名、状态值和提醒的 `schedule` 标签保持兼容，诊断消息等说明文字可能随语言变化。脚本请读取结构化字段。
- clap 自动生成的参数解析错误和帮助标题保留原文。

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
| [过期报告中心](tui.md#过期报告中心) | `reports = "P"`（旧配置已占用 P 时保留原绑定，可另设入口键） |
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
- 例如，上面的报表库使用 120 秒，其他库使用 45 秒。`notee --timeout 10 run report.md` 只把本次运行的超时设为 10 秒。显式指定超时时，`run` 和 `check` 忽略两份配置中的超时设置。若未传入 `--lang`，仍会读取全局配置来确定显示语言。TUI 和 daemon 会跳过工作区配置，仍读取全局配置中的界面设置或通知策略。
- TUI 在启动时读取全局配置。常驻 daemon 每分钟调度时重读全局配置和各库配置，全局配置有误时暂停笔记调度，独立提醒仍会投递。配置修复后下一轮自动重试。对于工作区配置，一个库配置有误时会报告错误并跳过该库，其他库继续运行。
- 读取配置时，语法错误、未知字段或无效值会报错。使用 UTF-8 普通文件，最大 1 MiB。Unix 下工作区配置不跟随符号链接。程序不会从笔记子目录逐级合并配置。
