# NoteE 设计文档

> 状态：v0.1（core + CLI）、v0.2 nvim 插件、v0.3 ratatui TUI / 随手记、v0.4 `@trigger` 调度 daemon / 执行历史已实现（见 §7.1、§7.2、§7.3），并包含 §7.4–§7.20 的后续修补与功能演进（可靠性、JSON 契约、全局工作区、TUI、提醒、LSP、稳定性、变量校验、自定义属性与全文搜索、并发与崩溃恢复、大文件拆分与 nvim 解耦、暂缓项清理等）。SQLite 放在后续版本。
> 显示名 NoteE，命令与 crate 名 `notee`；本文件是开工前与需求方确认过的定稿。

## 1. 定位

NoteE 是一个**本地 Markdown 笔记工作台**：收集、整理、查询、执行、提醒和定时任务都围绕同一个纯文本笔记库展开。

> 专注于 Markdown：笔记默认是普通正文，只有显式标出的片段才是程序；通过 `:ce`（或 CLI `notee run`）把整篇笔记编译成一个执行单元并运行一次，执行结果进入独立输出区/状态文件，不污染正文。

核心模型：

- **正文默认，代码显式**：只有 `@py ... @end` 块参与编译执行。
- **整文件编译，整文件执行**：所有 `@py` 块先全部编译，再按顺序在一个共享命名空间里执行。
- **多种入口，显式触发**：CLI、TUI、nvim 插件、`notee lsp`、`notee daemon` 与 `notee remind` 共用同一套 Rust 解析/索引/执行核心；执行可手动 `notee run`/`:ce`，也可由 `@trigger` 定时调度。
- **结果与状态分离，不写回正文**：stdout/stderr 进入 `.state/<note>.json`，`@output` 可选导出到独立文件。
- **专注于 Markdown**：元数据、查询、代码、输出声明都在笔记里；索引和状态是派生数据，可重建。
- **双链是隐式引用，`@query` 是显式查询**，两者共用 Rust `Vault` 解析与索引层（nvim 通过 `notee links --json` 消费链接索引）。

不是 Jupyter，不是 REPL，不是行内计算工具。

## 2. 语法（v0.1 定稿）

### 2.1 一般规则

- 指令必须从行首第 0 列开始，出现在 Markdown 围栏代码块（三个反引号或三个波浪线）之外。
- 行首 `\@` 转义为普通正文。
- 未知的 `@xxx` 指令是带行号的编译错误。
- 参数用空白分词；值含空白时用双引号包裹（支持 `\"`、`\\`、`\n`、`\t` 转义）；多值用逗号分隔，不加空格，如 `tag="代办","其他"` 或 `tag=代办,其他`。
- `@end` 必须独占一行（允许行尾空白），结束最近的 `@py` 块；块内其余内容原样作为代码。
- 文件级指令可写在正文任意位置，习惯放在开头。
- v0.1 不提供 `@filter`，统一使用 `@query`。

### 2.2 代码块

```text
@py
print("hello")
@end
```

- 第一版只支持 `@py`；`@py` 行不接受参数（`@py id=load` 是编译错误）。
- 一篇笔记可以有 0..N 个块；所有块在编译阶段一起编译，任意一个块有语法错误则一个都不执行；全部通过后按出现顺序执行，共享同一个全局命名空间。
- 每个块编译时用空行补齐到原始行号（`compile(src, "<笔记绝对路径>", "exec")`），所以 traceback 显示原笔记路径和行号。
- 命名空间包含 `__name__ == "__main__"`、`__file__ == <笔记绝对路径>`、`__note__`（当前笔记的 `title`/`collection`/`tags`/`properties`/`path`），以及 `@input` / `@query` 注入的变量。

### 2.3 文件级指令

```text
@input date
@input date="2026-12-23"
@query todos = collection="工作" tag="代办","其他" priority>="P2" sort=-priority
@property collection="学习" tag="代办","其他" status="doing"
@trigger at 21:30
@trigger every day 21:30
@trigger cron="30 21 * * *"
@output result.md
```

#### `@property`

- 当前笔记自身的元数据：`collection` 单个（重复出现时后者覆盖），`tag` 多个（累积去重），以及任意自定义 `key="value"` 属性（值一律字符串；重复出现时后者覆盖，与 `collection` 一致）。
- 自定义属性键是 ASCII 标识符（字母或 `_` 开头，后接字母/数字/`_`/`-`，例如 `status`、`due-date`）；`collection`、`tag`、`sort` 是保留键，不能用作自定义键。值用与 `@property` 其他参数相同的引号/转义规则，多值只对 `tag` 有意义（自定义属性取单值字符串）。
- 库根可选的 `.notee-properties.json` 声明枚举属性的比较顺序：`{"version":1,"orders":{"priority":["P3","P2","P1"],"status":["todo","doing","done"]}}`。每个数组从小到大（最后一个最大），未知值排在所有声明值之后；缺文件视为无声明；文件损坏、未知字段、非法/保留键、空列表、重复值或 `version > 1` 时 `Vault::load` 直接报错（不静默丢弃）；`version` 缺失或 `0` 当 1。未声明顺序（或两边都不在声明列表里）时，两边都能解析为数字则按数值比较，否则按字符串比较。
- 笔记标题：第一条非空正文行（跳过指令、代码块、围栏代码块），去掉 Markdown 标题的 `#` 前缀；没有正文行时回退到文件名（不含扩展名）。

#### `@input`

- 声明运行输入，值一律是字符串。
- `@input name` 必填；`@input name="default"` 有默认值。
- 变量名必须是 ASCII 标识符，不能是 Python 关键字或 `__name__`/`__file__`/`__note__`（运行时会注入这些名字），也不能与任何 `@query` 变量重名；违规在解析期报错。
- CLI 用 `--input name=value` 提供/覆盖；缺失必填输入或出现未声明输入都报错。
- 将来的 nvim/TUI 在缺省时弹输入框；被 `@trigger` 调度的笔记必须给出默认值（v0.4 实现）。

#### `@query`

- 语法：`@query <变量名> = [collection=...] [tag=...] [自定义属性条件...] [sort=...]`；变量名规则同 `@input`（ASCII 标识符、非 Python 关键字/保留名、不能与 `@input` 或其他 `@query` 重名）。
- 条件按字段/属性 AND，同一条件多个值之间 OR；`collection`/`tag` 只允许 `=`。
- 自定义属性条件支持 `key="v"`、`key!="v"`、`key>"v"`、`key>="v"`、`key<"v"`、`key<="v"`（每个自定义键最多一条条件，重复报错）。`=`/`!=` 按字符串精确比较；`>`/`>=`/`<`/`<=` 用 §2.3 的顺序规则。缺该属性的笔记不匹配任何条件（包括 `!=`）。
- `sort` 取值：`-mtime`（默认，新在前）、`mtime`、`title`、`-title`、`path`、`-path`，或自定义属性 `key` / `-key`（按 §2.3 顺序比较；没有该属性的笔记总排在最后，不随升/降序翻转）。
- 无条件查询返回库内除当前笔记外的所有可解析 `.md` 笔记（按默认排序）。
- 结果注入为 `list[dict]`，每项字段：`title`、`text`（完整原始 Markdown）、`collection`（无则 `None`）、`tags`、`properties`（`dict[str, str]`）、`path`（绝对路径）。
- 始终排除当前笔记。
- 扫描范围：库根递归；跳过隐藏文件/目录（`.` 开头，含 `.state/`、`.notee`）、`node_modules/`、`target/`；只读 `.md`；无法读取或解析失败的文件在索引时跳过。
- v0.1 不支持函数式查询（如 `backlinks()`）；这些留给双链索引版本。

示例：

```python
for todo in todos:
    print(todo["title"], todo["tags"])
```

#### `@trigger`

- 支持三种形式：`at HH:MM`、`every day HH:MM`、`cron="..."`（也接受 `cron "..."`）。
- cron 五字段：分、时、日、月、周，范围分别 0-59、0-23、1-31、1-12、0-7；支持 `*`、数字、`a-b` 范围、逗号列表、`/步长`。
- 时间均按本机本地时区解释。`at HH:MM` 是一次性触发：在下一个该时刻执行一次；同一份笔记内容不会再次触发，修改笔记内容（内容指纹变化）后重新武装。`every day HH:MM` 每天触发。`cron="..."` 按五字段 cron 触发（周字段的 0 和 7 都表示周日；日字段与周字段同时受限时按 Vixie cron 语义，任一匹配即触发；`5/15` 表示从 5 开始到该字段上限每 15 步）。
- 一篇笔记可以有多个 `@trigger`；同一分钟有多个触发到期时只执行一次。被 `@trigger` 调度的笔记，所有 `@input` 必须有默认值；缺默认值的笔记不启用其触发器，`notee triggers` 显示 `disabled`，daemon 告警并跳过。触发状态保存失败只告警、不记已触发，因此投递语义是 at-least-once（极端情况下同一分钟可能重复执行/通知一次）。
- 每次定时触发后 daemon 都会自动发桌面通知（无需任何指令，见 §7.3）。
- 从未匹配过的 cron（如 2 月 31 日）不会触发；`triggers` 中状态为 `never`。搜索下次运行时间最多向后看 9 年（覆盖 2 月 29 日的最长间隔）。
- v0.4 起由 `notee daemon` 调度（见 §7.3）；解析与校验仍在解析器阶段完成。

#### `@output`

- 只接受一个相对路径（含空格需加引号）；不允许绝对路径和 `..`。
- 路径相对笔记所在目录；父目录不存在会自动创建。
- 解析路径时会把已有父目录的符号链接解开校验，确保最终写入位置仍在库根内；指向库外的符号链接目录会报错。
- 仅当本次运行成功时，把 `@py` 的 stdout 原始字节原子写入（临时文件 + rename）；运行失败/超时保持原文件不动。
- 不允许指向笔记自身，避免覆盖源文件。
- 不限制该文件同时是 `.md`；它是否进入笔记索引由扫描规则决定。

## 3. 编译与执行链路

```text
notee run note.md
  → 解析整篇笔记（指令 + @py 块）
  → 校验并合并 @input（CLI --input / 默认值）
  → 执行 @query（如有），生成变量
  → Python bootstrap 内先 compile 所有块（不执行）
  → 按顺序 exec 所有块（共享命名空间）
  → 捕获 stdout / stderr
  → 成功且有 @output：原子写入输出文件
  → 写 .state/<relative-note>.json
  → 追加一行到 .state/history.jsonl
```

- 解释器：默认 `python3`，可用 `--python CMD` 覆盖；要求系统中存在可执行的 Python 3。
- 子进程工作目录：笔记所在目录。
- 输入注入：参数与查询结果通过临时 JSON 文件交给 Python bootstrap（不占用 stdin）；stdin 设为 `/dev/null`。
- 环境变量继承当前环境，额外设置 `PYTHONIOENCODING=utf-8`、`PYTHONUTF8=1`。
- 输出捕获：Python 的 stdout/stderr 重定向到临时文件，子进程退出（或超时被杀）后读取当前文件内容；不用管道 + 阻塞 join 的读线程。这样 `@py` 里启动并继承 stdout/stderr 的后台孙进程即使长期存活，也不会让 `run_note` 卡住或让超时形同虚设；这种后台进程本身不会被自动清理。
- 超时：默认 30 秒（`--timeout SECS` 支持小数）。Unix 上子进程作为独立进程组启动，超时用 `SIGKILL` 杀整个进程组（并额外 `child.kill()` 兜底）；其他平台退化为只杀直接子进程，孙进程可能存活。
- 输出解码：状态与报告中按 UTF-8 有损解码（非 UTF-8 字节替换为 U+FFFD）；写 `@output` 时使用原始字节。
- 失败语义：
  - 解析错误、输入错误、`@output` 路径非法等发生在执行前，直接返回错误，不写状态。
  - 语法错误/运行时错误/超时/写输出失败发生在执行阶段，返回 `ok=false` 并写状态文件（`status`: `error` 或 `timeout`）。
- `notee check`：解析 + 用同一 bootstrap 的 `compile` 检查所有块，不执行、不查询、不写状态；语法错误时 `ok=false`，退出码 1。

## 4. 状态与存储

- 每个笔记一个状态文件：`<库根>/.state/<笔记相对路径>.json`，例如 `.state/sub/water.md.json`。
- 以原子方式写入（同目录临时文件 + rename），JSON 格式化并带尾部换行。
- 状态文件字段：

```json
{
  "version": 1,
  "note": "sub/water.md",
  "status": "ok",
  "ok": true,
  "blocks": 2,
  "exit_code": 0,
  "timed_out": false,
  "started_at_ms": 1766412345678,
  "duration_ms": 42,
  "inputs": {"date": "2026-12-23"},
  "stdout": "...",
  "stderr": "",
  "output": "out/result.md",
  "output_written": true,
  "trigger": null,
  "error": null
}
```

- `status`：`ok` / `error` / `timeout`；`exit_code` 在超时或信号终止时为 `null`。
- `trigger`：定时运行时为规范化的触发表达式（如 `every day 08:00`、`cron="* * * * *"`），手动运行为 `null`。
- 最新输出保存在状态文件的 `stdout` / `stderr` 中；v0.4 起每次已执行的运行（手动 `run`/`:ce` 和定时）还会向 `.state/history.jsonl` 追加一行 JSON：字段与状态文件基本一致（`version`、`note`、`title`、`trigger`、`status`、`ok`、`blocks`、`exit_code`、`timed_out`、`started_at_ms`、`duration_ms`、`inputs`、`stdout`、`stderr`、`output`、`output_written`、`error`）。有效记录超过 `500 + 50` 条时才裁剪回最近 500 条（追加与裁剪在 `.state/history.jsonl.lock` 文件锁内串行，避免并发追加丢失）；历史是派生数据，`run_note` 写入失败只在 stderr 告警，不影响运行结果/退出码/trigger 状态。历史中 `stdout`/`stderr` 每条上限 16 KiB（超出截断并加标记），完整最新输出仍在状态文件。解析/输入/`@output` 路径等执行前错误不写状态，也不写历史。
- 调度器内部状态保存在 `.state/triggers.json`：按笔记相对路径和规范化 trigger 记录 `last_fired_minute`（同一分钟不重复触发）与 `fingerprint`（一次性 `at` 的内容指纹，用于同内容不重复触发、改内容重新武装）。该文件是可重建的派生状态。
- 解析缓存保存在 `.state/vault-index.json`：`Vault::load` 缓存每个笔记的相对路径、size、mtime_ns、ctime_ns（Unix 取 `ctime`/`ctime_nsec`，非 Unix 为 0）及解析结果（标题、正文、合集/标签/自定义属性、触发器、必填输入），三者全部一致才命中，只重新读取/解析有变化的文件（ctime 覆盖保留 mtime 的同大小改写/恢复备份）；版本 3（2026-12-28 加 `properties` 后从 2 升级），不符、损坏或缺失时自动重建，相对路径不是 UTF-8 的文件不缓存。缓存写失败静默忽略，只读库仍可加载；删除该文件只会触发一次全量重建。
- 库根可选的 `.notee-properties.json` 是用户手写的属性顺序声明（不是缓存，不进入笔记扫描）：`version` + `orders`，语义与校验见 §2.3；`Vault::load` 每次读取并校验，坏文件直接让加载失败。
- 链接索引（`notee_core::link_index::LinkIndex`）从 `Vault` 构建，Rust 统一负责扫描、标题/合集提取、wikilink 解析、方案 A 解析、标题锚点、反向链接与链接统计；`notee links --json` 输出给前端。编辑器未保存当前 buffer 时通过 `--stdin-note NOTE` 从 stdin 传入该笔记全文作为 overlay：overlay 用宽松解析（编辑中途的非法指令不会让笔记从索引里消失），只在内存中替换该笔记，不写回文件，也不写入 `.state/vault-index.json` 缓存。
- `.state/` 不参与笔记扫描和 `@query`。
- 库根解析优先级：`--root DIR`（必须存在且包含笔记）→ 笔记祖先中含 `.notee` 标记的最近目录 → 笔记所在目录。
- v0.1 不使用 SQLite；v0.4 也暂不引入（JSON/JSONL + `.state/vault-index.json` 解析缓存足够，数据量小）。之后若引入，SQLite 只能是可随时删除并重建的索引/缓存，不能成为事实来源。

## 5. CLI（v0.1，v0.4 扩展调度命令）

```text
notee [--root DIR] [--python CMD] [--timeout SECS] [<command>]

  不带子命令直接运行 `notee` 打开 TUI（等同 `notee tui`）

  quick
  remind [17:00 内容 | tomorrow 09:30 内容 | daily 08:00 内容 | cancel <编号>]
  tui
  run <note.md> [--input KEY=VALUE ...] [--notify]
  check <note.md>
  triggers
  history [--limit N]
  search QUERY... [--regex] [--collection NAME] [--tag TAG] [--property KEY=VALUE] [--limit N]
  workspace | workspace add DIR | workspace remove DIR
  daemon
  lsp

内部机器接口（clap `hide`，不出现在 --help / README 主流程；供 nvim 插件、测试与包装脚本调用）：
  --json（所有子命令单行 JSON 输出）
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
  - 执行前错误字段：`ok=false`、`command`、`error: {kind, message}`；`kind` 为 `parse` / `input` / `invalid` / `note` / `io` / `python_not_found`。
  - 退出码不因 `--json` 改变：失败仍为 1。
- `--input` 重复同一 key 或缺少 `=` 报错；`--timeout` 必须为正数。
- `run --notify`：手动运行后按 @trigger 同一 `notify-send` 链路发一条桌面通知（标题=笔记标题，正文规则同 daemon；有 `@trigger` 时回退文案用第一个表达式，否则用 `manual`）；笔记层面的执行前错误（解析错误、缺必填 `@input`、找不到笔记）以及 `--input` 格式错误也发 `运行失败：…` 通知；`--timeout` 等全局参数错误在进入 run 流程前就报命令行错误，不通知。通知元数据（标题/第一个 `@trigger`）在运行前用宽松解析读取，脚本改写/删除自己的笔记也不会丢；不写 `.state/triggers.json`，历史 `trigger` 仍为 `null`；`notify-send` 失败时 stderr 提示。
- `inspect`：只解析笔记并输出元数据（不执行 Python、不查询库、不写状态），`--json` 字段：`ok`、`command`、`note`、`title`、`blocks`、`collection`、`tags`、`properties`、`inputs`（`name`/`required`/`default`/`line`）、`queries`（`var`/`collections`/`tags`/`properties`（`key`/`op`/`values`）/`sort`/`line`）、`triggers`（规范化表达式）、`output`。nvim 插件用它读取必填 `@input`，避免在 Lua 里维护第二套解析器。
- `daemon`/`history`/`triggers`/`links`/`search` 的库根解析（2026-12-25 起，见 §7.7）：`--root DIR`（或 `NOTEE_ROOT`）只作用于该库；否则默认作用于**所有已登记工作区**，与 cwd 无关（2026-12-27 移除 `--last`）。`daemon --once` 是隐藏的内部测试钩子：只检查当前分钟并退出，不写心跳；正式调度走下面的 `run_due_since` 与心跳/补发（§7.9）。`daemon --json` 常驻时输出 JSON Lines 事件，`--once --json` 输出单个汇总对象（`fired` 每条含 `late_minutes`，0 为准点、>0 为补发分钟数）；`history`/`triggers` 的 JSON 输出对应列表（多库时 `roots` + 每条带 `root`）。`triggers` 人类输出最上面一行是 daemon 状态（运行中/未运行/最后心跳多久前/没有监听哪些库），每条为「下次运行时间 / 状态 / 标题 (相对路径) / [表达式]」，非 `armed` 用 `—`，附提示信息；列表按下次运行时间升序（`fired`/`disabled`/`never` 排在后面）；多库时按工作区分组。每条 trigger 有历史时追加「上次 `<时间> <状态>`」：按该 trigger 表达式匹配历史（多表达式合并/带 `（补发）` 的标签会拆分），补发记录加 `（补发）`；若没有该 trigger 的定时记录，则回退显示该笔记最近一次手动运行并标 `（手动）`。`triggers --json` 单库/多库顶层都带 `daemon` 对象：`alive`（当前 scope 内至少一个库有 120 秒内的新鲜心跳，未来时间戳不算）、`heartbeat_ms`（最近一次心跳，无则 `null`）、`roots`（当前 scope 内有新鲜心跳的库，按库自己的 `.state/daemon.json` 判断）、`watching`（alive 且当前 scope 内每个库都有新鲜心跳；空 scope 为 false）。`daemon` 中单篇笔记的解析/运行失败不会杀死 daemon，失败会记录在历史与日志里。每个库 tick 前抢 `<库>/.state/daemon.lock`（flock 非阻塞），被占用或加锁失败时跳过该库并把原因放进 `warnings`（`--once` 单库仍返回 `ok:true`、`fired` 为空）；`daemon --once` 也走同一把锁。
- `links`（隐藏内部命令）：库根解析同 daemon（`--root`/`NOTEE_ROOT`/默认全部）；单库 `--json` 顶层字段 `ok`、`command`、`root`、`notes`、`lookup`、`stats`、`warnings`，多库为 `ok`、`command`、`roots`、`workspaces`（每项一个 `LinkIndex`，也含 `warnings`）、`warnings`。`notes` 每项：`path`、`rel_path`、`stem`、`title`、`collection`（可空）、`properties`（自定义属性 `key=value` 对象）、`headings`（`line` 1-based、`text`）、`preview`（最多两行正文预览）、`links`、`backlinks`（`source`、`line`、`text`）。`links` 每项：`line`（1-based）、`start_col`/`end_col`（行内 0-based 字节偏移，结束为开区间）、`raw`/`target`/`anchor`/`display`/`label`、`status`（`ok`/`broken`/`ambiguous`）、`target_path`、`matches`（歧义候选路径）、`heading`、`heading_line`、`heading_missing`。`lookup` 为 `stems`/`titles`（小写键 → 路径数组，供补全按方案 A 查找）；`stats` 为 `root`/`notes`/`links`/`resolved`/`broken`/`ambiguous`/`missing_heading`/`orphans`/`collections`/`broken_links`。`--stdin-note NOTE` 仅配合编辑器 overlay 使用，路径可为绝对路径、相对 cwd 或相对库根；note 必须落在库根内；多库默认范围下若给了 `--stdin-note`，按其祖先 `.notee` 解析为单库。所有 `--json` 输出的键集合由 `crates/notee/tests/contract.rs` 固定为契约测试，改动需同步更新测试与本节。
- `search`（2026-12-28 新增，见 §7.17）：`notee search QUERY... [--regex] [--collection NAME]... [--tag TAG]... [--property KEY=VALUE]... [--limit N]`，默认搜所有登记工作区（`--root`/`NOTEE_ROOT` 单库）。人类输出 grep 风格（`路径:行号: 片段`，仅元数据命中时 `路径: (匹配标题/文件名)`，多工作区合并排序后截断并提示总数）；`--json` 单库顶层 `ok`/`command`/`root`/`query`/`regex`/`results`/`warnings`，多库为 `roots` 替代 `root` 且每条结果带 `root`，结果项字段 `path`/`rel_path`/`title`/`collection`/`tags`/`properties`/`matches`（`line`/`text`）。
- `workspace`：无子命令时每行打印一个已登记工作区路径（按最近使用排序）；`workspace add DIR` 规范化并登记（缺少 `.notee` 自动创建），`workspace remove DIR` 只移出登记表和状态、不删文件；`--json` 输出 `ok`/`command`/`workspaces`（每项 `path`/`last_opened_ms`/`notes`/`collections`/`last_collection`/`valid`）或 add/remove 的 `action`/`path`/`added`/`created_marker`。
- `remind`：全局轻量提醒，不进笔记库，不受 `--root` 影响。`notee remind ...` 的 `args` 由核心 `parse_remind_words` 解析：`17:00 内容`（下一次 17:00，即今天未过则今天、已过则明天）、`tomorrow/明天 09:30 内容`、`daily/每天/每日 08:00 内容`；时间为 24 小时制 `HH:MM`（允许 `H:MM`），其余词以空格拼成内容。无参数或 `list`/`ls`/`列表` 列出提醒与提醒服务状态；`cancel <编号>` 取消（编号为稳定 id，不重用）。提醒保存在 `~/.local/state/notee/reminders.json`（`version`/`next_id`/`reminders`；每条含 `id`/`text`/`kind`（`once`/`daily`）/`time`/`date`（仅一次性，`YYYY-MM-DD`）/`created_ms`/`last_fired_minute`），读取时版本 `>1` 报错、损坏报明确错误；写文件加锁（锁整个读→通知→回写周期）并原子写。`--json`：add 为 `ok`/`command`/`action:"add"`/`reminder`/`daemon`；list 为 `ok`/`command`/`action:"list"`/`daemon`/`reminders`；cancel 为 `ok`/`command`/`action:"cancel"`/`id`/`reminder`；错误沿用 `ok:false`/`command`/`error`。`reminder` 字段：`id`/`text`/`kind`/`time`/`date`/`schedule`/`created_ms`/`last_fired_minute`；`daemon` 字段：`running`/`heartbeat_ms`（提醒心跳在 `~/.local/state/notee/remind-daemon.json`，120 秒内且不在未来为运行中；daemon 只在成功读到提醒文件后才刷新这个心跳，提醒文件损坏时不会假装在正常投递）。人类输出顶部显示提醒服务状态，每条显示 `#编号 计划 内容`（每天提醒有上次时间时附加 `· 上次 <时间>`）；添加时若提醒服务没在运行会往 stderr 提示。
- `lsp`：在 stdin/stdout 上运行语言服务器（JSON-RPC 2.0，LSP 3.17 子集），详见 §7.13（另见 §7.14 的 `@py` Python LSP 代理：`NOTEE_PY_LSP` 可覆盖或禁用 Python 服务器）；通常由 nvim 插件自动启动，无需手工运行。库根取 `--root`/`NOTEE_ROOT`，其次 `initialize` 的 `workspaceFolders`/`rootUri`/`rootPath`，再其次从打开的文件向上找 `.notee`。

## 6. 安全模型

- v0.1 明确采用**受信任代码**模型：笔记里的 Python 以当前用户权限运行，和 Makefile/npm scripts 同级。cwd、环境变量、`@output` 相对路径限制都只是**便利与防误操作**，不是安全隔离；不要用它运行不受信任的笔记。
- 超时是可靠性保护，不是安全边界。
- 不做半吊子的“写文件/联网需确认”（容易绕过、给人假安全感）。
- 将来如果加沙箱或权限系统，会使用真实的 OS 机制（Linux 上如 bwrap/Landlock/seccomp）并单独设计声明与确认流程。
- 2026-12-28 补：手动运行是显式触发；但启用 `notee daemon` 就等于把已登记工作区里带 `@trigger`（且所有 `@input` 都有默认值）的笔记交给它定时自动执行，网络/文件/子进程都不受限。因此只应登记完全信任的目录（`notee workspace add`、`notee tui --root DIR`、TUI 工作区选择页 `a` 与 `quick` 收纳都会自动登记）；别人发来的、下载的、同步盘里来源不明的笔记不要放进已登记库。目前没有按工作区/按笔记的信任标记或武装机制，需要时再单独设计。

## 7. 编辑器与 UI 计划

已确认方向：

- **编辑和双链交互放在 nvim 插件里（v0.2）**；TUI 不自研编辑器，只负责浏览与随手记。
- nvim 插件负责：`:ce` 编译并运行、检查、查看/清除输出；双链 `[[...]]` 高亮、`Enter`/`gd` 跳转、`Ctrl+O` 返回、反向链接与未解析链接新建。具体实现见 §7.1。
- **TUI（v0.3，ratatui + crossterm）**：合集总览（顶部横排合集 tab，当前合集粗下划线、其他细下划线；下方笔记卡片显示标题和预览）；只读阅读器（Markdown/Python 语法高亮）；随手记（当前终端内用你的 nvim 写草稿，退出编辑器后在同一终端弹合集选择；可新建合集；`Esc` 可跳过，草稿不丢）；支持“未收纳/Inbox”。
- **TUI 实现（v0.3，2026-12-23 已实现）**：见 §7.2。
- **索引（v0.2/v0.3）**：v0.2 先用 Lua 内存索引；v0.3 起 Rust 核心 `Vault::load` 带 `.state/vault-index.json` 落盘解析缓存；2026-12-24 起 nvim 也改为消费 `notee links --json`（5 秒内存缓存、写盘/改名/删除失效，当前 buffer 用 `--stdin-note` overlay），Lua 侧不再维护第二套索引/解析器（见 §7.5）。SQLite 仍作为可丢弃缓存后置。
- **触发器（v0.4）**：`notee daemon` 常驻调度（普通前台进程，不依赖特定 init/桌面环境；systemd user service 只是仓库提供的可选模板）；不生成 systemd timer；解析 `@trigger` 的既有三种形式；调度运行与手动运行共用执行链路与状态文件。
- **不做独立模板系统**：模板需求直接用「模板合集 + 普通笔记」实现——建一个放模板笔记的合集，用 `@property`/`tag`/`@query` 组织；新建时复制一篇再改 `collection` 即可，属性、标签、搜索、双链全部照常复用；需要动态填充时用 `@query` + `@py` 从模板笔记生成，不另造槽位/占位符语法，也不撑大解析器。
- **AI 接口**：v0.1 已有 `--json` 与退出码；AI 会话 JSON 协议等有需要时再做。AI 只生成/修改文件，执行权留给用户。

### 7.1 nvim 插件（v0.2 基础版，2026-12-22 已实现）

- 源码：`nvim/lua/notee/{init,integration,markdown,run,search,syntax,ui}.lua`、`nvim/lua/notee/adapters/{blink,marksman,render_markdown}.lua`、`nvim/lua/notee/complete/{init,blink,context,items}.lua`、`nvim/lua/notee/links/{index,actions,marksman}.lua`、`nvim/lua/notee/syntax/{scan,paint}.lua`；测试：`nvim/tests/{headless,run_headless,complete_headless,lsp_headless,syntax_headless}.lua`。
- 库根：最近的含 `.notee` 标记的祖先目录；主库 `~/notes` 已创建 `.notee`。
- 命令：全局 `NoteeRun` / `NoteeCheck` / `NoteeClear`（另有 `NoteeBacklinks` / `NoteeLinks` / `NoteeSearch`）；在 note buffer 内用 buffer-local `cnoreabbrev <buffer> <expr>` 把 `ce` / `ck` / `co` / `links` / `ns` 映射到对应命令（整词匹配，允许后面带参数，不影响非 note buffer 或 `:ce[nter]` 等其他命令）。底层调用 `notee --json`。
- 输入：`:ce` 前会先 `:silent update`；通过 `notee inspect --json` 读取解析后的输入声明（Rust 解析器是唯一解析入口），缺必填 `@input` 时用 `vim.fn.input` 逐个询问；有默认值的输入不询问（由 CLI 补默认值）。
- 输出：底部可滚动 scratch 分屏（高度 `output_height`，默认 12）；header + stdout + stderr + 错误；失败时 traceback 中指向当前笔记的 `File "…", line N` 帧填入 quickfix（标题以 `NoteE:` 开头）；`q` / `<Esc>` 或 `:co` 关闭并清理本插件写入的 quickfix。header 按成功/失败用 `NoteeOutputOk`/`NoteeOutputErr`，`-- stderr --`/`-- quickfix ...` 等分段标签用 `NoteeHeading`，`notee: ...` 行用 `NoteeErr`，`(no output)` 用 `NoteeMeta`。
- 双链语法：`[[笔记名]]`、`[[笔记名|显示文本]]`、`[[笔记名#标题]]`、`[[#当前笔记标题]]`。
- 链接解析规则（已定稿，即方案 A）：**文件名（去 `.md`）优先，找不到再按标题（第一条正文行，跳过指令/围栏/代码块并去 `#`）匹配**；都大小写不敏感；同一层多个候选即 `ambiguous`，不静默取第一个。标题锚点匹配目标笔记的 `^#+` 标题；缺失锚点给警告。
- 索引：通过 `notee links --json` 由 Rust `LinkIndex` 构建；Lua 只缓存返回的 JSON（按库根 5 秒、内存），写盘/改名/删除时失效并刷新已加载的 note buffers。当前 buffer 有未保存修改时，refresh 会把 buffer 全文通过 `--stdin-note` 交给 Rust 做 overlay，再用返回的 links 渲染 extmark；非当前 buffer 的未保存修改仍按磁盘版本索引。
- 高亮：extmark 标出所有 `[[...]]`；已解析用 `NoteeLink`，未解析/歧义/缺标题用 `NoteeLinkBroken`；`InsertLeave` 和写盘后刷新。
- 语法高亮（NoteE 感知，2026-12-29）：`syntax.lua`（拆分后 `syntax/scan.lua` 扫描、`syntax/paint.lua` 绘制、`syntax.lua` 管生命周期）用与 Rust 解析器相同的结构规则扫描 buffer（指令仅第 0 列 `@` 且不看 fence/`@py` 块内部、`\@` 不算指令、fence 最多 3 个前导空格、`@py`/`@end` 第 0 列且 `@end` 允许行尾空白、未闭合 `@py` 吃到文件尾），`syntax.py_rows(buf)` 暴露 `@py` 正文行集合给渲染集成复用。指令行标 `@name`（`NoteeDirective`→`Keyword`）、双引号字符串（`NoteeString`→`String`）、数字（`NoteeNumber`→`Number`）；`@py` 块把代码交给 Python treesitter（`get_string_parser` + highlights 查询），按捕获顺序做去重区间覆盖（后来的捕获胜出，不依赖 extmark 相交优先级）后写 extmark，`hl_group` 用 `@capture.python` 的私有 `nocombine` 包装组（`synIDtrans` 解析当前配色后复制属性，`ColorScheme` 时刷新），从而覆盖 markdown_inline 误判带来的链接下划线/强调斜体/标题粗体。对被 markdown_inline conceal 的字符（`` ` `` `*` `_` `~` `[` `]` `(` `)` `\` `!` `<` `>` `&`）写 `conceal = false` extmark（优先级 148）还原字符及其 Python token 色；基础层 140、token 层 145 都低于诊断 150，不挡 LSP/NoteE 下划线和虚拟文本。`TextChanged`/`TextChangedI` 60ms 防抖，`InsertLeave`/`BufWritePost`/`BufReadPost` 立即刷新，`BufWipeout`/`BufDelete` 清定时器；没有 Python parser/query 时静默降级只标指令。render-markdown 渲染视图需把 `conceallevel` 设为 2（`conceallevel=3` 会忽略 `conceal = false` 还原）；`notee/adapters/render_markdown.lua` 隔离 render-markdown 私有模块 require，`notee/markdown.lua` 提供 render-markdown 的 `custom_handlers.markdown`（复用其内置 markdown 查询与渲染器，只跳过位于 `@py` 块内的 heading 节点，避免顶格 `# 注释` 被画成标题边框/背景带），在渲染插件 `opts` 里挂 `custom_handlers = require("notee.integration").markdown_handlers()`（旧的 `notee.markdown.custom_handlers()` 保留兼容）；未安装 render-markdown 或内部结构变化时返回空 marks 无副作用。
- 键位（normal，note buffer 内）：`<CR>` / `gd` 跳转（非链接时退回默认/LSP）；跳转前 `m'`，`<C-o>` 用原生 jumplist 返回；`n` 在未解析链接上新建 `<库根>/<链接名>.md`（内容 `# <链接名>`）并打开，否则退回默认 `n`；`<C-b>` 反向链接浮窗（来源 + 行号 + 上下文，`<CR>` 跳到来源行；侧栏/统计视图后续）。
- LazyVim 兼容：LazyVim 用 Snacks keymap 在 `LspAttach` 的 scheduled 回调里以 buffer-local 映射覆盖 `gd`；插件在 `LspAttach` 用两层 `vim.schedule` 排在它之后重挂自己的映射（`BufEnter` 时也会重挂），不再在 `CursorMoved` 轮询；`setup({ keymaps = false })` 可整体关闭插件键位。
- 反向链接：扫描库内所有笔记解析 `[[...]]`，显示指向当前笔记的来源（排除自链接；`ambiguous` 不参与）；按来源路径和行号排序。
- 双链补全（已实现，2026-12-22）：`complete/init.lua` 解析光标所在的未闭合 `[[...`：
  - 默认只补文件名（库内 `.md` 的 stem，排除当前笔记；重名时 `labelDetails.description` 标出所在目录）；接受时若行里还没有 `]]` 则自动补上并把光标留在 `]]` 前；已有 `#锚点` 时保留锚点。
  - 输入 `[[文件名#` 后只补该笔记的 Markdown 标题（`^#+` 标题文本去重），`[[#` 补当前笔记标题；替换整个旧锚点区间。
  - 接受标题补全时替换范围从 `[[` 之后开始，新文本为 `<目标>#<标题>`，顺手去掉 `#` 前后的空格（避免 marksman 因 `[[guide #标题]]` 误报）；`↑`/`↓` 只移动菜单高亮不写入正文（blink `auto_insert` / `ghost_text` 在链接上下文关闭），`Tab`/`C-y`/已选中时 `CR` 才接受。
  - 依赖 blink.cmp 显示菜单：`sources.providers.notee` 指向 `notee.complete.blink`；宿主配置在 markdown 中仅当 `notee.complete.active()` 时放行 blink，并把来源限制为 `{ "notee" }`。因 `nvim-autopairs` 自动补 `]` 会干扰 blink 的字符触发，`notee.complete` 自己在 `TextChangedI`/`CursorMovedI` 里拉菜单，并带“接受后直到下一个字符前不再弹回”的抑制标记。宿主 `autocmds.lua` 的 250ms 延迟弹出定时器在链接上下文里跳过。
  - 由于 blink 只在 `InsertEnter` 且启用时挂键位，markdown 默认不挂；`notee.complete.apply_keymaps` 在 note buffer 里挂插入模式 `Tab`/`S-Tab`/`C-n`/`C-p`/`C-y`/`CR`/`C-e`/`C-space`，菜单不在时退回默认键。
  - 补全消费 `notee links --json` 的 `notes`/`lookup`：文件名候选取 `notes`（排除当前笔记，重名用 `rel_path` 所在目录提示），标题候选取 `notes[].headings`（`[[#` 用当前 buffer 的缓存 overlay 索引；输入期间用 `cached_buffer_index` 避免每个字符起一次 CLI）。无落盘索引文件；换一个库只需在根目录放 `.notee`，首次使用自动扫描，无需手动“重建索引”。
  - marksman 误报过滤：`links.filter_marksman_diagnostics` 在 marksman 的 `textDocument/publishDiagnostics` handler 里过滤 `Link to non-existent ...`，仅当同一行有对应 NoteE 链接且解析成功（标题锚点也命中）时丢弃；真正坏链仍保留。这是兼容 shim：`setup({ marksman_filter = false })` 可关闭（完全不碰 LSP handler），过滤调用包在 `pcall` 里 fail-open，上游 diagnostics 结构变化不会打断 handler。`links.line_links` 提供按行解析结果。
  - 体验库：仓库自带 `playground/`（含 `.notee`、`welcome.md`、`guide.md`、`reference.md`、`code-demo.md`、`prompt-demo.md`、`随手记.md`），可作为安装包的一部分复制成独立库使用。
- `:links` / `:NoteeLinks` 链接统计浮窗：统计由 Rust `LinkIndex.stats` 计算（笔记/链接/已解析/坏链/多义/缺标题/孤儿，按 `@property collection` 分组）；Lua 只负责排版，坏链条目按 `<CR>` 跳到来源行。摘要数字、合集名、坏链/解析警告与提示行分别着色（`NoteeNumber`/`NoteeOk`/`NoteeErr`/`NoteeCollection`/`NoteeLinkBroken`/`NoteeWarning`/`NoteeHint`），选中行可见。
- `:NoteeSearch [--regex] [--collection NAME]... [--tag TAG]... [--property KEY=VALUE]... [--limit N] [QUERY...]`（2026-12-28）：在当前 buffer 所属笔记库内调用 `notee --root <库> --json search`（单库范围，与 TUI `/` 一致；参数与 `notee search` 对齐，未知选项和缺值本地报错，`--` 后可跟以 `-` 开头的词）；不带查询词时用 `vim.ui.input` 提示输入（取消/空输入不搜）。命中按「篇数 / 命中行数」排版为悬浮列表（`相对路径:行号  片段`，仅元数据命中显示 `相对路径  (匹配标题/文件名)`，长行按显示宽度截断，底部带解析警告与 `j/k 选择 · Enter 跳转 · q 关闭`），`j/k` 选择、`<CR>` 跳到命中行并关闭浮窗；同时把命中写入 quickfix（标题 `NoteE: search <查询>`，每条一个命中行，元数据命中落第 1 行；`:co` 会一并清掉）。搜索只读磁盘，不自动保存当前 buffer；浮窗/跳转辅助函数放在 `ui.lua` 与 `links.lua` 共用。`open_float` 接受普通字符串行或 `{ text, hl }` 分段行并用 `notee_float` extmark 着色，窗口把 `CursorLine` 映射为 `Visual` 使选中行可见；搜索行的路径/行号/命中词/元数据提示/警告/底部提示分别用 `NoteePath`/`NoteeLine`/`NoteeMatch`/`NoteeMeta`/`NoteeWarning`/`NoteeHint`（字面查询才在片段里高亮查询词，正则查询不猜匹配区间）。`:ns` 是它的 buffer-local 缩写（整词匹配、可带参数，如 `:ns 示例`、`:ns --regex 示例`）。
- 新建链接笔记：`n` 先弹 `vim.ui.select` 选合集（已有合集、新建合集、不归类）；选了合集时写 `@property collection="..."` 再写标题；文件仍平铺在库根。
- 反向链接：保持浮窗（不做侧栏）；浮窗内 `j/k` 选择引用、`<CR>` 跳到来源行，底部带提示行；序号/路径/行号/上下文中 `[[...]]` 与提示分别着色，选中行可见。
- 实时语法检查（LSP，2026-12-27）：`attach` 找到 `.notee` 库根后自动 `vim.lsp.start { name = "notee", cmd = { bin, "--root", root, "lsp" }, root_dir = root }`（在 `nvim_buf_call` 内调用以兼容旧版 nvim；同 root 复用客户端并在新 buffer 上 attach）；`setup({ lsp = false })` 关闭自动启动；`LspAttach` 后插件自己的 `gd`/`<CR>` 键位仍优先接管双链，其余走 nvim 默认（`K` hover 等）。服务端细节见 §7.13。
- 当前限制：反向链接是浮窗而非侧栏；非当前 buffer 的未保存修改不进入链接索引（按磁盘版本；当前 buffer 有 overlay）；标题锚点预览定位到标题行已做，侧栏滚动联动未做；`n` 新建文件平铺在库根；链接目标仅支持文件名/标题与标题锚点。

### 7.2 TUI 与随手记（v0.3，2026-12-23 已实现）

- 入口：`notee tui [--root DIR] [--cwd-file PATH]`；库根取 `--root` → `NOTEE_ROOT` → cwd 祖先含 `.notee`，命中时直接进库，否则打开工作区选择页（见 §7.6）。`--cwd-file` 在退出时若当前有打开的库则写入其根路径（供 shell 包装实现退出后留在工作区目录，见 §7.7）。`--json` 错误格式与其他命令一致。
- 布局：顶部合集 tab（按 `@property collection` 分组，并合并 TUI 显式创建的空合集，见 §7.11；末尾 `未收纳`；一行放不下时围绕当前合集滚动，左右隐藏的一侧用 `…` 标记，单个合集名超宽时截断，当前合集始终可见）；卡片列表（标题、标签、自定义属性 `key=value`、相对 mtime、正文预览）；底部状态行 + 帮助行。列表按 mtime 倒序，处理同名以路径排序。
- 列表键位：`←/→/h/l`（`Tab`/`Shift+Tab`）切换合集；`/` 全文搜索当前库（见 §7.17）；`t` 打开触发器浮层（列出全库 `@trigger`：状态、下次运行、标题、表达式，按下次运行时间升序；`j/k`/方向键选择，`g/G` 首尾，`Enter` 打开对应笔记的阅读器，`r` 刷新，`Esc`/`q` 关闭；浮层底部显示所选笔记相对路径与提示信息）；`j/k` 或方向键选择；`g/G` 首尾；`Enter` 只读阅读器；`e` 用外部编辑器编辑当前选中笔记（见 §7.12）；`n` 弹出标题输入框新建笔记（放当前合集 tab；在 `未收纳` tab 则不写 `@property`；复用 `note_file` 的文件名清洗、`-2` 重名唯一化与 `escape_property_value`；只写 `# 标题` 骨架，不自研编辑器）；`c` 弹出合集名输入框创建合集并切到该 tab（见 §7.11）；`w` 打开工作区选择页；`q` 退出。
- 阅读器（只读）：`j/k`、`PgUp/PgDn`（或 `u`/`d`）、`g/G` 滚动；按显示宽度自动换行（中文宽度用 unicode-width）；内容不足一屏时滚动键在状态行提示「整篇笔记已全部显示，无需滚动」，滚到边界时提示「已在顶部」/「已到底部」；`[[...]]` 高亮，状态栏显示链接数；`e`/`t`/`w` 可用，`q`/`Esc` 回列表。阅读器不提供链接跳转；2026-12-25 精简掉了阅读器内搜索，2026-12-28 起列表页恢复全文搜索（`/`，见 §7.17）；外部编辑于 2026-12-27 恢复（见 §7.12）。
- 语法高亮（阅读器）：扫描规则与 Rust 对齐（fence 最多 3 个前导空格、指令仅第 0 列 `@` 且不看 fence/`@py` 块内部、`\@` 不算指令、`@py`/`@end` 第 0 列且 `@end` 允许行尾空白、未闭合 `@py` 吃到文件尾）。Markdown：标题统一青色加粗（`#` 标记暗灰）、围栏代码块、行内代码（绿）、粗体/斜体/删除线、引用 `>` 青色 + 正文暗灰斜体、列表与任务标记；指令行 `@name` 洋红加粗、双引号字符串绿、裸数字黄、其余默认；`@py ... @end` 及 python 围栏代码块轻量词法高亮（关键字洋红加粗、`True/False/None` 与数字黄、常用内建/`self`/`cls`/PascalCase 类型（`^[A-Z].*[a-z]`）蓝、函数调用（标识符后可选空白+`(`）青、字符串绿含跨行三引号、注释暗灰斜体、其余默认，无额外依赖）。配色角色与 nvim 侧语义对齐；链接样式优先于其它高亮；逐字符换行保留 `line_rows`。
- Rust 核心链接模块：`notee_core::links` 提供 `parse_wikilink` / `parse_line_links` / `parse_links` / `headings` / `find_heading`，以及 `Vault::resolve_link`（方案 A）、`Vault::backlinks`；`notee_core::link_index` 提供面向编辑器的 `LinkIndex`（标题/合集/标题锚点/解析/反链/统计/lookup 与 overlay）；带解析、多义、本地标题、索引与 overlay 单元测试。
- 随手记（2026-12-25 起，见 §7.7）：`notee quick` 在当前终端里用用户正常 nvim 配置打开草稿（`nvim -c "luafile $NOTEE_QUICK_INIT" draft`；要求 stdin/stdout 是交互式终端，非 TTY 直接报错并提示由调用方的终端模拟器包一层）。编译内嵌的 `nvim/quick.lua` 只是叠加的自动保存（`InsertLeave`/`FocusLost`/`BufLeave`/`VimLeavePre` + 1 秒定时器兜底，`noautocmd write`、不写 swapfile）和提示。不带 `--root`/`NOTEE_ROOT` 时草稿在全局状态目录 `quick-draft.md`，退出 nvim 后同一 TUI 循环先选工作区（最近使用在前，默认选中 cwd 所在库，否则最近使用；`←`/`h` 可返回换库），再选合集（已有合集 + 新建合集内联输入 + 不归类）；带 `--root`/`NOTEE_ROOT` 时草稿在该库 `.state/quick-draft.md`，跳过工作区选择直接选合集。收纳后草稿成为所选库根新笔记（文件名取草稿正文标题，跳过指令/代码块并清洗唯一化；草稿已有 `@property collection=...` 时保留），清空草稿，并更新登记表的 `last_opened_ms`；`Esc` 跳过则草稿保留。环境变量 `NOTEE_NVIM` 可覆盖 nvim 可执行文件。
- 桌面/终端集成：NoteE 不依赖任何桌面环境、窗口管理器或特定终端模拟器，也不调用其接口或硬编码其可执行文件；`tui`/`quick` 只要求交互式终端（`quick` 需要 `nvim`）。`tui --cwd-file` 供 shell 包装实现退出后留在工作区目录（同 yazi）。快捷键、浮动窗口规则等由用户在自己的桌面环境/窗口管理器里配置，属于可选的个人集成，不是 NoteE 的运行前提。

### 7.3 定时触发 daemon 与执行历史（v0.4，2026-12-23 已实现）

- 核心模块 `notee_core::schedule`：`Cron` 五字段解析与匹配（位图；`*`、数字、范围、列表、步长；周字段 0/7 都表示周日；日与周同时受限时 Vixie“任一匹配”语义）、本地时间（Unix `localtime_r`，非 Unix 退化 UTC）、`next_run_ms`（最多向后找 9 年）、`trigger_display` / `trigger_matches`、`latest_match_minute_in`（窗口内最近匹配分钟，供补发）、内容指纹（FNV-1a）、`TriggerState`（`.state/triggers.json` 原子读写）。
- `notee_core::daemon`：`run_due(root, now_ms, &ScheduleOptions)` 是当前分钟的封装（`since = now - 60s`）；`run_due_since(root, since_ms, now_ms, &ScheduleOptions)` 用 `Vault::load` 的 `NoteRecord.triggers` / `required_inputs` 扫描库，对每个 trigger 取「严格晚于 `minute(since_ms)`、不晚于 `minute(now_ms)`、且不早于 `now_ms - 24h`」的窗口内最近一次匹配分钟（`latest_match_minute_in`），若状态里 `last_fired_minute == 匹配分钟` 或一次性 `at` 指纹相同则跳过（错过时刻之后才新建/修改的 `at` 也不补发，见 §7.9）；运行时在 `TriggerRun.late_minutes` 记录迟到分钟数，历史 `trigger` 字符串带 `（补发）`，状态记录匹配分钟（而非当前分钟），因此窗口重放/下一分钟不会重复触发，长时间停机每个 trigger 也只补一次。运行成功（含运行期错误/超时）后更新状态并在 tick 末尾原子保存；`list_triggers(root, now_ms)` 给出 `armed` / `fired` / `disabled` / `never`、下次运行时间与提示，并按下次运行时间升序排序（无下次运行时间的排在最后，保持库内顺序）。
- `notee_core::history`：`.state/history.jsonl`（追加与裁剪在 `.state/history.jsonl.lock` 文件锁内串行、跳过坏行、超过 `500 + 50` 条时裁剪到最近 500 条；stdout/stderr 每条 16 KiB 上限）；`run_note` 在写状态文件后追加历史，状态文件与历史都记录 `trigger`（手动为 `null`），历史写失败只在 stderr 告警、不影响运行结果与 trigger 状态；解析/输入等执行前错误不写状态也不写历史。
- CLI：`notee daemon`（隐藏测试钩子 `--once`）、`notee history [--limit N]`、`notee triggers`、`notee remind`、隐藏 `notee links`。daemon 连续模式启动即检查当前分钟，之后等待整分钟边界或工作线程完成事件，在分钟变化时检查；tick 跨过分钟边界时立即检查当前分钟，先投递 `notee remind` 提醒，并且对每个库按它自己上次评估到的分钟（`evaluated_ms`，无则只看当前分钟）作为 `since_ms` 调用 `run_due_since` 补发睡眠/停机期间错过的触发（见 §7.9、§7.10）；每个库的 tick 在独立线程执行（持有该库锁），主循环继续处理提醒和下一分钟，单个库的长任务不阻塞其他库（同一库上一轮未完成时本轮静默跳过，`since_ms` 保持不变以便完成后补发）；单篇笔记失败/IO 错误只记录日志不退出；`--json` 常驻输出 JSON Lines（`start`/`warning`/`workspaces`/`run`/`remind`/`error`），`daemon --once --json` 输出单个汇总对象（`--once` 只评估当前分钟的 `@trigger`，不投递 `remind`、不写任何心跳）。2026-12-25 起默认作用于所有已登记工作区，`daemon` 每分钟重读登记表；`--root`/`NOTEE_ROOT` 只盯单库（见 §7.7）。`--json`、`--once`、`--cwd-file`、`inspect`、`links` 已从 `--help` 隐藏，README 只展示面向人的命令。
- 语义：`at HH:MM` 一次性（同内容指纹只触发一次，改内容重新武装）；`every day HH:MM` 每天；cron 按本地时间；一篇笔记多个 trigger 同分钟到期时合并成一次运行；被调度笔记要求所有 `@input` 有默认值，否则 `triggers` 标 `disabled`、daemon 告警跳过；同一分钟去重持久化在 `.state/triggers.json`；损坏的状态文件按空状态处理并告警。
- 桌面通知：所有 `@trigger` 定时触发后 daemon 都调用 `notify-send --app-name=NoteE --icon=dialog-information <标题> <正文>`（`@notify` 指令已移除）。标题=笔记标题（空则用相对路径）；正文优先级：执行前错误或运行失败为 `运行失败：<error>`；成功时取 stdout 第一条非空行（去行首 `#` 与空白，截断 200 字符）；无 stdout 时取已写入的 `@output` 文件名（`已写入 <名>`）；再回退 `定时提醒 · <trigger>`。没有 `@py` 的提醒笔记在 `run_note`/`check_note` 里直接成功（不启动 Python）；`--once` 和 `--json` 模式同样发送；手动运行不通知（`notee run --notify` 显式发送测试通知）；补发时正文前加 `补发 · `；`notify-send`/通知服务缺失时 daemon 静默跳过（`remind` 则下一分钟重试并告警）。
- systemd（可选）：模板 `packaging/notee-daemon.service`（`Type=simple`、`Restart=on-failure`、`RestartSec=5`、`ExecStart=/path/to/notee daemon`，不带 `--root` 时盯所有已登记工作区；要固定单库可自行加 `--root DIR`）；把 `ExecStart` 改成你的 `notee` 路径后 `systemctl --user enable --now notee-daemon.service`，日志进 journald（`journalctl --user -u notee-daemon.service`）。不使用 systemd 的系统/桌面直接自己托管前台 `notee daemon` 即可。
- playground：`trigger-demo.md`（`cron="* * * * *"` + `@input who="world"`，输出带时间戳），`welcome.md` 用例 9 用真实 `notee daemon --root` 等下一分钟验证触发（不再教用户用 `--once`），并演示 `notee triggers` 的 daemon 心跳与 `notee run --notify`；`README.md` / `guide.md` / `reference.md` 同步。
- 不引入 SQLite：历史/触发器状态均为 JSON/JSONL 派生数据，当前数据量不需要缓存层。

### 7.4 可靠性与可维护性修补（2026-12-23）

- **执行输出捕获**：`run_python` 改用临时文件接收 stdout/stderr，删掉管道读线程与无限 `join`，修复 `@py` 启动继承输出句柄的后台进程时 `notee run` 卡死、`--timeout` 失效的问题；超时同时保留进程组 `SIGKILL` 与非 Unix 的直接 `child.kill()` 兜底。回归测试覆盖后台孙进程持输出场景。
- **Vault 解析缓存**：`.state/vault-index.json` 为可删除缓存，按 size + mtime_ns 校验（2026-12-28 起同时校验 ctime_ns，见 §7.15），仅重读变化文件；损坏/版本不符自动重建，写失败忽略。`@query`、TUI、`quick`、daemon 和 `triggers` 共用。
- **元数据解析单一入口**：新增 `notee inspect [--json] <note>`（`notee_core::inspect_note`），nvim `run.lua` 的必填 `@input` 检测改为消费 JSON；标题回退逻辑抽成 `note_title` 供 vault/执行历史/inspect 共用。
- **nvim 插件降耦合**：去掉 `CursorMoved` 键位轮询，LSP 键位冲突改为 `LspAttach` 后两层 scheduled 重挂；marksman 兼容层可关闭且 fail-open；无 blink.cmp 时不安装插入模式键位映射。
- **平台与依赖契约**：README/DESIGN 明确 Linux 为一等平台、非 Unix 只杀直接子进程、`python3`/Neovim 0.10+/blink.cmp/marksman 的依赖关系与降级行为。
- **后续可维护性方向**：nvim 改走 Rust `--json` 链接索引、固定 JSON 契约测试、一键检查脚本已在 §7.5 完成；剩余：若笔记库继续变大，再把 `.state/vault-index.json` 换成 SQLite 可丢弃缓存；如需 CI，可在 GitHub Actions 里直接调用 `scripts/check.sh`；高频多 buffer overlay 可评估常驻/批量接口。

### 7.5 链接索引统一、JSON 契约与一键检查（2026-12-24）

- **链接索引进 Rust**：新增 `notee_core::link_index::LinkIndex` 与 CLI `notee links [--json] [--stdin-note NOTE]`，从 `Vault` 统一产出 `notes`（path/rel_path/stem/title/collection/headings/preview/links/backlinks）、`lookup`（stems/titles）和 `stats`；`Vault::resolve_link` / `note` 改为哈希查询表（O(1) 候选查找），不再每次线性扫库。
- **编辑器 overlay**：`Vault::with_overlay` + `parse_note_lenient` 支持把当前 buffer 全文在内存中替换该笔记并构建索引；编辑中途的非法指令不会让笔记消失，overlay 不写盘也不污染 `.state/vault-index.json`。`--stdin-note` 接受绝对路径、相对 cwd 或相对库根路径，要求落在库根内。
- **nvim 薄前端**：`links.lua` 删除 Lua 侧的扫描、`title_from_lines`、`property_collection`、索引构建、方案 A resolve、反链与统计逻辑；改为消费 Rust JSON + 5 秒缓存 + 当前 buffer overlay，编辑/刷新时命中缓存不反复起进程；`complete/init.lua` 改为消费 `notes`/`lookup`/`headings`。创建笔记合集列表、反向链接、`:links` 统计、marksman 过滤都基于同一份 Rust 索引。
- **JSON 契约测试**：`crates/notee/tests/contract.rs` 固定 `links`（含 overlay/直接命令错误）、`inspect`、`run`/`check`（执行结果 vs 执行前错误两种 `error` 形状）、`history`/`triggers`/`daemon --once` 的完整键集合和基本类型，改动字段会导致测试失败。
- **一键检查**：新增 `scripts/check.sh`，串联 `cargo fmt --check`、`cargo clippy -D warnings`、`cargo test --workspace`、构建 debug 二进制与五套 nvim headless 测试；nvim 测试自动优先使用仓库 `target/debug/notee`。
- 实测参考（release）：`notee links --json` 在 2000 篇中文笔记库上约 90–125ms（debug 约 310ms），主库 12 篇约 2–3ms；nvim 只在缓存失效/写盘/编辑离开插入模式时重建，光标移动不触发子进程。

### 7.6 全局 TUI 工作区选择（2026-12-24）

- 起因：此前任何目录运行 `notee tui` 都要求 cwd 在含 `.notee` 的库里，否则报错；在库外必须记住路径、加 `--root` 或先 `cd`。
- 入口：`notee tui [--root DIR]` 的库根解析仍优先 `--root` → `NOTEE_ROOT` → cwd 祖先 `.notee`（命中即直接进库并自动登记）；三者都没有时不再报错，而是打开**工作区选择页**。`quick`/`daemon`/`history`/`triggers`/`links` 的全局作用域在 2026-12-25 已改造，见 §7.7。
- 登记表与状态：配置 `~/.config/notee/config.json`（`{"version":1,"workspaces":["/abs/path",...]}`；读取时去掉空项与重复项，兼容缺失/`0`/`1`，`version` 大于 1 报错拒绝，保存总是写回 `1`）；状态 `~/.local/state/notee/state.json`（`{"version":1,"vaults":[{"path","last_opened_ms","notes","collections","last_collection"}]}`；同一 version 规则；`last_collection` 为 `null` 表示尚无偏好，`""` 表示 `未收纳` 标签页）。两者遵循 `XDG_CONFIG_HOME`/`XDG_STATE_HOME`（相对路径按 XDG 规范忽略并回退 `~/.config` / `~/.local/state`），目录自动创建。保存时先对锁文件 `flock`，重新读盘并把本进程新增/删除/触碰的状态与磁盘上的外部改动合并，再用同目录临时文件 + rename 原子写回，避免 TUI 长时间运行时覆盖外部 `workspace add`/状态更新。
- 首次启动与扫描（2026-12-25 更新）：原始实现是在 `config.json` 不存在时浅扫 `$HOME` 发现 `.notee` 库；现已移除首次 home 扫描，登记改为显式：`notee workspace add DIR`、`notee tui --root DIR`、TUI 选择页按 `a` 新建/添加、TUI 里打开库或 `quick` 收纳进库时自动登记。打开库时更新 `last_opened_ms`、笔记数、合集数与标签页，退出或按 `w` 时更新 `last_collection`。配置的路径已不存在时列表标红提示且不可打开。（2026-12-25 精简：移除了选择页的筛选、移除、重扫；收窄的 `a` 只负责新建/添加。）
- 选择页：最近打开在前，每项显示 `~` 缩写路径、`N 篇 · M 合集`、上次打开时间与上次合集；`j/k`/方向键选择，`g/G` 首尾，`Enter` 打开并恢复上次合集（`未收纳`也恢复）；`a` 弹出路径输入框（支持 `~`、相对路径；目录不存在递归创建，缺 `.notee` 自动补标记），确认后登记并直接打开，失败时输入框保留并显示错误；`Esc` 取消输入；`q` 退出；从库内进入时 `Esc`/`q` 返回当前库。
- 库内切换（列表与阅读器均可用）：`w` 打开工作区选择页（当前库与阅读器状态保留，`Esc` 返回原状态），选择别的库就地换库并恢复其上次合集（选当前库则直接返回）；`t` 打开触发器浮层（全库 `@trigger` 列表与状态、下次运行、标题、表达式，`Enter` 打开对应笔记，`r` 重读磁盘刷新，`Esc`/`q` 关闭；如果列表还没加载到新出现的笔记，打开前会重新加载库）；`h/l`/`Tab`/`←/→` 等原键位保留。（2026-12-25 精简：移除了合集跳转浮层。）
- 可测试性：`workspace` 模块把注册/状态读写和计数拆成 `Registry` 方法/纯函数，单元测试用临时目录注入配置/状态路径；`Session` 级测试验证打开库、`w`/返回、退出持久化上次合集与重载恢复；tmux 手动验证启动页、换库与恢复。

### 7.7 全局工作区作用域与命令（2026-12-25）

- 起因：在库外运行 `notee triggers` 报 `not inside a NoteE vault`；工作区应只是作用范围，不应成为命令能否运行的门槛，也不应把 `triggers`/`history` 这类全局工具锁在单个库里。
- 作用域解析（`workspace::resolve_scope`）：`--root DIR`（或 `NOTEE_ROOT`）→ 单库；否则 → 所有已登记有效工作区；**与 cwd 无关**（在库内运行 `triggers`/`history`/`links` 也默认全部）。登记表为空时不报错：stderr/JSON `warnings` 提示用 `notee workspace add`，退出码 0。失效路径跳过并告警。（2026-12-27 移除了 `--last`：只保留「全库 / `--root` 单库」两种范围。）
- 输出兼容：单库范围保持原有 JSON/人类输出形状；多库范围人类输出按工作区分组或给路径前缀；JSON 顶层给 `roots`，`triggers`/`history` 每条带 `root`，`daemon --once` 的 `fired` 每条带 `root`，`links` 改为 `roots` + `workspaces`（每项一个 `LinkIndex`）+ `warnings`。`history` 合并各库后按 `started_at_ms` 排序再取最近 `limit` 条；`triggers` 合并后按下次运行时间排序再按库分组显示。
- 工作区管理：`notee workspace` 按最近使用顺序每行打印路径；`notee workspace add DIR` 规范化路径、缺 `.notee` 自动创建并登记；`notee workspace remove DIR` 只移出登记表与状态（不删文件）。`--json` 列表返回 `ok`/`command`/`workspaces`（`WorkspaceEntry` 字段），add/remove 返回 `action`/`path`/`added`/`created_marker`。
- daemon：无 `--root` 时每分钟重读登记表（工作区集合变化时人类打印提示 / JSON Lines 发 `workspaces` 事件），逐个库调用 `run_due`（2026-12-28 起连续 daemon 的每个库 tick 在独立线程并发执行，见 §7.18）；新登记库下一分钟自动纳入，失效库跳过并告警；`--root`/`NOTEE_ROOT` 固定单库不重读。各库仍使用各自 `.state/triggers.json` 与 `.state/history.jsonl`。systemd 模板改为不带 `--root`。
- quick：显式 `--root`/`NOTEE_ROOT` 时保持单库流程（草稿在该库 `.state/quick-draft.md`，退出 nvim 后只选合集）；否则草稿放全局状态目录 `quick-draft.md`，退出 nvim 后在同一个 TUI 循环里先选工作区（最近使用在前，默认选中 cwd 所在库/最近使用；`←`/`h` 返回换库）→ 再选合集；收纳成功后 `Registry::mark_used` 更新 `last_opened_ms` 与计数并保存，跳过/失败保留草稿。
- TUI：新增 `--cwd-file PATH`，退出时若当前有打开的库则写入其根路径；配合 shell 包装（fish function 或桌面快捷方式包装脚本）实现和 yazi `--cwd-file` 一样的“退出后 shell 留在所选工作区目录”。选择页移除首次 home 扫描与 `config_existed`，空登记表提示按 `a` 新建/添加工作区。TUI 仍不做 home 扫描/筛选/移除或自研编辑器；列表 `n` 只创建标题骨架。（2026-12-27 恢复了列表/阅读器的 `e` 外部编辑，见 §7.12。）
- 精简：删除内部命令 `pick-draft`（`quick` 现在在同一进程内直接完成工作区+合集选择）。
- 测试：workspace 单元测试改为 `mark_used`/`remove_workspace`/排序；CLI 全局测试覆盖默认全部、`--root`、库内 cwd 仍默认全部、history/links/daemon 多库聚合、`workspace` 列表/增删与空登记表；契约测试新增多库 JSON 形状（`triggers`/`history`/`links`/`daemon --once`/`workspace`）；quick 单测覆盖工作区→合集流程与跳过保留草稿；TUI `cwd-file` 单测；tmux 手动验证 `tui --cwd-file` 与全局 `quick` 流程。

### 7.8 解析与工作区修复（2026-12-25）

- **解析失败不再静默消失**：`Vault::load` 收集读/解析失败文件并通过 `Vault::warnings()` 暴露；`LinkIndex` 新增 `warnings` 字段（单库 `links --json` 顶层与多库 `workspaces[]` 都带，人类输出打到 stderr）；`list_triggers`/`run_due` 把 vault warnings 并入既有 `warnings`（`triggers`/`daemon` 的 JSON 与人类输出都会显示）；TUI 列表/阅读器状态栏与触发器浮层显示解析警告。旧 `@notify` 笔记仍按严格解析跳过，但不再无声失效。nvim `links.refresh` 在笔记不在索引时先清空 extmark 命名空间，避免旧高亮残留。
- **TUI 退出合并登记表**：`Registry::save` 改为锁文件 + 重读磁盘 + 合并本地改动（`local_added`/`local_removed`/`touched_state`）再原子写入 config 与 state；config/state 恢复 `version` 字段校验（缺失/0/1 接受，>1 拒绝，写 1）。
- **代码块内不再误判链接/标题**：新增 `markdown` 共享扫描器（围栏 ```/~~~ 遵循最多 3 空格缩进与关闭长度规则，`@py...@end`、4 空格/Tab 缩进代码块），`parse_links`/`headings`/`find_heading`/`LinkIndex::preview_lines` 与 parser 的围栏识别共用；nvim 补全/统计/overlay 测试同步覆盖。
- **极端 `--timeout` 不再 panic**：CLI 用 `Duration::try_from_secs_f64` + `Instant::checked_add` 校验并返回 `invalid` 错误；`exec::run_python` 在 spawn 前用 `Instant::checked_add`，失败同样返回 `Invalid`。
- 回归测试：core 覆盖 vault warnings、triggers/daemon warnings、代码块链接/标题/backlinks、极端 timeout；CLI 覆盖警告输出、version 校验/写回、`1e19`/`1e300`；TUI 覆盖状态栏警告与会话退出合并外部登记表；workspace 覆盖合并/删除/version；nvim headless 覆盖代码块标题补全、围栏/`@py` 统计过滤与 stale extmark 清理。
- 复核补强：`Registry::save` 成功后消费本地改动标记，state 按最终 config 裁剪，外部 `workspace remove` 不会被后续保存（如 TUI 退出）复活；`markdown::content_lines` 公开并支持首行 BOM 剥离、缩进代码块仅在起始/空行/块边界/续行生效（列表与段落续行保留链接）；parser 标题与 TUI 预览统一走该扫描器（含 4 反引号围栏）；nvim `:NoteeLinks` 浮窗展示 vault 解析警告；`workspace add` 先校验 registry version 再创建 `.notee`。

### 7.9 命令分层与触发器可靠性（2026-12-27）

- 起因：`notee daemon --root ~/notes --once` 只能检查「当前这一分钟」，想验证 17:00 的闹钟就得卡点跑，而且真到期时会真的执行、发通知、消耗一次性状态；`--help` 里混着一堆只有 nvim 插件/测试才用的接口，看不出哪些是给人日常用的。
- 命令分层：面向人的命令放在前面（`quick`/`tui`/`run`/`check`/`triggers`/`history`/`workspace`/`daemon`）；`inspect`、`links`、`--json`、`--stdin-note`、`tui --cwd-file`、`daemon --once` 都从 `--help` 隐藏，保留兼容供 nvim 插件、测试与 fish 包装使用（README 只列内部接口，不再当主流程）。移除 `--last`（统一为默认全部库 / `--root` 单库）。不带子命令运行 `notee` 等同 `notee tui`（`--json` 无子命令报错；非交互终端报明确错误）。
- 提前检查闹钟：`notee triggers` 人类输出顶部显示 daemon 状态（运行中/心跳多久前/是否监听当前库/未运行会警告「@trigger 不会自动触发」），每条 trigger 按自己的表达式匹配历史后追加「上次 时间 状态（补发）/（手动）」；`--json` 顶层加 `daemon` 对象（`alive`/`heartbeat_ms`/`roots`/`watching`）。心跳按库写到 `<vault>/.state/daemon.json`（`version`/`pid`/`heartbeat_ms`/`evaluated_ms`，原子写）：`heartbeat_ms` 在 tick 开始与结束刷新用于判活（120 秒内），`evaluated_ms` 只在 `run_due_since` 成功后写成该 tick 的开始时间，重启补发只从它之后开始——因此崩溃/被杀在评估中途不会把没评估完的分钟误标成已完成；加载与 tick 时若 `evaluated_ms > now`（时钟回拨/坏文件）忽略该值并回退到只看当前分钟。不同库的心跳互不覆盖；每个库 tick 前非阻塞抢 `<vault>/.state/daemon.lock`（flock），抢不到就跳过该库并告警，心跳只在持锁后写（只有实际评估的 daemon 更新 `heartbeat_ms`/`evaluated_ms`），所以 `daemon --root A`、全局 daemon 与 `daemon --once` 同时跑也不会对同一个库重复执行（见 §7.15）。未来时间戳心跳不算存活（提示检查系统时钟）。`notee run <note> --notify` 走和 @trigger 完全相同的 `notify-send` 链路发测试通知（解析/缺输入/找不到笔记/`--input` 格式错误也发 `运行失败：…`），元数据在运行前用宽松解析取得；不消耗 trigger 状态、不写状态文件、历史 `trigger` 仍是 `null`；`notify-send` 不可用/返回非零时 stderr 警告。
- 错过补发：`notee_core::daemon::run_due_since(root, since_ms, now_ms, opts)` 回看最多 24 小时（`CATCHUP_WINDOW_MS`），对每个 trigger 取「严格晚于 `minute(since_ms)` 且不晚于 `minute(now_ms)`」窗口内最近一次匹配分钟；`last_fired_minute == 匹配分钟` 或一次性指纹相同则跳过（用相等比较，状态里残留未来分钟时不会被永久压制）；错过时刻之后才新建/修改的一次性 `at`（`matched_minute < minute` 且 `mtime_ms` 晚于匹配分钟起点）不立即补跑，按 `next_run_ms` 等下一次（当前分钟内新建/修改的 `at` 仍按准点处理）。每个 trigger 每次只补一次（不按漏掉的分钟连续刷屏），状态记录匹配分钟，`TriggerRun.late_minutes` 标迟到分钟数（并进入 daemon 的 `fired` JSON）；历史触发表达式只在迟到的那个表达式后加 `（补发）`，通知正文前缀 `补发 · `，daemon 人类输出显示 `补发 N 分钟`；`triggers` 拆分合并标签后按 token 判断是否补发。daemon 连续模式按各库上次完整评估的 `evaluated_ms` 作为 `since_ms`（无心跳/未来值则只看当前分钟），睡眠唤醒与进程重启都能补上错过的最近一次。
- 测试：core 覆盖窗口内补发/只补一次/长时间停机不刷屏/24h 外忽略、不重复评估上一分钟、`at` 新建晚于错过时刻不补发/旧笔记补一次、状态未来分钟不压制、多次错过只取最近一个过去分钟；CLI 覆盖 `--help` 不再泄露内部接口、无子命令提示交互终端、`triggers` 心跳（无/新鲜/部分监听/全监听/过期/未来/损坏）与按 trigger 分别匹配上次结果/合并补发标签/手动回退、`run --notify` 参数/笔记错误/缺文件/`--input` 格式错误/自删笔记元数据/不写 trigger 状态、真实 `notee daemon` 子进程忽略未来 `evaluated_ms` 跑当前分钟与读取旧 `evaluated_ms` 后补发并刷新心跳/evaluated_ms；2026-12-28 起补两进程并发 `daemon --once` 只执行一次（第二个跳过并告警、锁释放后可再取）与历史写失败仍记录 trigger 已触发。

### 7.10 一行提醒 remind（2026-12-27）

- 起因：用户只想设个闹钟，却被 `@trigger` 的工作流绕晕（要进库、建笔记、写指令、再退出）。提醒这一场景不该要求用户碰笔记库。
- 命令：新增顶层 `remind`（`--help` 可见，排在 `quick` 后面）。`notee remind 17:00 去看电路实验` 一行设一次性提醒（今天已过点则自动算明天）；`notee remind tomorrow 09:30 交作业`（或 `明天`）；`notee remind daily 08:00 吃药`（或 `每天`/`每日`）；`notee remind` 列出提醒（`#编号 计划 内容`）；`notee remind cancel 3` 取消（也认 `rm`/`取消`、`#3`）。时间用 24 小时制 `HH:MM`（`8:00` 也接受），内容是剩余位置参数以空格拼接。
- 存储：独立全局文件 `~/.local/state/notee/reminders.json`（`version: 1`、`next_id`、`reminders[]`：`id`/`text`/`kind`/`time`/`date`/`created_ms`/`last_fired_minute`）；不依赖工作区/笔记库，`--root` 对它无效。编号是稳定 id，取消后不重用。写入复用 workspace 的 flock + 原子写助手。
- 调度语义（`notee_core::remind`）：用系统本地时区 `mktime` 把本地日期+`HH:MM` 转成时间戳；相邻本地日期用「本地中午 + `mktime`」计算（`shift_local_date`，避免 23h/25h 的 DST 日导致 `±24h` 落错天），解析出的时间戳再用 `local_time` 校验日期（`local_datetime_ms`，DST 缺失时刻允许 `mktime` 在同一本地日内归一化，拒绝跳到别的日期）。默认形式用 `next_run_ms` 解析出具体日期；`明天`/`tomorrow` 强制取 `shift_local_date(+1)` 的下一个本地日并用 `local_datetime_ms` 解析（不会因为 DST 重复小时退回今天或跳到后天）。到点条件为 `now_minute >= 预约分钟`，迟到也补发一次，触发后从列表移除。每天提醒以 `created_minute` 为下界、取当前时刻之前最近的一次匹配分钟（今天还没到点则用 `shift_local_date(-1)` 看昨天，并防御性保证候选不晚于当前分钟），`last_fired_minute >= 匹配分钟` 去重；错过只补最近一次并保留，`notee remind` 显示上次触发时间。`notify::notify_reminder` 走现有 `notify-send --app-name=NoteE --icon=dialog-information --`（`--` 防止提醒内容以 `-` 开头被当成选项），标题=提醒内容，正文 `定时提醒 · <计划>`（补发时前缀 `补发 · `；计划文案相对今天显示 `今天/明天/昨天 HH:MM` 或 `每天 HH:MM`，同样用 `shift_local_date` 计算今天/明天/昨天）。
- daemon 集成：连续模式每个 tick 开头调用 `remind::daemon_tick`（全局锁内：读提醒 → 写 `remind-daemon.json` 心跳 → 逐条 `notify-send`；只有发送成功的提醒才 `mark_fired`/移除，全部成功后保存）。`notify-send` 失败（不可用或返回非零）时不消费提醒、告警「下一分钟重试」，下一 tick 继续尝试；发送成功但保存状态失败时告警（下分钟可能重复一次，at-least-once）。多个 daemon 并发 tick 时用提醒文件锁串行，不会重复投递；提醒不写笔记历史，也不进入 `.state/`。`daemon --once`（隐藏测试钩子）保持只评估当前分钟 `@trigger`，不碰提醒；即使没有登记任何工作区或工作区登记表损坏（全局模式启动时容忍登记表读取失败并告警，单库 `--root` 仍报错），常驻 daemon 也会继续投递提醒。人类输出 `YYYY-MM-DD HH:MM:SS  remind #id 内容 [计划 · 补发 N 分钟]`（发送失败追加 `→ 通知失败，稍后重试`）；`--json` 事件 `event:"remind"` 带 `id`/`text`/`kind`/`schedule`/`scheduled_ms`/`late_minutes`/`notified`（失败时 `notified:false`）。`notee remind` 会把 `--json` 当普通全局选项（放在参数前后都能识别），提醒内容若要以 `-` 开头可用 `--` 分隔。
- 已知限制：一次性提醒只存本地日期 + `HH:MM`（不存具体 occurrence）；在 DST 秋季回拨的重复小时（例如 01:30 出现两次）里，用无前缀形式在该小时第二次经过时新建的 `01:30` 提醒会按第一次 01:30 计算而立即到期一次（仅影响有 DST 的时区；本机 Asia/Shanghai 无此问题）。
- 文档/测试：README 新增「一行提醒（remind）」章节与 CLI/JSON 说明，DESIGN §5/§7.10，playground `guide.md`/`reference.md` 同步；core 单测覆盖时间解析、今天/明天/每天解析、相对计划文案、本地日期跨月/跨年、每天只触发一次/补最近一次、创建时刻去重、一次性迟到/移除、编号不重用；CLI 测试覆盖无库环境下 add/list/cancel、编号稳定、错误输入、`--json` 后置、提醒文件损坏、心跳新鲜/过期/未来/损坏、真实 daemon 在无工作区下投递一次性与每天提醒（假 `notify-send`、补发文案、每天不重复、JSON 事件）、通知失败保留提醒并在恢复后重试成功（同时覆盖工作区登记表损坏时 daemon 仍投递提醒）；契约测试固定 `remind --json` 形状。

### 7.11 TUI 创建合集（2026-12-27）

- 起因：合集此前完全由笔记的 `@property collection` 派生，没有“空合集”的概念；TUI 只有 `n` 新建笔记，没法起一个新合集，只能先在别处（`quick`/nvim）建带合集的笔记或手写 `@property`。
- 数据：库根新增显式合集清单 `.notee-collections.json`（`{"version":1,"collections":["…"]}`，原子写）。缺文件视为空；读取时 trim、去重并过滤空项、保留名 `未收纳` 与控制字符；JSON 损坏或 `version > 1` 返回错误，不静默覆盖原文件。合集集合 = 笔记里的 `@property collection` ∪ 显式清单；有笔记的合集仍以笔记为准，显式清单只负责让空合集存在（也保留删掉最后一篇笔记后的合集名）。隐藏文件不参与 `Vault` 扫描与 `@query`。`notee_core::collections` 提供 `collections_path`、`normalize_collection_name`、`load_declared_collections`、`save_declared_collections`、`add_declared_collection` 与 `COLLECTIONS_FILE`/`INBOX_COLLECTION_NAME`；`add_declared_collection`/`save_declared_collections` 通过 `<库>/.state/collections.lock`（flock）串行化读改写，多个 TUI/quick 同时新建合集不会互相覆盖（见 §7.18）。
- TUI 列表按 `c` 弹出合集名输入框（`Enter` 创建、`Esc` 取消）。新建时可输入的名字 trim 后不能为空、不能是 `未收纳`、不能含换行/控制字符、最多 60 个字符（已有笔记派生/清单中的超长名字仍允许通过 `c` 切换）；同名合集已存在时（无论是笔记派生还是显式清单）直接切换并提示「合集已存在，已切换到：…」，不写清单文件；只有新建合集才写入清单、重建 tabs 并切到该合集，状态栏提示「已创建合集：X（按 n 新建笔记）」。空合集的列表提示「这个合集里还没有笔记（按 n 新建）」，在里面按 `n` 新建的笔记照常写入 `@property collection="X"`。空合集在退出重开 TUI 后仍在，上次停留的合集通过登记表 `last_collection` 恢复。每次 `rebuild_tabs`（启动、新建笔记、打开触发器笔记等）会重新读取清单以吸收外部改动；清单损坏时状态栏/阅读器显示「合集清单读取失败：…」（与笔记解析警告合并显示），此时按 `c` 创建新合集会在弹窗内报错并保留输入、不覆盖原文件（切到已有笔记派生合集不受影响）。
- 其它读取方：`quick` 的 `existing_collections` 合并显式清单，所以 quick 收纳时也能选到 TUI 创建的空合集；`workspace::vault_meta`（`notee workspace`/选择页的合集计数）同样合并显式清单（清单损坏时降级为只算笔记合集）。nvim 插件与 `notee links` 统计仍只按笔记统计合集（不显示空合集，不改变既有契约）。
- 相关修复：parser 的 `unquote` 之前没有按 §2 约定把 `\"` 还原成 `"`（会保留反斜杠），带引号的合集名经 `escape_property_value` 写入笔记后再解析会变成不同的名字、多出一个合集 tab；现已还原 `\"`，并加 core 测试 `parser_unescapes_quoted_values` 与 TUI 往返测试。
- 测试：core `collections` 单测（缺文件、规范化/幂等、拒绝空名/保留名/控制字符/超长名、损坏或未来版本报错且不覆盖、加载时清理空项/重复项/保留名/控制字符/超长项、损坏错误带文件名与原因）；TUI 单测（`c` 创建空合集并切 tab、写清单、重开仍在、空合集内 `n` 新建带 `@property`、同名切换且不写清单、外部改动重建 tabs 可见、空/保留名弹窗报错、损坏清单状态栏与弹窗错误、会话退出/重开恢复空合集 tab、带引号/反斜杠合集名往返）；quick 合集选择包含显式空合集并能实际收纳进去；workspace `vault_meta` 合并显式清单计数；tmux 实机验证创建空合集→里面新建笔记→退出重开仍在、损坏清单与目录只读时的错误保留输入且不覆盖文件、带引号名字不分裂合集。
- 已知限制：显式清单的读-改-写没有文件锁（`load → push → save`），单用户桌面顺序操作没问题；两个进程恰好同时创建不同合集时可能丢失其中一个名字（文件不会损坏）。TUI 只在重建 tabs 时重读清单，空闲期间外部改动要重启或触发一次重建才显示。合集名上限按字符数（60）而非终端显示宽度计；tab 栏本身不截断/滚动（既有行为），很长的合集名会把后面的 tab 挤出屏幕。

### 7.12 TUI 恢复 `e` 编辑当前笔记（2026-12-27）

- 起因：2026-12-25 精简删除了 TUI 的外部编辑后，TUI 只能看不能改；写/改待办等笔记得退出 TUI 再开 nvim，用户反馈「不能编辑」，确认把编辑加回来。
- 行为：卡片列表按 `e` 打开当前选中笔记，阅读器按 `e` 打开正在阅读的笔记（空合集没有可选笔记时无动作）；与 `w`/`t` 一样用 `ui_plain` 只匹配无修饰键的 `e`（Ctrl-E 不触发）。编辑器按 `$VISUAL` → `$EDITOR` → `nvim` 选择（忽略空白值），经 `sh -c 'exec $NOTEE_EDITOR "$1"'` 启动，支持编辑器值带参数；期间临时离开 alternate screen 与 raw mode。编辑器运行期间 TUI 进程临时忽略 SIGINT（捕获处理器在 exec 后自动恢复默认，Ctrl-C 仍作用于编辑器，不会连 TUI 一起杀掉）；编辑器退出后恢复终端（`Terminal::resize` 到当前尺寸来清屏并重置 back buffer，避免 `Terminal::clear` 的 DSR 光标查询在没有应答的终端上卡 2 秒并误报失败），再 drain 输入缓冲，丢弃编辑器运行期间排队的按键，避免返回 TUI 后误触 `q`/`j` 等。恢复终端失败按终端错误结束 TUI；编辑器自身退出非零或启动失败只提示「编辑器失败：…」，TUI 继续可用。
- 刷新：编辑器成功退出后重新 `Vault::load`（刷新解析警告与显式合集清单），`rebuild_tabs` + `refresh_visible` 尽量保持当前合集与选中笔记；阅读器保持打开、内容重新读盘并保留滚动位置。若被编辑的笔记已不在库里：在阅读器里删掉时关闭阅读器回列表并提示「笔记已被删除，已返回列表」，在列表里删掉时提示「笔记已被删除，已从列表移除」；文件仍在但解析失败（被 Vault 跳过）时，阅读器关闭、状态栏直接显示该笔记的解析警告（含文件名/行号，无警告文案时回退「笔记解析失败，已跳过」）。成功后状态栏提示「已重新加载」，解析警告保留在默认状态行（移动/清空状态后显示）。
- 实现：`ui::run_terminal` 按键回调改为返回 `TerminalAction::{Continue, Quit, Edit(PathBuf)}`，新增 `on_edited` 回调与 `ui::run_editor`；`quick` 的选择器循环返回 `Continue`/`Quit` 并传空的 `on_edited`。列表/阅读器底部帮助增加 `e 编辑`。
- 测试：TUI 单测（列表/阅读器 `e` 返回当前笔记路径、Ctrl-E 不触发、空合集无动作、`reload_after_edit` 刷新内容并保留滚动/选中、阅读器和列表两条路径的删除提示、解析失败关闭阅读器或提示警告、`Session::after_edit` 成功重载/失败报错）；tmux 实测假 `$VISUAL`/`$EDITOR` 编辑后 TUI 刷新（含带参数编辑器、空白 `$VISUAL` 回退）、错误退出显示提示并恢复、阅读器内编辑保持滚动、编辑器期间 Ctrl-C 不杀 TUI、编辑器不读输入时排队按键不误触、无 DSR 应答的 pty 返回不卡顿；`./scripts/check.sh` 全绿。
- 文档：README TUI 键位/计划、DESIGN §7.2/§7.7/§7.12/§8/§9、playground `guide.md`/`welcome.md`。

### 7.13 语言服务器 `notee lsp`（2026-12-27，2026-12-28 加 Python 代理）

- 起因：写笔记时 NoteE 的指令错误只能等 `:ck`/`notee check` 或 TUI 解析警告才发现；用户要求「搞一个 LSP 这种用于实时检查语法的东西」，对齐后选方案 A：直接做真 LSP，一次到位。
- 协议：`notee lsp` 在 stdin/stdout 上手写 JSON-RPC 2.0 的 LSP 3.17 子集（不引入 `lsp-server`/`lsp-types` 依赖）；`Content-Length` 分帧（头名大小写不敏感）；位置按 LSP 默认 UTF-16 列（中文/emoji 正确换算）；文档全量同步（`textDocumentSync = {openClose: true, change: 1, save: true}`）；`shutdown`/`exit` 干净退出，未知请求回 `-32601`，未知通知忽略。库根优先级：`--root`/`NOTEE_ROOT` → `initialize` 的 `workspaceFolders`/`rootUri`/`rootPath` → `didOpen` 时从笔记向上找 `.notee`。
- 诊断：`parser::parse_note_errors` 扫描整篇收集**全部**指令错误（按行号排序）；`parse_note` 仍返回第一个错误、`parse_note_lenient` 保持宽松恢复，现有调用行为不变。`didOpen`/`didChange`/`didSave` 立即发布 `textDocument/publishDiagnostics`（`source: "notee"`、`code: "parse"`、`severity: 1`、整行范围、带文档 version），`didClose` 发布空诊断清掉；初版不把 Python 子进程放进实时编辑链路，2026-12-28 起 `@py` 的实时诊断由 §7.14 的 Python 代理提供，`:ck`/`notee check` 仍是离线整篇编译检查。
- hover（`textDocument/hover`）：行首 `@` 指令（含未知指令、孤立 `@` 的转义提示）显示语法说明；`[[wikilink]]` 显示目标相对路径、标题、合集、标题锚点行号，或断链/多义/缺标题原因，并带上链接范围。
- 定义跳转（`textDocument/definition`）：`[[wikilink]]` 解析成功时返回目标笔记 URI 和标题行（无锚点为第 1 行；本地 `[[#标题]]` 返回当前笔记对应行）；断链/多义返回 `null`。
- 补全（`textDocument/completion`，trigger characters `@` `=` `"` `,`）：行首 `@` 补全指令名（已输完完整指令名时不重复弹自身）；`@property` 后补全 `collection`/`tag` 与库内出现过的自定义属性键，`@query` 后补全 `collection`/`tag`/`sort` 与自定义属性键；`collection`/`tag` 值补全来自库内笔记（含空合集/显式清单 `.notee-collections.json` 与未保存 overlay；标签取 `IndexedNote.tags`，`#[serde(skip)]` 不改变 `links --json` 契约），自定义属性值与排序补全来自 `.notee-properties.json` 的 `orders` 和笔记观测值（`IndexedNote.properties`），`sort` 还补全六种内置排序和 `key`/`-key`；条件操作符 `=`/`!=`/`>`/`>=`/`<`/`<=` 后按上下文补值；补全项带精确 `textEdit` 范围（替代当前参数/值；带空格、引号或逗号时自动加引号/转义，列表里已用引号时新值也加引号；引号内补全保持闭引号；支持解析器允许的逗号后空格 `tag="a", b`）。`[[` 上下文补全继续由 nvim 插件的 blink 来源负责，不在 LSP 重复。指令 hover/补全按 `parser::directive_lines` 只作用于 fence/`@py` 块外的行首 `@`；`[[...]]` hover/definition 只作用于 `content_lines` 的正文行且右边界为 `[start, end)`（紧贴 `]]` 后一列不算链接），缺标题（`heading_missing`）的 definition 返回 `null`。打开的文件不在当前库根内时不使用索引/库词汇（hover 提示不在库内）。
- nvim 侧为宿主 blink 配置提供 `notee.complete.lsp_active()` / `lsp_active_at(buf,row,col)`，与 `active()` 同理；2026-12-28 起它覆盖两类上下文：NoteE 指令行（行首 `@` 且列 ≥ 1，含 `@py`/`@end`）和 `@py` 块内的任意 Python 代码行（含空行、缩进行和未闭合的尾部 `@py` 块；列不限）；fence 内与普通正文返回假。`lsp` 未关闭且已有 `notee` LSP 客户端时生效。宿主在 markdown 仅当 `active()` 或 `lsp_active()` 时放行 blink，并把来源限制为 `{ "lsp" }`（否则 markdown 保持默认安静）；`@py` 里的 Python 补全与指令补全共用这条来源。
- 协议生命周期：`initialize` 前请求回 `-32002`，重复 `initialize` 回 `-32600`；`shutdown` 后请求回 `-32600`、通知忽略（`exit` 除外）；未 `shutdown` 就 `exit` 以退出码 1 结束（正常 0）；坏 JSON 回 `-32700` 后继续服务；分帧头损坏时退出 1。
- 索引：`LinkIndex::build_with_overlays` 一次加载库并应用多个未保存 buffer overlay（语言服务器同时打开多篇笔记），按文档 generation + 2 秒 TTL 缓存失效；路径按 canonical 归一化；旧 API `build_with_overlay` 委托给新 API。打开笔记有解析错误时宽松解析仍进入索引，方便 hover/补全半成品。
- 限制/不做：全量同步不做增量范围；不发布断链诊断（避免与 `NoteeLinkBroken` 高亮和 marksman 过滤重复）；不检查 `@query` 目标是否存在（归运行期）；非 `file://` URI 只支持语法诊断，不做库索引功能；hover/补全说明为中文。

### 7.14 `@py` Python LSP 代理（2026-12-28）

- 起因：2026-12-28 对齐后用户选方案 A：不修改笔记文件、不额外挂第二个 nvim LSP 客户端，而是在 `notee lsp` 内部代理 basedpyright/pyright，只对 `@py` 块生效，补全 + hover + 跳转定义 + 实时 Python 诊断，和 NoteE 诊断合并。
- 服务器：用 `uv tool install basedpyright` 装 basedpyright 1.40.3（`basedpyright-langserver --stdio`）。启动命令优先级：`NOTEE_PY_LSP` 环境变量（空白分隔命令，缺 `--stdio` 自动补；空值表示禁用/降级；裸命令名也会像自动探测那样查 PATH 与 `~/.local/bin`）→ PATH 与 `~/.local/bin` 中的 `basedpyright-langserver` → `pyright-langserver`。用 `workspace/configuration` 回复 basedpyright：`typeCheckingMode: "basic"`、`diagnosticMode: "openFilesOnly"`。客户端请求 snippet 关闭、`resolveSupport` 只含 `documentation`/`detail`（不把 `additionalTextEdits` 留到 resolve，见下）；`shutdown`/`exit`/EOF/退出时先 shutdown/exit 再最多等 300ms 后 kill，避免孤儿进程。
- 虚拟文档：`notee-core` 新增 `markdown::py_code_flags(source)`（0-based 逐行标记 `@py` 块内 Python 代码行；忽略 fence 内的 `@py`；未闭合 `@py` 一直算到文件尾；首行 BOM 处理与 parser 一致；`@end` 判定同 parser）。`lsp_py::build_virtual` 用 `parse_note_lenient` 生成文件头：总是注入 `from typing import TypedDict`、`_NoteeNote` 定义（`title`/`collection`/`tags`/`properties: dict[str, str]`/`path`）和 `__note__: _NoteeNote = {...}` 占位；有 `@query` 时再注入 `_NoteeQueryNote` 定义（`title`/`text`/`collection`/`tags`/`properties: dict[str, str]`/`path`）；随后 `__name__: str = "__main__"`、`__file__: str = ""`、每个 `@input` 为 `{name}: str = str()`（用 `str()` 避免 hover 显示 `Literal['']`）、每个 `@query` 为 `{var}: list[_NoteeQueryNote] = []`；Python 关键字或与注入符号（含 `__note__`/`_NoteeNote`/`_NoteeQueryNote`）重名的变量跳过声明，避免生成非法文件头。之后按原笔记行号放代码行，其他行变空行。`DocMap` 负责笔记 URI ↔ 虚拟 URI（笔记路径 + `.py`；不同 URI 指向同一路径时追加 `.noteN.py` 避免虚拟文档冲突）、行号减 `header_lines`、补全编辑范围 clamp、文件头声明的定义映射回对应 `@input`/`@query` 指令行（`_NoteeQueryNote` 类与字段映射到第一条 `@query`；无法映射的文件头位置直接丢弃，不泄漏虚拟行号）、映射 relatedInformation；外部 typeshed 位置原样保留。
- 协议接入：`lsp.rs` 改成事件循环（客户端 stdin 读线程 + Python 子进程读线程汇入同一 `mpsc` 通道）。Python 服务器在后台线程启动/握手（`PyStatus::{Idle,Starting,Ready,Failed}`），初始化有 5 秒超时，**不会阻塞 NoteE 自己的诊断/hover/补全**；启动期间文档以 `sent=false` 排队，就绪后统一 `didOpen`。`didOpen`/`didChange`/`didSave` 先同步虚拟文档（首个 `@py` 块时懒启动；没有代码行则 `didClose` 虚拟文档；内容没变不发 `didChange`；文档 version 递增），再发合并诊断；重复 `didOpen` 不清空已有 Python 诊断；`didClose` 只对真正发过的虚拟文档 `didClose` 并回空诊断；Python 诊断按 `publishDiagnostics.version` 校验，只保留映射起点落在 `@py` 代码行的诊断，跨到非代码行的范围截断到代码行，翻译后与上次相同则跳过重复发布。请求只转发白名单 `textDocument/hover|definition|completion` 与 `completionItem/resolve`，其余方法走本地错误（`-32601`），不会泄漏 `.md.py` 虚拟 URI/行号；Python 请求只在光标所在行是 `@py` 代码行时转发，块外与 fence 仍走原 NoteE 逻辑；补全列表里需要改写文件头（如自动 import）的项整项丢弃，resolve 阶段只补文档/详情（若仍出现文件头编辑会过滤）。挂起的 Python 请求有 15 秒超时（回 `null` 并向 Python 发 `$/cancelRequest`），客户端 `$/cancelRequest` 会回 `-32800` 并转发取消；`shutdown` 时挂起请求回 `null`。服务器意外退出（`PyEvent::Closed`）时先自动重启：保留现有虚拟文档、标记为未发送，用同一库根重新启动并在就绪后重新 `didOpen`（最多自动重启 2 次，服务器稳定运行 30 秒后重置预算；没有打开的 `@py` 文档时回到 `Idle` 等下次编辑再启动，重启期间不清空已有诊断以免闪烁）；找不到 server/启动失败/通信失败或多次重启仍失败时清理 `py_docs`/`py_diags`、重新发布纯 NoteE 诊断，并只发一次 `window/showMessage`（type 2）后降级（`Failed`，重开编辑器重试）；NoteE 功能不受影响。`@py` 行本身的 NoteE 指令 hover/补全仍由本地逻辑处理。
- nvim 插件：`complete/context.lua` 用与 `py_code_flags` 同规则的 `line_kind` 判断行类型；`lsp_active_at` 对 `@py` 代码行任意列（含空行）返回真，对指令行（`@py`/`@end`/普通 `@`）仍要求列 1..#line（首行 BOM 会先剥掉并修正列偏移），fence 与正文返回假；`lsp_active()` 同语义。私人 blink 配置的 `enabled`/`sources.default`/`auto_insert`/`ghost_text`/`init` 统一调用 `notee.integration.complete()`（内部复用 `active_at`/`lsp_active_at`），因此 `@py` 里自动走 `{ "lsp" }` 来源且关闭 ghost/auto_insert，无需单独打补丁；`<C-Space>` 在 `@py` 代码行调用 blink 适配层 `show()`。
- 测试：`notee-core` 单测覆盖 `py_code_flags`（fence 内、未闭合块、BOM、`@end` 空白/缩进规则）；`lsp_py` 单测覆盖虚拟文档/注入类型、关键字/保留名跳过、文件头位置映射到指令行/丢弃、非代码行诊断过滤与跨行截断、hover/definition/completion/resolve/diagnostics 映射、BOM；`crates/notee/tests/lsp.rs` 真实 basedpyright 集成测试（合并诊断、类型错误映射、`@input`/`@query` hover、补全 `upper` 与 resolve、定义跳回笔记行号、注入变量/`TypedDict` 字段定义跳到指令行、重复 `didOpen` 保留诊断、`references` 返回 `-32601`、未闭合括号诊断不落到正文行、修好清空）、降级测试（`NOTEE_PY_LSP=""`、警告只发一次、Python hover 为 null、NoteE hover 正常）、假 Python server 崩溃测试（多次重启失败后清旧诊断并警告）、崩溃自动重启测试（首个 server 退出后第二个 server 的诊断到达且文档被重新 `didOpen`）与挂起启动测试（不阻塞 NoteE hover）；`nvim/tests/lsp_headless.lua` 更新 `lsp_active*` 语义（含 BOM 指令行）、fence 静默、`@py` 下真实 Python hover/completion 和未闭合块；真实 LazyVim + tmux 手动验证补全菜单/Tab 接受、hover、gd、诊断出现/消失、未闭合块补全、正文不弹补全。
- 限制/不做：不代理 rename、签名帮助、references、documentHighlight（不转发，客户端请求得到 `-32601`）；不做跨 note 的 Python 模块解析（虚拟文件在笔记同目录以 `.md.py` 命名，只用于 LSP 内存文档）；自动 import 等需改文件头的编辑直接丢弃；`@end` 之后恢复正文；`NOTEE_PY_LSP` 里不支持 shell 引号解析；Python 服务器最多自动重启 2 次，之后降级需重开编辑器。

### 7.15 稳定性修复（2026-12-28）

- 说明：按「个人项目、功能扩张期、不急于发布」的原则，本轮只修会影响日常使用的问题并把文档对齐；发布/CI/版本号等推迟。
- 每库 daemon 锁：`workspace::try_acquire_file_lock`（`flock(LOCK_EX | LOCK_NB)`，被占用返回 `Ok(None)`）；`daemon` 的 `--once` 与常驻循环在每库 tick 前抢 `<root>/.state/daemon.lock`，被占用或加锁失败只告警并跳过该库，不退出整个 daemon；心跳改到持锁后写，只有实际评估该库的 daemon 更新 `heartbeat_ms`/`evaluated_ms`。同一库并发两个 tick 只会有一次 `fired`，不同库互不影响；README/DESIGN 原先「不要同时跑两个 daemon」的限制改为安全的自动跳过。
- 历史不再是关键路径：`run_note` 写状态文件后 `append_history` 失败只在 stderr 告警，不影响 `RunReport`/退出码/`@trigger` 状态（原先 daemon 会把已执行成功的 trigger 当成失败、不记录状态，导致每分钟重复执行）；`append_history` 在 `.state/history.jsonl.lock` 内串行 append+trim，trim 改为超过 `500 + 50` 条才重写一次（原来稳定在 500 条后每条追加都整文件读-解析-重写），`read_history` 因此最多可能看到 500–550 条。
- TUI/quick 终端恢复：`ui::run_terminal` 的 raw mode + alternate screen 清理抽成 `run_with_terminal_cleanup`：先装一个只做清理的 panic hook，`catch_unwind` 捕获取消展开后恢复原 hook、再清理终端并 `resume_unwind`（panic hook 在 panic 线程里不能改 hook，否则二次 panic abort），panic 信息显示在已恢复的普通屏幕上；正常返回/IO 错误也走同一清理。
- 缓存陈旧边界：`vault-index.json` 版本升到 2，`FileStamp`/`CachedNote` 新增 `ctime_ns`（Unix `MetadataExt::ctime`/`ctime_nsec`，非 Unix 为 0），命中要求 size、mtime、ctime 全部一致，覆盖保留 mtime 的同大小改写/恢复备份；旧缓存自动重建。
- 安全模型与通知文档：DESIGN §6 / README 新增「安全模型（受信任代码）」，说明启用 daemon 等于自动执行已登记库里带 `@trigger` 的笔记、只登记完全信任的目录；不做按库信任标记或按笔记武装（与功能扩张期一致，后续需要再设计）。README 依赖说明补齐 `notify-send` 缺失时 `@trigger` 静默跳过、`remind` 重试告警的差异，以及锁屏通知内容属于个人数据。
- 测试：core 加历史文件锁阻塞、`500 + 50` 阈值裁剪、历史写失败不影响 `run_note`、同大小改写+恢复 mtime 仍因 ctime 失效；CLI 加两进程并发 `daemon --once` 只执行一次（第二个跳过并告警、锁释放后可再取）、历史写失败仍标记 trigger 已触发；`ui` 单测覆盖正常返回与 panic 两种清理。`./scripts/check.sh` 全绿。
- 明确不做（本轮）：GitHub Actions/tag/版本号/pre-push 钩子（项目仍在功能扩张期，暂不发布，避免过早被版本和门禁束缚）；按库 trusted 标记/按笔记 arm。

### 7.16 变量校验与 `@output` 边界（2026-12-28）

- 变量名一致性：`@input` / `@query` 变量名除 ASCII 标识符外，解析期还拒绝 Python 关键字（`parser::is_python_keyword`，LSP 虚拟文档共用同一判定）以及运行时注入的 `__name__`/`__file__`/`__note__`；`@input` 与 `@query` 重名直接报错，不再静默由后者覆盖前者。
- `@output` 符号链接：写入前解析已有父目录的符号链接并校验结果仍在库根内（`resolve_output_target`），指向库外的符号链接目录报错；最终文件本身仍由 rename 替换、不跟随符号链接。
- 文档：README 明确触发/提醒 at-least-once 语义、变量命名规则与 `@output` 符号链接限制；拆开过长的 `--json` 段落；DESIGN 去掉仓库外的私人决策笔记路径，并注明行数快照时间。
- 测试：core 覆盖关键字/保留名/双向同名冲突，以及库外符号链接目录报错、库内符号链接正常写入（Unix）。`./scripts/check.sh` 全绿。
- 明确不做（本轮）：改掉 `exec.rs` 的 10ms `try_wait` 轮询（只在笔记运行期间生效）。（巨型文件拆分已于 2026-12-29 完成，见 §7.19。）

### 7.17 自定义属性与全文搜索（2026-12-28）

- 起因：`@property` 只有 `collection`/`tag`，没法记 `status`、`priority` 这类笔记元数据，`@query` 也没法按它们筛选排序；同时一直缺跨笔记的全文搜索（2026-12-25 精简时删掉了旧 TUI 搜索）。
- 自定义属性：`@property` 接受任意 `key="value"`（§2.3），`parser::validate_property_key` 校验 ASCII 标识符并保留 `collection`/`tag`/`sort`；重复键后者覆盖，值一律字符串。`NoteProperty.properties` 用 `BTreeMap` 保持输出有序；自定义属性贯通 `NoteRecord`/`CachedNote`/`QueryResultNote`/`NoteInfo`/`QuerySpec`、`IndexedNote.properties`、`notee inspect`、`notee links`、`@py` 的 `_NoteeNote.properties`/`_NoteeQueryNote.properties: dict[str, str]`（虚拟文件头）和 TUI 卡片 `note_meta`。
- 顺序配置：新增 `notee_core::properties`（`PROPERTIES_FILE = ".notee-properties.json"`、`load_property_config`、`is_valid_property_key`、`compare_property_values`）。`PropertyConfig { version, orders }` 用 `deny_unknown_fields`；缺文件视为空配置；损坏、非法/保留键、空列表、重复值、`version > 1` 让 `Vault::load` 直接报错（不静默忽略）；`version` 缺省或 0 当 1。`orders` 的数组从小到大；比较时声明值按位置，未知值排在声明值之后；没有声明（或双方都未知）时两边都能解析为 `f64` 就按数值 `total_cmp`，否则按字符串。
- `@query` 扩展：`QueryFilter.properties: Vec<PropertyCondition { key, op, values }>`，条件间 AND、同条件多值 OR；`collection`/`tag` 只允许 `=`，自定义属性支持 `= != > >= < <=`，每个自定义键最多一条条件；缺该属性不匹配任何条件（含 `!=`）。`SortOrder` 增加 `PropertyAsc(String)`/`PropertyDesc(String)`（不再 `Copy`），`sort=key`/`-key` 按 §2.3 顺序；缺属性排在最后且不随升/降序翻转。`inspect` 的 `queries[].properties` 同步输出。
- 索引与编辑器：解析缓存 `INDEX_CACHE_VERSION` 升到 3（缓存含 `properties`）。LSP 的 `PropertyVocabulary` 汇总库内自定义键/观测值与 `.notee-properties.json` 的 `orders`；`@property`/`@query` 补全加入自定义键，条件操作符后补值，`sort` 加 `key`/`-key`；指令 hover 更新说明。
- 核心搜索：新增 `notee_core::search`（`SearchOptions { query, regex, collections, tags, properties }`、`SearchHit { path, rel_path, title, collection, tags, properties, matches }`、`search_vault`）。字面模式按空白拆词、全部命中、不区分大小写；`--regex` 整条查询作为不区分大小写且 `multi_line(true)` 的正则（`^`/`$` 匹配行首尾）。搜索文本 = 文件名 stem + 标题 + 合集 + 标签 + 属性 `key=value` + 原文；`matches` 收集包含任一关键词（或正则命中）的正文行（1-based、`text` 为 `trim()` 后的行）；仅元数据命中时为空。过滤：collection 多值 OR（`None` 记空串，`""` 匹配未收纳）、tag 多值 OR、property 精确 AND；`--property KEY=VALUE` 校验键名并拒绝保留键/重复键。结果按命中行数降序、再 `rel_path`、`path` 排序；核心不截断，交给调用方合并后 `--limit`。
- CLI `notee search`：默认行为与 JSON 形状见 §5；人类输出逐条 `路径:行号: 片段`，仅元数据命中显示 `路径: (匹配标题/文件名)`，空结果 `（没有匹配的笔记）`，截断时提示 `（共 N 篇匹配，显示前 M 篇；用 --limit 调整）`；多工作区各自 `Vault::load`，单库失败在单库范围直接报错、多库范围进入 `warnings`；无效正则/空查询/非法过滤返回 `invalid` 退出码 1。
- TUI 搜索：列表页 `/` 弹出输入框（`Enter` 搜索、`Esc` 取消；空查询留在弹窗报「搜索词不能为空」），成功后进入结果页（标题栏 `搜索：… · N 篇匹配`，卡片显示标题/相对路径与首条命中 `L行号: 片段`，多条命中追加`（共 N 行）`，仅元数据命中显示提示，无结果也保持可浏览）。结果页 `j/k`/方向键、`g/G` 选择，`Enter` 打开阅读器并定位首个命中行（`ReaderState.pending_line`，`highlight::VisualRow.line` 记录每行所属的 1-based 源行，布局完成后 `apply_pending_line` 让该行靠近顶部），`e` 编辑当前结果（`Action::Edit`），`/` 带原查询重新打开输入框，`Esc`/`q` 返回原列表；阅读器里 `q`/`Esc` 回到搜索结果，再 `Esc` 回列表。编辑返回重载后若搜索页仍开着会按原查询重跑搜索（失败则退出搜索页）。搜索页不抢阅读器按键：阅读器打开时按键仍走阅读器（`e`/`t`/`w` 照常可用）；底部帮助加入 `/ 搜索`。
- 明确不做（本轮）：nvim 侧 `:NoteeSearch`/`fzf` 集成；自定义属性多值/布尔条件表达式（只做单值字符串与比较）；独立全文索引/倒排索引（直接用 `Vault` 解析结果扫描）；正则全局开关（如大小写敏感选项）；TUI 搜索过滤语法（合集/标签/属性过滤在 CLI 里做）。（`@py` 注入当前笔记属性已于 2026-12-29 补做，见 §7.20。）
- 测试：core 覆盖自定义属性解析/重复覆盖/保留键与非法键、`.notee-properties.json` 各类坏配置、声明顺序/未知值/数字/字符串比较、`@query` 条件与自定义排序及缺属性行为、`@query` 注入 `properties`、缓存版本 3、`search_vault`（字面 AND、正则、元数据与文件名、过滤、排序、空结果/坏正则/坏属性键）；CLI 覆盖 `search` 过滤/正则/`--limit`/JSON 形状/错误、跨登记工作区与 `--root` 单库；契约测试固定 `search`、`inspect.properties`、`links.properties`；LSP 覆盖自定义键/值/排序补全与 hover；TUI 覆盖 `/` 搜索、结果导航、阅读器定位命中行、`/` 重开、`e` 编辑、空查询/空结果与 `note_meta` 属性展示。
- 文档：README（语法速查、CLI `search`、JSON 形状、TUI `/`、`.notee-properties.json`、LSP、计划）、DESIGN 本文件、playground `welcome.md`/`reference.md`。

### 7.18 并发与崩溃恢复（2026-12-28）

- 起因：连续 daemon 原来在单线程里逐个库同步跑 `run_due_since`，一个库里的慢笔记（最长可到 `--timeout`）会拖住其他库和全局 `notee remind` 的整分钟 tick；合集清单的读改写没有加锁，多个 TUI/quick 并发新建合集可能丢名字；Python LSP 服务器崩溃后直接永久降级，需要重开编辑器；`cli_daemon_once_skips_vault_locked_by_another_daemon` 用 1.5 秒 sleep 卡锁窗口，高负载下偶发失败。
- daemon 并发 tick（连续模式；`--once` 保持同步）：每个库的 tick 在独立线程里拿 `<库>/.state/daemon.lock` 并跑 `run_due_since`，完成后通过 `mpsc` 把 `TickReport` 送回主线程；输出、通知、警告去重、`last_evaluated` 与心跳更新仍只在主线程做，避免并发写日志/JSON Lines 交错。主循环改为 `recv_timeout` 到整分钟边界，因此 `notee remind` 和下一分钟 tick 不被慢笔记阻塞；同一库上一轮还在跑时本轮静默跳过（不重复报「另一个 daemon」），`since_ms` 保持上次评估时间，完成后的下一轮会补发期间错过的触发。工作区登记表变化时仍按原有逻辑增删监听与 `workspaces` 事件。
- 合集清单锁：`notee_core::collections` 新增私有 `lock_collections(root)`，在 `<库>/.state/collections.lock` 上 `flock(LOCK_EX)`；`add_declared_collection` 在锁内完成读-改-写，`save_declared_collections` 也持锁（内部走无锁 `write_declared_collections`）。并发新建不再丢项，损坏清单仍报错且不覆盖。
- Python LSP 自动重启：`Server` 记录 `py_root`/`py_started`/`py_restarts`；`PyEvent::Closed` 时不再立即降级：清掉挂起请求后若还有打开的 `@py` 文档且预算未用完，标记所有虚拟文档 `sent=false`（下次就绪重新 `didOpen`）、用原库根启动新服务器（上限 `PY_MAX_RESTARTS = 2`；稳定运行 `PY_STABLE_UPTIME = 30s` 后重置预算；没有 `@py` 文档时回 `Idle`，下次编辑再启动）。重启期间保留现有诊断避免闪烁；启动失败或超出重试次数才走原有 `py_degrade`（清诊断、只警告一次、`Failed`）；退出/关闭时 `close_py` 重置恢复状态。警告文案改为「已退出或多次重启失败」。
- 测试：`cli_daemon_runs_vaults_concurrently`（慢库先登记并阻塞，快库仍能在慢库完成前写入历史）；`cli_daemon_once_skips_vault_locked_by_another_daemon` 改成 `at` 当前分钟 + `release` 文件握手，不再依赖 1.5 秒窗口；`collections` 增加并发新建与等待锁两个单测；`lsp_python_restarts_after_crash`（首次 server 退出后第二次启动的健康 server 诊断到达）；既有崩溃降级测试验证多次重启失败后仍清旧诊断并只警告一次。`./scripts/check.sh` 全绿。
- 明确不做（本轮）：（原列出的 `exec.rs` 10ms `try_wait` 轮询、TUI 长合集 tab 截断/滚动、`@py` 注入当前笔记属性已于 2026-12-29 补做，见 §7.20；巨型文件拆分见 §7.19。）

### 7.19 大文件拆分与 nvim 解耦（2026-12-29）

- 起因：Rust/Lua 多个文件过长（`tui.rs` 3140、`lsp.rs` 2261、`workspace.rs` 1072、`lsp_py.rs` 972、`daemon.rs` 957、`highlight.rs` 916、`links.lua` 679、`syntax.lua` 625、`complete/init.lua` 401）；nvim 插件直接 require render-markdown 私有模块、直接调 blink API、修改 marksman 的 LSP handler，宿主个人配置反向依赖 `notee.complete.*`，且 blink 键位/自动弹菜单假设默认开启。
- Rust 巨型文件拆分（纯搬运，只增加导入/模块包裹/可见性/重导出，无逻辑改动；每阶段 `./scripts/check.sh` 全绿并推送）：
  - `be9b74e`：`tui.rs` → `tui.rs` + `tui/{app,render,picker,session,tests}.rs`
  - `fbefbaa`：`lsp.rs` → `lsp.rs` + `lsp/{session,server,py,hover,completion,directives,text,tests}.rs`
  - `cd1eaca`：`workspace.rs` → `workspace/{model,registry,files,paths,vault,cli,tests}.rs`；`lsp_py.rs` → `lsp_py/{virtual_doc,map,translate,process,server,tests}.rs`
  - `b3585a1`：`daemon.rs` → `daemon/{heartbeat,util,run,history,status,triggers}.rs`；`highlight.rs` → `highlight/{palette,scan,line,markdown,python,layout,tests}.rs`
- nvim 解耦（`55754ad`）：
  - 第三方适配层 `nvim/lua/notee/adapters/`：`blink.lua` 隔离 `blink.cmp` 的菜单可见/显示/隐藏/接受等 API（兼容 `is_visible`/`is_menu_visible`，缺失或接口变化时降级为 `false`/无操作）；`render_markdown.lua` 隔离 render-markdown 私有内部模块 require（缺失返回 `nil`）；`marksman.lua` 包装 marksman 的 `textDocument/publishDiagnostics` handler，幂等且 fail-open。
  - 公开宿主 API `nvim/lua/notee/integration.lua`：`complete(buf, row, col)` 返回 `"link"`（未闭合 `[[双链]]`）、`"lsp"`（`@` 指令行 / `@py` 代码）或 `nil`；`markdown_handlers()` 返回 render-markdown 的 `custom_handlers`。个人 `~/.config/nvim` 的 blink 配置、延迟弹出 autocmd、render-markdown 配置改用它；`notee.complete.active*`/`lsp_active*` 与 `notee.markdown.custom_handlers()` 保留兼容。
  - 默认保守：`setup()` 新增 `complete_keymaps = false`、`complete_auto_show = false`，blink 插入模式键位与自动拉菜单需个人配置显式打开（个人配置已显式打开）；`keymaps`/`marksman_filter`/`lsp` 仍默认 `true`。
  - README 新增「宿主配置 API 与默认行为」并更新 blink 示例；headless 测试补充 blink 适配器无 blink 降级、默认开关、marksman 适配器幂等/过滤、`integration.complete`/`integration.markdown_handlers`。
- Lua 大文件拆分（`121fee3`、`6220ca9`、`a3102ee`；纯搬运，`notee.links`/`notee.syntax`/`notee.complete` 对外 API 不变）：
  - `links.lua` → `links.lua` facade + `links/{index,actions,marksman}.lua`
  - `syntax.lua` → `syntax.lua` + `syntax/{scan,paint}.lua`
  - `complete/init.lua` → `complete/init.lua` + `complete/{context,items}.lua`
- 验收：每阶段运行 `./scripts/check.sh`（fmt / clippy `-D warnings` / cargo test / build / 五套 nvim headless）全绿；拆分前后逐行比对确认无逻辑丢失；最终工作区干净并推送 `origin/main`。

### 7.20 暂缓项清理（2026-12-29）

- 起因：把之前几轮明确暂缓的三项小尾巴一次做完：`@py` 注入当前笔记属性、TUI 长合集 tab、笔记运行的 10ms `try_wait` 轮询。
- `@py` 注入 `__note__`：运行命名空间新增 `__note__ = {"title", "collection", "tags", "properties", "path"}`（当前笔记自身元数据，不含正文；`path` 为笔记绝对路径，与 `@query` 结果一致）。`parser` 拒绝把 `__note__` 用作 `@input`/`@query` 变量名（与 `__name__`/`__file__` 同类）；LSP 虚拟文件头总是注入 `_NoteeNote` TypedDict 与 `__note__` 占位声明（`_NoteeQueryNote` 只在有 `@query` 时注入），基于 `_NoteeNote` 的 hover/补全由 basedpyright 提供；`__note__` 等合成定义不映射回笔记行号，仍按头部定义过滤。
- TUI 合集 tab：`render::tab_line` 按 unicode 显示宽度排布，一行放不下时围绕当前选中 tab 向两侧扩展，隐藏的一侧用 `…` 标记；单个合集名宽度超过整行时用 `fit` 截断并显示 `…`，当前合集始终可见。
- 去 `try_wait` 轮询：`exec.rs` 新增 `wait_with_timeout`；Unix 上用后台线程调用 `Child::wait()`，主线程用 `mpsc::recv_timeout` 等待剩余超时，超时则杀整个进程组并等线程返回（线程结果经通道传回）；非 Unix 保留 10ms 轮询作为 fallback。超时语义与输出不变（仍用临时文件捕获输出，不受孙进程持句柄影响）。
- 测试：core 新增 `run_injects_current_note_metadata` 与 `__note__` 保留名断言；`lsp_py` 单测更新虚拟文件头行数与映射并断言 `_NoteeNote`/`__note__` 注入及保留名跳过；真实 basedpyright 集成测试检查 `__note__` hover 为 `_NoteeNote` 且不产生误报；TUI 新增 `long_collection_tabs_keep_selected_visible`（宽屏全显示、中间/首/尾选中时两侧或单侧 `…`、超长单 tab 截断）；既有超时测试继续通过。`./scripts/check.sh` 全绿。
- 文档：README（变量规则、`__note__` 字段、TUI tab 说明、LSP 虚拟文件、路线图）、DESIGN 本文件、记忆与交接。

## 8. 路线图

| 版本 | 内容 |
|---|---|
| v0.1（已完成） | Rust workspace；解析器；`@property` / `@input` / `@query` / `@trigger`（解析校验）/ `@output`；Python 整篇编译执行、共享上下文、行号映射、超时杀进程组；状态文件；`check` / `run` / `--json` / `--input`；测试与文档 |
| v0.2（已完成） | nvim 插件：run/check/clear、输出分屏 + quickfix + 输入提示；双链高亮、`<CR>`/`gd` 跳转、`<C-o>` 返回、`n` 新建（按合集归类）、`<C-b>` 反向链接浮窗；链接解析方案 A；Lua 内存索引；`<C-b>` 选引用跳转、`:links` 统计 |
| v0.3（已完成） | ratatui TUI：合集总览、未收纳、只读阅读器 + Markdown/Python 语法高亮；`notee quick` 随手记 + 合集收纳；外部桌面/终端快捷键集成（可选）；Rust 核心链接解析模块 |
| v0.4（已完成） | `@trigger` daemon + systemd user service；`notee triggers` 下次运行/状态；执行历史 `.state/history.jsonl`（手动 + 定时，约 500 条）；一次性 `at`、每天 `every day`、五字段 cron；定时笔记强制 `@input` 默认值；不引入 SQLite（按需后置） |
| v0.4 维护修补（已完成，2026-12-23） | 临时文件捕获输出修掉孙进程持管道卡死/超时失效；`.state/vault-index.json` 解析缓存；`notee inspect --json` 统一元数据解析入口；nvim 插件去掉 CursorMoved 键位轮询、marksman 过滤可关闭且 fail-open、blink 缺失不占键位；补齐平台与依赖说明 |
| v0.4 维护修补二（已完成，2026-12-24） | `notee links --json` 链接索引（notes/lookup/stats + `--stdin-note` overlay）与 `LinkIndex`/宽松解析；nvim 链接/补全/统计完全切到 Rust 索引；JSON 契约测试；`scripts/check.sh` 一键检查 |
| 2026-12-24 增补（已完成） | 全局 TUI 工作区选择页与登记表（config/state JSON、home 浅扫）；库内 `w` 切工作区、`t` 触发器浮层；`notee triggers` 人类输出加标题并按下次运行排序；`notee tui` 任意目录可运行 |
| 2026-12-25 精简（已完成） | 源码（不含测试）从 11,208 行降到 8,344 行（-25.6%，截至 2026-12-25 的快照）：TUI 拆分为 `tui.rs`（状态/渲染）+ `ui.rs`（终端循环/弹窗）+ `highlight.rs`（语法高亮）；删除 TUI 搜索、合集跳转浮层、阅读器链接浏览、外部编辑，工作区筛选/增删/重扫，nvim 悬停状态栏/`K` 预览/`NoteePreview`/`status()`；`@notify` 指令移除，所有 `@trigger` 定时触发自动桌面通知；无 `@py` 提醒笔记不启动 Python；`quick` 文件名跳过指令、保留已有 `@property`、自动保存改事件+1 秒定时器 |
| 2026-12-25 全局工作区（已完成） | `triggers`/`history`/`links`/`daemon` 默认作用于所有已登记工作区（`--root` 单库，cwd 不再限制）；新增 `notee workspace [add | remove]`；`quick` 无 `--root` 时写完先选工作区再选合集；daemon 每分钟重读登记表；`tui --cwd-file` 支持退出留目录（shell 包装同 yazi）；去掉 home 首次扫描与 `pick-draft` |
| 2026-12-25 TUI 新建（已完成） | 工作区选择页 `a` 新建/添加工作区（`~`/相对路径、缺目录递归创建、缺 `.notee` 自动补标记，登记并打开）；列表 `n` 弹窗输入标题在当前合集/未收纳新建笔记（抽出 `note_file` 复用 quick 的文件名清洗/唯一化）；`prepare_workspace` 共享给 CLI `workspace add` |
| 2026-12-27 命令分层与触发器可靠性（已完成） | 隐藏内部机器接口（`inspect`/`links`/`--json`/`--cwd-file`/`daemon --once`）、移除 `--last`、裸 `notee` 开 TUI；`triggers` 显示 daemon 心跳与上次结果；`run --notify` 提前试通知；daemon 写心跳并补发 24h 内错过的最近一次触发 |
| 2026-12-27 一行提醒（已完成） | `notee remind 17:00 内容` / `tomorrow` / `daily` / 列表 / `cancel <编号>`；全局提醒文件与独立心跳；daemon 投递并补发最近一次；不依赖笔记库/工作区 |
| 2026-12-27 TUI 创建合集（已完成） | 列表 `c` 输入名字创建合集并切过去；空合集持久化在库根 `.notee-collections.json`；`quick` 合集选择与 `workspace` 计数合并空合集 |
| 2026-12-27 TUI 恢复编辑（已完成） | 列表/阅读器 `e` 用 `$VISUAL`/`$EDITOR`（默认 `nvim`）编辑当前笔记；退出后自动重载并保持合集/选中/阅读器滚动；失败提示且 TUI 继续可用 |
| 2026-12-27 LSP 实时语法检查（已完成） | `notee lsp`（stdio JSON-RPC，无额外依赖）：实时诊断全部 NoteE 语法错误、指令/双链 hover、`@`/`@property`/`@query` 补全、双链定义；解析器新增 `parse_note_errors` 多错误收集；`LinkIndex::build_with_overlays` 多 overlay；nvim 插件在库内自动启动 |
| 2026-12-28 `@py` Python LSP 代理（已完成） | `notee lsp` 内部代理 basedpyright/pyright：虚拟 Python 文档（`@py` 块含未闭合块、注入 `@input: str` 与 `@query: list[_NoteeQueryNote]`）、行号/URI/诊断/补全编辑映射、文件头定义映射回 `@input`/`@query` 指令行、非代码行诊断过滤、`basic` 模式、后台异步启动（5 秒超时）与崩溃清理、NoteE+Python 诊断合并、请求白名单/取消/超时、缺 server 降级提示一次；nvim `lsp_active*` 覆盖 `@py` 代码行（含 BOM）；`NOTEE_PY_LSP` 覆盖/禁用 |
| 2026-12-28 稳定性修复（已完成） | 每库 daemon flock（并发跳过、心跳持锁写）、历史写入降级告警 + 文件锁 + 阈值裁剪、TUI/quick panic 恢复终端、vault-index 加 ctime、安全模型与 notify 文档对齐；发布/CI/版本号暂缓 |
| 2026-12-28 变量校验与 `@output` 边界（已完成） | 解析期拒绝 Python 关键字/保留名与 `@input`/`@query` 重名（LSP 共用判定）、`@output` 父目录符号链接越界校验、README 补 at-least-once 语义并拆分长段落、DESIGN 清理仓库外私人路径与行数快照标注 |
| 2026-12-28 自定义属性与全文搜索（已完成） | `@property` 任意 `key="value"`；`.notee-properties.json` 声明 `orders`；`@query` 属性条件与自定义排序；`inspect`/`links`/`@py` 暴露 `properties`；LSP 补全与 TUI 卡片同步；`notee search`（跨登记工作区、`--regex`/`--collection`/`--tag`/`--property`/`--limit`/`--json`）与 TUI `/` 搜索（结果页、阅读器定位命中行） |
| 2026-12-28 并发与崩溃恢复（已完成） | 合集清单 flock 串行化读改写；连续 daemon 每库独立线程并发 tick（慢笔记不阻塞其他库与 `notee remind`，同一库在途静默跳过后补发）；Python LSP 崩溃自动重启（最多 2 次、稳定 30 秒重置预算、保留诊断直到降级）；daemon 锁测试改为 `release` 文件确定性握手 |
| 2026-12-28 nvim `:NoteeSearch`（已完成） | 在当前库调用 `notee search --json`，命中显示为悬浮结果列表（`j/k`、`<CR>` 跳命中行、`q` 关闭）并写入 quickfix；支持 `--regex`/`--collection`/`--tag`/`--property`/`--limit` 与无参数输入提示；浮窗/跳转工具抽到 `ui.lua` 与 links 共用 |
| 2026-12-28 nvim 浮窗高亮与 `:ns` 简写（已完成） | `open_float` 支持分段高亮并在浮窗内用 `Visual` 显示选中行；搜索/链接统计/反链浮窗与 `:ce` 输出面板着色；`:NoteeSearch` 增加 `:ns` 缩写（支持带参数） |
| 2026-12-29 大文件拆分与 nvim 解耦（已完成） | Rust `tui`/`lsp`/`workspace`/`lsp_py`/`daemon`/`highlight` 拆成子模块；nvim 第三方 API 收敛到 `notee/adapters/`，新增 `notee.integration` 宿主 API，blink 键位/自动弹菜单默认保守关闭；Lua `links`/`syntax`/`complete` 拆成子模块；全部测试通过 |
| 2026-12-29 暂缓项清理（已完成） | `@py` 注入 `__note__`（`_NoteeNote`）及保留名校验；TUI 长合集 tab 滚动/截断；`exec.rs` 去 10ms `try_wait` 轮询（Unix 线程等待 + 超时通道，超时杀进程组）；文档与测试同步 |
| 下一步 | 安装脚本（真实 KDE/GNOME 环境实测）；用户配置文件 v1（TUI 键位/配色/默认编辑器/超时/daemon/LSP 开关，与工作区登记表分开）；其他编辑器兼容（以 `notee lsp` 为唯一兼容层） |
| 以后（候选，未排期） | 重命名/移动自动改双链；TUI 阅读器运行当前笔记；阅读视图内联渲染 `@query`/`@py` 结果；AI 接入（`notee mcp` 或 `--json`+`AGENTS.md`）；`notee export --html`；**响应式上下游联动**（上游保存后自动标记/重算下游并写 `.state/` 派生缓存，阅读时不运行脚本，默认只对显式依赖生效、不做通用消息总线）；**双链绑定上下游依赖**（复用出链/反链索引，被链接=上游、写链接=下游，不新增依赖清单；需区分知识链接/数据依赖、检测循环，并为 `@py` 提供链接上游只读视图） |
| 更后面 | AI 会话协议、`@query` 函数式查询、Web/移动端、同步适配、插件安全元数据；SQLite 缓存（数据量变大后再考虑） |

明确不做（至少现在）：行内计算、实时编译、单行运行、`:ce` 执行单块、内嵌 REPL、自研编辑器、云同步服务、账号体系、Notion 式块编辑器、TUI 图谱视图、一开始做插件市场。

## 9. 测试

当前 `cargo test --workspace` 覆盖：

- 解析器：块/元数据/标题/查询/输入/触发器/输出的解析，引号与空格值及 `\"`/`\\`/`\n`/`\t` 转义，围栏代码块和 `\@` 转义，未知指令/未闭合块/非法 cron/非法输出路径等的行号报错；`parse_note_errors` 一次收集全部错误且严格/宽松解析行为不变。
- 执行：简单运行、多块共享上下文、traceback 行号映射、`@input` 默认值/覆盖/缺失/未知、`@query` 过滤排序与注入字段（含隐藏目录/`.state`/`node_modules` 排除）、`__note__` 当前笔记元数据注入、语法错误阻止所有块执行（`check` 不执行）、`@output` 仅成功时原子写入、超时杀进程并记录状态、后台孙进程继承 stdout/stderr 时仍立即返回；Vault 缓存命中/失效/损坏重建/删除清理、同大小改写+恢复 mtime 仍因 ctime 失效；历史写失败不影响已完成运行。
- 调度与历史：cron 字段/列表/范围/步长/周日别名/日周 OR 语义与错误信息；`next_run_ms`（每分钟 cron、本地每天、不可能日期 9 年上限）；本地时间格式；触发器状态往返/损坏/空文件容错；内容指纹；`run_due` 同分钟去重、下分钟再次触发、默认 `@input` 注入、缺默认值跳过并告警、`at` 一次性且改内容重新武装、`every day`/`impossible cron` 列表状态；手动/定时/失败历史记录、执行前错误不记录、超过 `500 + 50` 条才裁剪到 500、追加等待历史文件锁、坏行跳过、输出截断；无 `@py` 提醒笔记直接成功；daemon 对每次定时触发调用 `notify-send`（假命令记录参数、手动 run 不通知）；通知正文（stdout 首行/输出文件回退/`定时提醒 · <trigger>`/失败与执行前错误文案）。
- 一行提醒：`notee_core::remind` 单测（`HH:MM` 解析、今天/明天/每天相对日期与文案、每天提醒创建时刻守卫/只触发一次/补最近一次、一次性提醒迟到后移除/未来不触发、编号不重用）；CLI 覆盖无库环境 add/list/cancel 与错误输入、损坏提醒文件、服务心跳新鲜/过期/未来/损坏、真实 daemon 无工作区投递提醒（假 notify-send、补发文案、同分钟不重复、`--json` `remind` 事件）；契约测试固定 `remind --json` 键集合。
- 库根解析：`--root` 与 `.notee` 标记、越界拒绝。
- CLI：`run --json --input`、`check` 静默成功/语法错误退出码与 stderr、运行失败转发 stdout/stderr、缺失输入的结构化错误、`inspect --json` 元数据字段与不执行保证/错误结构化；`daemon --once --json` 触发与同分钟不重复、两进程并发只执行一次（第二个跳过并告警、锁释放后可再取）、历史写失败仍标记 trigger 已触发、`history --json` 含定时/手动来源、`triggers --json` 状态与下次运行、三者人类输出；连续 daemon 多工作区并发 tick（慢库阻塞时另一库仍写入历史）；`--help` 隐藏内部接口与无子命令非交互报错、`triggers` 心跳状态/上次结果、`run --notify`、真实 daemon 进程借旧心跳补发并刷新心跳。
- Rust 链接索引：`LinkIndex` 的方案 A 解析（文件名/标题兜底/歧义/本地标题/缺标题）、`lookup` 映射、backlinks 排序、统计与 collections 分组、overlay 覆盖（含不存在的 draft 路径、宽松解析、不写盘不污染缓存）、多 overlay（`build_with_overlays`）与 `tags` 不进入 JSON 契约、越界拒绝；`Vault` 哈希查询表；`notee links` JSON 契约与 human 错误；`scripts/check.sh` 串联全部检查。
- 自定义属性与全文搜索：`properties` 单测（键名/保留键校验、缺失/声明顺序/未知值/数字优先/字符串比较、配置损坏/非法键/空列表/重复值/未来版本报错）；core 覆盖 `@property` 自定义键与重复覆盖、`@query` 操作符/多值 OR/缺属性不匹配/自定义排序与缺属性排最后、`@query` 注入 `properties`、解析缓存版本 3；`search` 单测（字面 AND、大小写不敏感、正则多行/坏模式、文件名/标题/元数据/属性命中、collection/tag/property 过滤、命中行排序、空查询）；CLI 覆盖 `search` 的过滤/正则/`--limit`/跨登记工作区/`--root` 单库/错误退出码与 JSON 形状；契约测试固定 `search`、`inspect.properties`/`inspect.queries[].properties`、`links.notes[].properties`；LSP 单测覆盖自定义属性键/值/排序补全；TUI 单测覆盖 `/` 搜索、结果导航、阅读器定位命中行、结果页 `e`/`/`/`Esc`、空查询与空结果、卡片属性展示。
- 并发与崩溃恢复：`collections` 并发新建 8 个合集不丢项、等待清单锁；`cli_daemon_runs_vaults_concurrently` 验证慢库阻塞时快库仍先完成；`cli_daemon_once_skips_vault_locked_by_another_daemon` 用 `release` 文件确定性验证锁竞争；LSP 假 server 崩溃自动重启后新 server 诊断到达、多次重启失败后仍清旧诊断并只警告一次。
- 语言服务器（`notee lsp`）：单元测试（URI 编解码含中文/空格、UTF-16 位置换算含 emoji、全部诊断行范围、未闭合 `@py`、补全指令/键/值/列表/引号/排序、协议消息分帧往返；`py_code_flags` 含 fence/未闭合/BOM/`@end` 规则；虚拟文档与注入 `@input`/`@query` 类型、关键字/保留名跳过、文件头位置映射指令行/丢弃、非代码行诊断过滤与跨行截断、hover/definition/completion/resolve/diagnostics 映射）；集成测试（真实子进程走 `--root`/`rootUri` 两种库根，initialize 能力、未知请求 `-32601`、didOpen/didChange/didSave/didClose 诊断与清空、多条错误、hover 指令/链接/断链、definition 文件名/标题锚点/本地标题/断链、completion 键/collection 值含显式空合集/sort、跨 buffer 未保存 overlay 的标题定义、shutdown/exit；真实 basedpyright 下 `@py` 的合并诊断、`@input`/`@query`/`__note__` hover（`_NoteeNote`）、补全 `upper` 与 resolve、definition 映射回笔记行、注入变量/TypedDict 字段定义映射到指令行、重复 `didOpen` 保留诊断、`references` 返回 `-32601`、未闭合括号诊断不落到正文行、修好后诊断清空；`NOTEE_PY_LSP=""` 降级与只警告一次；假 Python server 崩溃清理旧诊断并警告；假挂起 server 不阻塞 NoteE hover）；nvim headless（`lsp_headless.lua`）验证自动 attach、实时诊断更新/清空、hover/definition/completion 与第二个 buffer 复用客户端，以及 `lsp_active*` 在指令行/`@py` 代码行/fence/正文/未闭合块/BOM 指令行的语义和 `@py` 内真实 Python hover/completion（异步启动后轮询就绪）。
- nvim 插件（`nvim/tests/headless.lua`、`nvim/tests/run_headless.lua`、`nvim/tests/complete_headless.lua`、`nvim/tests/lsp_headless.lua`、`nvim/tests/syntax_headless.lua`）：链接解析（经 Rust `notee links`：文件名优先/标题兜底/歧义/缺失/本地标题）、extmark 高亮、`<CR>` 跳转与标题锚点、`n` 新建（不归类/已有合集/新建合集、`@property` 写入与跳转行号）、反向链接浮窗与 `<CR>` 跳转（含路径/行号/提示高亮）；`link_stats` 统计与 `open_stats` 浮窗（含标题/合集/坏链/警告/提示高亮）；未保存 buffer overlay 链接/本地标题/坏链与不污染磁盘索引；命令 `NoteeRun`/`NoteeCheck`/`NoteeClear`、输出分屏、语法错误 quickfix、`ce`/`ck`/`co`/`links`/`ns` 缩写注册与输出面板分段高亮；补全上下文解析、文件名候选与重名目录提示、已有 `]]`/锚点保留、标题候选与当前笔记标题、空格归一化、自动补 `]]` 标记、blink adapter 返回值；`line_links` 与 marksman 诊断过滤（只过滤已解析链接的误报，坏链保留）、marksman 适配器幂等包装；`required_inputs`/`inspect` 消费 CLI JSON、无 blink 时不安装插入键位、blink 适配器无 blink 降级与默认保守开关、`integration.complete`/`integration.markdown_handlers`、`LspAttach` 后两层 schedule 重挂且 `CursorMoved` 不再重挂键位；LSP 自动启动与实时诊断/hover/definition/completion；`:NoteeSearch` 覆盖悬浮结果（命中行/仅元数据命中/正则与合集过滤/未知选项报错）、`<CR>` 跳到命中行并关闭浮窗、quickfix 标题与条目、无参数输入提示与 `q` 关闭、`NoteeSearch` 命令参数转发、`:ns` 缩写 feedkeys 调用、浮窗分段高亮（路径/行号/命中词/元数据/底部提示）；语法高亮与 render-markdown 适配。真实终端里的 `:ce`/`:ck`/`:co`、输入提示、补全菜单与 Tab 接受、↑/↓ 只选不写、marksman 误报消失、LazyVim 键位和 tmux 交互另做手动验证（2026-12-28 已用真实 LazyVim + blink + tmux 验证 `@py` 内补全/`K` hover/`gd`/诊断出现与消失/未闭合 `@py` 补全/正文不弹）。
- Rust TUI / quick（`cargo test --workspace`）：TUI 纯函数（宽度截断、预览提取、阅读器换行/标题滚动、语法高亮分类与样式优先级、合集 tab 宽行全显示/窄行围绕当前合集滚动/超长名截断）；`run_terminal` 清理（正常返回与 panic 取消展开时都会调用，且 panic 后恢复原 panic hook）；工作区登记表读写/去重/排序、`prepare_workspace`（缺目录/缺标记/非目录）、`mark_used`/`remove_workspace`、计数；恢复上次合集（含未收纳）、`t` 触发器浮层（排序、刷新、空库、打开对应笔记、阅读器内可用）、`w` 键与阅读器优先级、选择页导航/退出/`a` 输入校验、`n` 输入新建笔记（当前合集/未收纳/空标题报错/取消）、`c` 输入创建合集（空合集持久化与重开保留、清单写入、空合集内新建笔记、同名切换、空名/保留名报错、损坏清单状态与弹窗错误）、`e` 编辑（列表/阅读器返回当前笔记路径、空合集无动作、`Session::after_edit` 成功重载/失败报错）、编辑后重载（内容刷新、保留滚动与选中、阅读器/列表删除笔记提示、解析失败关闭阅读器或显示警告）、`Session` 打开库/新建并登记工作区/切回工作区/持久化上次合集、`cwd-file` 写入；`note_file` 合集写入与重名唯一化；quick 草稿标题与文件名清洗（跳过 `@` 指令）、`@property` 写入与保留已有合集、同名唯一化、空草稿拒绝、工作区→合集选择流程与跳过保留草稿、非交互终端下 `quick` 明确报错且不改动草稿；tmux 手动验证工作区选择页、`w`/`Esc` 切换、恢复上次合集、触发器浮层、全局 TUI 启动、合集切换、阅读器滚动/语法高亮、`e` 调起 `$EDITOR` 编辑后自动刷新/错误恢复、当前终端内的 `quick` 编辑/自动保存/退出后选工作区与合集流程、用户自身 nvim 配置加载与自动保存。playground `welcome.md` 为全部功能的「操作 / 预期」用例手册（含定时触发与历史用例）。
- v0.4 手动验证：playground 中实际运行 `notee triggers`、临时 `notee daemon --root`、`notee history`；主库 systemd 用户服务 `notee-daemon.service` 启动并检查日志与 `triggers` 心跳；`trigger-demo` 按分钟触发与历史追加。

提交前检查：直接运行 `./scripts/check.sh`（依次执行 `cargo fmt --all -- --check`、`cargo clippy --workspace --all-targets -- -D warnings`、`cargo test --workspace`、`cargo build --workspace` 以及下面的 headless 测试）。手动分步执行：

```bash
nvim --headless -u NONE --cmd 'set rtp+=./nvim' -l nvim/tests/headless.lua
nvim --headless -u NONE --cmd 'set rtp+=./nvim' -l nvim/tests/run_headless.lua
nvim --headless -u NONE --cmd 'set rtp+=./nvim' -l nvim/tests/complete_headless.lua
nvim --headless -u NONE --cmd 'set rtp+=./nvim' -l nvim/tests/lsp_headless.lua
```
