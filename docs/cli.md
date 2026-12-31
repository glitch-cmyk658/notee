# CLI 参考

**简体中文** · [English](cli.en.md)

> 本文件汇总 `notee` 的命令行为、退出码、JSON 契约与内部机器接口。架构与状态模型见 [../DESIGN.md](../DESIGN.md)，daemon 与提醒的运行语义见 [daemon.md](daemon.md)。

## 命令概览与行为

```text
notee [--lang auto|zh-CN|en] [--root DIR] [--python CMD] [--timeout SECS] [<command>]

不带子命令直接运行 `notee` 会打开 TUI（等同于 `notee tui`）。常用命令：

  demo        新建 ./notee-demo/ 并用 Python 运行内置任务看板
  quick       在当前终端用 nvim 写随手记；退出后选工作区（--root 时跳过）再选合集
  remind      一行设提醒/查提醒/取消提醒：notee remind 17:00 吃药；daily 08:00 吃药；tomorrow 09:30 交作业；remind；remind cancel 3
  tui         打开工作区选择页 / 合集总览 / 只读阅读器（任意目录都能运行）
  run         编译并执行整篇笔记；--input KEY=VALUE 可重复；--notify 按 @trigger 的同一链路发桌面通知（不消耗 trigger 状态）
  deps        查看 @depends 数据来源，用 --reverse 查直接使用者
  preview     只读查看上次成功结果，默认核对输入，--cached 跳过核对
  check       解析并语法检查 @py 块，不执行
  doctor      只读检查运行环境、配置、笔记、双链和定时任务
  triggers    列出 @trigger：状态、下次运行时间、笔记、表达式、上次运行结果，以及 daemon 是否在运行/监听
  history     查看最近的执行历史（默认聚合所有工作区；--limit N 默认 20）
  search      全文搜索笔记（默认搜所有登记工作区；--regex/--collection/--tag/--property/--limit）
  workspace   列出工作区路径；add DIR / remove DIR 管理登记表
  daemon      常驻调度 @trigger（默认盯所有已登记工作区；--root 只盯单库；通常交给 systemd）
  lsp         在 stdio 上运行语言服务器（nvim 插件自动启动）：实时语法诊断、hover、补全、双链跳转、@py Python 代理
```

- `--lang` 临时覆盖[全局语言](settings.md#语言)，适用于终端界面、示例、命令帮助说明、常用命令输出和桌面通知。例如 `notee --lang zh-CN` 打开中文界面，`notee tui --lang en` 打开英文界面。用 `notee demo --lang en` 创建英文示例。`--json` 字段名保持不变，`stdout` 保存所选示例的实际输出。
- `demo` 在当前目录新建 `notee-demo/`，写入 `.notee` 标记和四篇 Markdown，运行内置的 `board.md`，结果保存在示例库的 `.state/`。不登记工作区，忽略 `NOTEE_ROOT`，不接受 `--root`。支持 `--python`、`--timeout` 和 `--json`（与 `run` 同结构，`command` 为 `demo`）。已有同名路径时返回 1，不覆盖、不执行。Python 启动失败会保留示例，解决问题并核对代码后可用 `notee run notee-demo/board.md` 重跑。
- `run`、`deps`、`preview` 和 `check` 从笔记所在目录逐级向上查找最近的 `.notee` 标记，以包含标记的目录为库根。找不到标记时，直接用笔记所在目录作为库根。这四条命令都无需预先登记工作区。若显式传入 `--root DIR`，解析符号链接后笔记必须位于该目录内。
- `lsp`：参见 [Helix 和 Emacs 配置](editors.md)。在 stdin/stdout 上跑 LSP（JSON-RPC 2.0，全量文档同步），给编辑器提供实时语法诊断（一次报全部 NoteE 指令解析错误）、`@` 指令与 `@property`/`@query` 参数补全、指令/双链 hover 和双链跳转定义；并代理 Python 语言服务器为 `@py ... @end` 块提供补全、hover、跳转定义与实时类型/语法诊断（和 NoteE 诊断合并显示，只发布映射回 `@py` 代码行的诊断）。库根取 `--root`/`NOTEE_ROOT`，否则取 LSP 客户端的 `rootUri`/`workspaceFolders`，或从打开的文件向上找 `.notee`。nvim 插件在库内打开笔记时自动用 `notee --root <库> lsp` 启动，一般不用手工运行。Python 服务器优先用 `NOTEE_PY_LSP`（空白分隔命令；空串=禁用），否则仅在全局 `lsp.python` 开启时（默认开启）在 PATH 与 `~/.local/bin` 里找 `basedpyright-langserver` / `pyright-langserver`；找不到时原有功能照常、只提示一次。
- `remind` 是全局的（存在 `~/.local/state/notee/reminders.json`），不需要在笔记库里，也不受 `--root` 影响；详见 [daemon.md](daemon.md) 的「一行提醒」。
- `triggers`/`history` **默认作用于所有已登记工作区**，不论 cwd 在哪（库内跑也不会缩窄）；`--root DIR`（或 `NOTEE_ROOT`）只作用于指定库。单库时保持原来的输出/JSON 形状；多库时人类输出按工作区分组/带路径前缀，JSON 顶层多出 `roots`，每条记录带 `root`。`daemon` 默认盯所有登记工作区，`--root`/`NOTEE_ROOT` 只盯单库。
- `search QUERY...`：默认搜**所有已登记工作区**（`--root DIR`/`NOTEE_ROOT` 缩到单库）。字面模式按空白拆词、全部命中且不区分大小写；`--regex` 把整个查询当作一条不区分大小写的多行正则（`^`/`$` 匹配行首尾）。搜索范围包括文件名、标题、合集、标签、自定义属性 `key=value` 和正文原文；`--collection`/`--tag` 可重复（同标志内 OR，标志间 AND；`--collection ""` 匹配未收纳），`--property KEY=VALUE` 可重复（AND、精确匹配），`--limit N` 默认 50。人类输出是 grep 风格的 `绝对路径:行号: 片段`（只有标题/文件名/元数据命中且无正文行时显示 `路径: (匹配标题/文件名)`；无结果显示 `（没有匹配的笔记）`）；多工作区时先合并排序（匹配行数降序，再相对路径）再截断。
- 给 nvim 插件和测试用的机器接口（`inspect`、`links --stdin-note`、`--json`、`tui --cwd-file`、`daemon --once`）仍然保留，但已从 `--help` 隐藏，属于内部 API；人类日常只需要上面这组命令。
- 工作区登记表在 `~/.config/notee/config.json`，最近使用/上次合集在 `~/.local/state/notee/state.json`（遵循 `XDG_CONFIG_HOME`/`XDG_STATE_HOME`）；daemon 心跳写在各库自己的 `.state/daemon.json`（每个库独立，同一个库同一时间只有一个 daemon 实际执行，另起的 daemon 会靠 `.state/daemon.lock` 跳过该库；不同库可以各跑各的）。配置和状态文件带 `version: 1` 字段（读取兼容缺失/`0`/`1`，`>1` 报错拒绝）；保存时加锁并重新读盘合并外部改动（例如 TUI 开着时另开终端 `notee workspace add` 不会丢），再原子写回。`notee workspace` 每行打印一个绝对路径（方便复制）；`notee workspace add DIR` 登记一个目录（目录里没有 `.notee` 时会自动创建标记），`notee workspace remove DIR` 只移出登记表、不动文件。不再扫描 home 自动发现库；`notee tui --root DIR`、TUI 工作区选择页按 `a` 新建/添加、或 `quick` 收纳进某库时会把打开的库自动登记。
- 笔记读取/解析失败（包括仍使用已移除 `@notify` 的旧笔记）会被跳过而不是静默吞掉：`links`/`triggers`/`daemon` 的 JSON 与 stderr、TUI 状态栏、触发器浮层都会带 `warnings`/警告。Markdown 围栏代码块、`@py...@end` 和缩进代码块里的 `[[...]]`/`#` 不算链接或标题。
- `daemon` 启动时列出监听的工作区。用 `notee triggers` 查看触发计划。如果扫描后、执行前笔记发生变化，daemon 会跳过该次运行并报告原因。下一轮扫描读取更新后的计划。
- 触发器和提醒的投递语义是 at-least-once：先执行/发送成功，才记录已触发（`.state/triggers.json` 或提醒状态）；如果保存状态失败只告警、不记已触发，下一次 tick 可能把同一分钟/同一条提醒再执行或再通知一次。宁可重复，也不静默漏发。
- TUI 优先使用 `--root DIR`，其次使用 `NOTEE_ROOT`，最后才从当前目录向上查找最近的 `.notee` 标记。确定库根后，TUI 会直接打开并自动登记该库。三者都没有时显示**工作区选择页**。`quick` 显式给出 `--root`/`NOTEE_ROOT` 时直接写进指定库并跳过工作区选择；否则写完先选工作区再选合集。
- 全局 `daemon.notifications` 可设为 `"all"`（默认）、`"failures"` 或 `"off"`，只控制定时笔记的桌面通知，详见[用户配置](settings.md)。
- 执行超时按 `--timeout` → 库根 `.notee.toml` → 全局 `settings.toml` → 30 秒取值，见[用户配置](settings.md)；超出平台可表示范围（如 `--timeout 1e300`）会返回 `invalid` 错误而不是 panic。Unix 上超时会杀掉整个子进程组，非 Unix 只杀直接子进程。`@py` 输出通过临时文件捕获，不会因孙进程持有 stdout/stderr 而挂起。
- 退出码：0 成功；1 解析/输入/编译/运行失败，以及直接命令（`remind`/`workspace`/`triggers` 等）校验出的参数错误（如 `remind cancel` 缺编号、取消不存在的编号）；2 clap 层面的命令行用法错误（未知子命令、缺必填位置参数等）。
- `--json` 输出单行 JSON（内部机器接口，仍保留）。各命令的 JSON 键集合由 `crates/notee/tests/contract.rs` 契约测试固定；主要形状：
  - `run`/`check`：`ok`、`command`、`note`、`blocks`、`stdout`、`stderr`、`exit_code`、`duration_ms`、`state_path`、`output_path`、`output_written`、`inputs`、`error`。
  - `inspect`：`title`、`blocks`、`collection`、`tags`、`properties`、`inputs`（`name`/`required`/`default`/`line`）、`queries`（`var`/`collections`/`tags`/`properties`（`key`/`op`/`values`）/`sort`/`line`）、`triggers`、`output`。
  - `links`：单库时包含 `root`、`notes`（`path`/`rel_path`/`stem`/`title`/`collection`/`properties`/`headings`/`preview`/`links`/`backlinks`）、`lookup`（`stems`/`titles`）、`stats`（`collections`/`broken_links` 等）和 `warnings`（解析跳过提示），详见下方「命令契约」；多库时为 `roots` + `workspaces`（每项是一个 `LinkIndex`，也含 `warnings`）+ `warnings`。
  - `search`：`query`、`regex`、`results`、`warnings`，单库顶层另有 `root`（结果不带 `root`），多库顶层是 `roots`（每条结果带 `root`）；每条结果含 `path`/`rel_path`/`title`/`collection`/`tags`/`properties`/`matches`（每条 `line` 1-based、`text`），`matches` 只收录含任一关键词的正文行（仅文件名/标题/元数据命中时为空数组）。
  - `history`/`triggers`：单库输出原形状（`triggers` 顶层多一个 `daemon` 对象：`alive`/`heartbeat_ms`/`roots`/`watching`），多库时为 `roots` + 每条带 `root` 的条目 + `daemon` + `warnings`。
  - `daemon`：`--once`（内部测试钩子）单库输出 `root`/`fired`/`warnings`，多库为 `roots` + 每条带 `root` 的 `fired` + `warnings`（`fired` 每条含 `late_minutes`，0 为准点、>0 为补发分钟数）；常驻 `daemon --json` 输出 JSON Lines 事件（多库还会在登记表变化时发 `workspaces` 事件），投递提醒时输出 `{"event":"remind","id":…,"text":…,"kind":…,"schedule":…,"scheduled_ms":…,"late_minutes":…,"notified":…}` 事件。
  - `remind --json`：add/list/cancel 形状见本文「命令契约」与 [history.md](history.md) §7.10（add 带 `action`/`reminder`/`daemon`，list 带 `daemon`/`reminders`，cancel 带 `action`/`id`/`reminder`）。
  - `workspace --json`：返回 `workspaces` 数组（`path`/`last_opened_ms`/`notes`/`collections`/`last_collection`/`valid`）。
  - `links --stdin-note NOTE`：从 stdin 读取当前笔记全文作为该笔记的 overlay（编辑器未保存 buffer），只影响本次输出，不写回文件或缓存。

## 环境与工作区自检

```sh
notee doctor                       # 检查所有登记工作区
notee --root ~/notes doctor        # 只查一个目录，无需登记
notee doctor --json                # 给脚本或 AI 读取
```

默认读取工作区登记表和状态。指定 `--root` 或设置 `NOTEE_ROOT` 时跳过登记表，只检查指定库。自检直接解析 Markdown，不执行笔记、不写索引或状态、不启动 daemon，也不发送通知。

- **环境**　检查全局配置、Python、Python 语言服务和通知工具。Unix 下用 `--python` 指定的解释器（默认 `python3`）执行 `-I -S --version`，用 `busctl` 查询通知服务是否已注册，两项各限时 2 秒。请使用可信的解释器和 PATH。服务可能按需启动，未注册仅作提示。
- **每个库**　检查标记、超时配置、索引格式和版本、daemon 锁文件类型及心跳。心跳超过 120 秒或缺失且库内有定时任务时给出警告。锁文件存在本身不能证明 daemon 正在运行。逐项列出读取或解析失败的笔记、定时任务缺少默认值的输入、坏链、多义链接和缺失的标题。
- **退出码**　配置损坏、指定目录不存在或无法加载库等错误返回 1。单篇笔记异常、链接问题、可选工具缺失等不会导致非零退出。命令用法错误仍返回 2。
- **JSON**　单行对象含 `command`、`ok`、`errors`、`warnings`、`checks`。`errors` 和 `warnings` 分别为错误数和警告数，每条检查含 `root`（全局项为 `null`）、`name`、`level`（`ok`、`info`、`warning`、`error`）和 `message`。只有 `errors` 为 0 时 `ok` 才为真。报告可包含本机路径、链接与解析错误，分享前请检查内容。

## 5. CLI 契约（原 DESIGN §5）

```text
notee [--lang auto|zh-CN|en] [--root DIR] [--python CMD] [--timeout SECS] [<command>]

  不带子命令直接运行 `notee` 打开 TUI（等同 `notee tui`）

  demo
  doctor
  quick
  remind [17:00 内容 | tomorrow 09:30 内容 | daily 08:00 内容 | cancel <编号>]
  tui
  run <note.md> [--input KEY=VALUE ...] [--bind NAME=PATH ...] [--notify]
  deps <note.md> [--reverse]
  preview <note.md> [--input KEY=VALUE ... | --cached]
  check <note.md>
  triggers
  history [--limit N]
  search QUERY... [--regex] [--collection NAME] [--tag TAG] [--property KEY=VALUE] [--limit N]
  workspace | workspace add DIR | workspace remove DIR
  daemon
  lsp

内部机器接口（clap `hide`，不出现在 --help / README 主流程；供 nvim 插件、测试与包装脚本调用）：
  --json（支持此选项的命令输出单行 JSON）
  print-language
  inspect <note.md>
  links [--stdin-note NOTE]
  tui --cwd-file PATH
  daemon --once
```

- 退出码：`0` 成功；`1` 解析/输入/编译/运行失败；`2` clap 的参数用法错误。
- 普通模式：
  - `run` 把程序 stdout 原样写到标准输出、stderr 写到标准错误；失败时追加一行 `notee: <error>` 到标准错误。
  - `check` 成功时静默；失败时转发 Python 的 stderr 并追加 `notee: <error>`。
- JSON 模式（`--json`）：stdout 只输出一行 JSON。
  - 执行阶段结果字段：`ok`、`command`、`note`、`blocks`、`stdout`、`stderr`、`exit_code`、`duration_ms`、`state_path`、`output_path`、`output_written`、`inputs`、`error`。
  - 执行前错误字段：`ok=false`、`command`、`error: {kind, message}`；`kind` 为 `parse` / `input` / `dependency` / `invalid` / `note` / `io` / `python_not_found`。
  - 退出码不因 `--json` 改变：失败仍为 1。
- `--input` 重复同一 key 或缺少 `=` 报错；`--timeout` 必须为正数。
- `run --notify`：手动运行后按 @trigger 同一 `notify-send` 链路发一条桌面通知（标题=笔记标题，正文规则同 daemon；有 `@trigger` 时回退文案用第一个表达式，否则用 `manual`）；笔记层面的执行前错误（解析错误、缺必填 `@input`、找不到笔记）以及 `--input` 格式错误也发 `运行失败：…` 通知；`--timeout` 等全局参数错误在进入 run 流程前就报命令行错误，不通知。通知元数据（标题/第一个 `@trigger`）在运行前用宽松解析读取，脚本改写/删除自己的笔记也不会丢；不写 `.state/triggers.json`，历史 `trigger` 仍为 `null`；`notify-send` 失败或超过 3 秒未返回时，NoteE 在 stderr 提示，保留笔记的输出和退出码。
- `preview` 只读显示上次成功输出和最近一次尝试。失败或超时会保留旧结果。默认核对笔记原文、路径、注入的元数据、Python 命令、合并后的参数、上游笔记内容和每条查询的有序结果。`@query` 和 `@depends` 都会设置 `has_queries`，核对时重新只读扫描笔记库。缺必填值时用 `--input KEY=VALUE` 明确提供，默认值可覆盖。也可单独使用 `--cached` 跳过核对。不会运行 Python、创建目录、写历史或发通知。Python 自行读取的时间、网络、环境和外部文件无法核对。
  - `--json` 返回 `ok`、`command`、`note`、`preview`。预览状态属于正常响应，退出码为 0。笔记路径错误、参数格式错误沿用通用错误结构。
  - `preview` 含 `status`（`missing` 尚无成功结果、`unavailable` 缓存或依赖不可用、`unverified` 尚未核对、`stale` 已过期、`matched` 已记录的输入未变）、本地化的 `message`、`has_queries`、可空的 `last_success` 和 `last_attempt`。
  - 两条记录均含 `started_at_ms`、`origin`（`manual` / `scheduled`）和 `truncated`。成功记录含 `stdout`，尝试记录含 `error` 和 `status`（`started` 未确认完成、`ok`、`error`、`timeout`）。预览输出和错误各限 16 KiB，可能包含隐私信息。旧版运行记录没有输入摘要，需要重新运行一次才有预览。
- `inspect`：只解析笔记并输出元数据（不执行 Python、不查询库、不写状态），`--json` 字段：`ok`、`command`、`note`、`title`、`blocks`、`collection`、`tags`、`properties`、`inputs`（`name`/`required`/`default`/`line`）、`queries`（`var`/`collections`/`tags`/`properties`（`key`/`op`/`values`）/`sort`/`line`）、`triggers`（规范化表达式）、`output`。nvim 插件用它读取必填 `@input`，避免在 Lua 里维护第二套解析器。
- `daemon`/`history`/`triggers`/`links`/`search` 的库根解析（2026-12-25 起，见 [history.md](history.md) §7.7）：`--root DIR`（或 `NOTEE_ROOT`）只作用于该库；否则默认作用于**所有已登记工作区**，与 cwd 无关（2026-12-27 移除 `--last`）。`daemon --once` 是隐藏的内部测试钩子：只检查当前分钟并退出，不写心跳；正式调度走下面的 `run_due_since` 与心跳/补发（[history.md](history.md) §7.9）。`daemon --json` 常驻时输出 JSON Lines 事件，`--once --json` 输出单个汇总对象（`fired` 每条含 `late_minutes`，0 为准点、>0 为补发分钟数）；`history`/`triggers` 的 JSON 输出对应列表（多库时 `roots` + 每条带 `root`）。`triggers` 人类输出最上面一行是 daemon 状态（运行中/未运行/最后心跳多久前/没有监听哪些库），每条为「下次运行时间 / 状态 / 标题 (相对路径) / [表达式]」，非 `armed` 用 `—`，附提示信息；列表按下次运行时间升序（`fired`/`disabled`/`never` 排在后面）；多库时按工作区分组。每条 trigger 有历史时追加「上次 `<时间> <状态>`」：按该 trigger 表达式匹配历史（多表达式合并/带 `（补发）` 的标签会拆分），补发记录加 `（补发）`；若没有该 trigger 的定时记录，则回退显示该笔记最近一次手动运行并标 `（手动）`。`triggers --json` 单库/多库顶层都带 `daemon` 对象：`alive`（当前 scope 内至少一个库有 120 秒内的新鲜心跳，未来时间戳不算）、`heartbeat_ms`（最近一次心跳，无则 `null`）、`roots`（当前 scope 内有新鲜心跳的库，按库自己的 `.state/daemon.json` 判断）、`watching`（alive 且当前 scope 内每个库都有新鲜心跳；空 scope 为 false）。`daemon` 中单篇笔记的解析/运行失败不会杀死 daemon，失败会记录在历史与日志里。每个库 tick 前抢 `<库>/.state/daemon.lock`（flock 非阻塞），被占用或加锁失败时跳过该库并把原因放进 `warnings`（`--once` 单库仍返回 `ok:true`、`fired` 为空）；`daemon --once` 也走同一把锁。
- `links`（隐藏内部命令）：库根解析同 daemon（`--root`/`NOTEE_ROOT`/默认全部）；单库 `--json` 顶层字段 `ok`、`command`、`root`、`notes`、`lookup`、`stats`、`warnings`，多库为 `ok`、`command`、`roots`、`workspaces`（每项一个 `LinkIndex`，也含 `warnings`）、`warnings`。`notes` 每项：`path`、`rel_path`、`stem`、`title`、`collection`（可空）、`properties`（自定义属性 `key=value` 对象）、`headings`（`line` 1-based、`text`）、`preview`（最多两行正文预览）、`links`、`backlinks`（`source`、`line`、`text`）。`links` 每项：`line`（1-based）、`start_col`/`end_col`（行内 0-based 字节偏移，结束为开区间）、`raw`/`target`/`anchor`/`display`/`label`、`status`（`ok`/`broken`/`ambiguous`）、`target_path`、`matches`（歧义候选路径）、`heading`、`heading_line`、`heading_missing`。`lookup` 为 `stems`/`titles`（小写键 → 路径数组，供补全按方案 A 查找）；`stats` 为 `root`/`notes`/`links`/`resolved`/`broken`/`ambiguous`/`missing_heading`/`orphans`/`collections`/`broken_links`。`--stdin-note NOTE` 仅配合编辑器 overlay 使用，路径可为绝对路径、相对 cwd 或相对库根；note 必须落在库根内；多库默认范围下若给了 `--stdin-note`，按其祖先 `.notee` 解析为单库。所有 `--json` 输出的键集合由 `crates/notee/tests/contract.rs` 固定为契约测试，改动需同步更新测试与本节。
- `search`（2026-12-28 新增，见 [history.md](history.md) §7.17）：`notee search QUERY... [--regex] [--collection NAME]... [--tag TAG]... [--property KEY=VALUE]... [--limit N]`，默认搜所有登记工作区（`--root`/`NOTEE_ROOT` 单库）。人类输出 grep 风格（`路径:行号: 片段`，仅元数据命中时 `路径: (匹配标题/文件名)`，多工作区合并排序后截断并提示总数）；`--json` 单库顶层 `ok`/`command`/`root`/`query`/`regex`/`results`/`warnings`，多库为 `roots` 替代 `root` 且每条结果带 `root`，结果项字段 `path`/`rel_path`/`title`/`collection`/`tags`/`properties`/`matches`（`line`/`text`）。
- `workspace`：无子命令时每行打印一个已登记工作区路径（按最近使用排序）；`workspace add DIR` 规范化并登记（缺少 `.notee` 自动创建），`workspace remove DIR` 只移出登记表和状态、不删文件；`--json` 输出 `ok`/`command`/`workspaces`（每项 `path`/`last_opened_ms`/`notes`/`collections`/`last_collection`/`valid`）或 add/remove 的 `action`/`path`/`added`/`created_marker`。
- `remind`：全局轻量提醒，不进笔记库，不受 `--root` 影响。`notee remind ...` 的 `args` 由核心 `parse_remind_words` 解析：`17:00 内容`（下一次 17:00，即今天未过则今天、已过则明天）、`tomorrow/明天 09:30 内容`、`daily/每天/每日 08:00 内容`；时间为 24 小时制 `HH:MM`（允许 `H:MM`），其余词以空格拼成内容。无参数或 `list`/`ls`/`列表` 列出提醒与提醒服务状态；`cancel <编号>` 取消（编号为稳定 id，不重用）。提醒保存在 `~/.local/state/notee/reminders.json`（`version`/`next_id`/`reminders`；每条含 `id`/`text`/`kind`（`once`/`daily`）/`time`/`date`（仅一次性，`YYYY-MM-DD`）/`created_ms`/`last_fired_minute`），读取时版本 `>1` 报错、损坏报明确错误；写文件加锁（锁整个读→通知→回写周期）并原子写。`--json`：add 为 `ok`/`command`/`action:"add"`/`reminder`/`daemon`；list 为 `ok`/`command`/`action:"list"`/`daemon`/`reminders`；cancel 为 `ok`/`command`/`action:"cancel"`/`id`/`reminder`；错误沿用 `ok:false`/`command`/`error`。`reminder` 字段：`id`/`text`/`kind`/`time`/`date`/`schedule`/`created_ms`/`last_fired_minute`；`daemon` 字段：`running`/`heartbeat_ms`（提醒心跳在 `~/.local/state/notee/remind-daemon.json`，120 秒内且不在未来为运行中；daemon 只在成功读到提醒文件后才刷新这个心跳，提醒文件损坏时不会假装在正常投递）。人类输出顶部显示提醒服务状态，每条显示 `#编号 计划 内容`（每天提醒有上次时间时附加 `· 上次 <时间>`）；添加时若提醒服务没在运行会往 stderr 提示。
- `lsp`：在 stdin/stdout 上运行语言服务器（JSON-RPC 2.0，LSP 3.17 子集），详见 [history.md](history.md) §7.13（另见 [history.md](history.md) §7.14 的 `@py` Python LSP 代理：`NOTEE_PY_LSP` 可覆盖或禁用 Python 服务器）；通常由 nvim 插件自动启动，无需手工运行。库根取 `--root`/`NOTEE_ROOT`，其次 `initialize` 的 `workspaceFolders`/`rootUri`/`rootPath`，再其次从打开的文件向上找 `.notee`。

## 单篇笔记依赖

假设库里有 `数据/基线.md`，在库根新建 `报告.md` 并写入以下内容。

```markdown
@depends before = [[基线]]
@py
print(before["title"], len(before["text"].splitlines()))
@end
```

```bash
notee deps 报告.md
notee run 报告.md --bind before=数据/基线.md
notee deps 数据/基线.md --reverse
```

- `before` 是一个字典，字段同 `@query` 的单条结果。上游的代码块只作为文本传入。只有手动运行报告时才执行报告本身的脚本。普通双链仍用于导航。
- 首次运行时核对库内相对路径。多条声明可重复传 `--bind`。运行成功后，预览缓存会记住绑定。新增变量、更改链接目标名或路径、移动库或丢失缓存后需要重新确认。修改同一路径的正文会使结果过期，改显示名无需重新绑定。
- 优先匹配不含扩展名的文件名，再匹配标题，忽略大小写。`check` 会检查目标，不会接受绑定。目标缺失、歧义、自引用、重复指向同一文件或扫描不完整都会阻止运行。`--bind` 无法代选歧义目标。只支持无锚点的整篇笔记，至少要有一个 `@py` 块，不能搭配 `@trigger`，`@output` 不能覆盖上游。
- `deps --json` 返回 `ok`、`command`、`note`、`review_id` 和 `dependencies`。每项含 `line`、`var`、`target`、`path`、`previous`（空或上次的 `target` 和 `path`）及 `needs_confirmation`。加 `--reverse` 时，后两个顶层字段换成 `consumers`，每项含 `source`、`line`、`var`、`target`，按来源路径和行号排序。只列出当前能解析的直接依赖，含待确认项。两个方向都只读磁盘文件。
