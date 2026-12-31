# NoteE 设计文档

> 状态：v0.1（core + CLI）、v0.2 nvim 插件、v0.3 ratatui TUI / 随手记、v0.4 `@trigger` 调度 daemon / 执行历史已实现；另有提醒、LSP、自定义属性/全文搜索、稳定性与重构等增补。SQLite 放在后续版本。
>
> 显示名 NoteE，命令与 crate 名 `notee`。本文件只记录**当前成立的设计与不变量**；用法入口见 [README.md](README.md)，逐次实现记录见 [docs/history.md](docs/history.md)，路线图见 [docs/roadmap.md](docs/roadmap.md)，测试矩阵见 [docs/testing.md](docs/testing.md)。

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
- 命名空间包含 `__name__ == "__main__"`、`__file__ == <笔记绝对路径>`、`__note__`（当前笔记的 `title`/`collection`/`tags`/`properties`/`path`），以及 `@input` / `@query` / `@depends` 注入的变量。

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
- 变量名必须是 ASCII 标识符，不能是 Python 关键字或 `__name__`/`__file__`/`__note__`（运行时会注入这些名字），也不能与任何 `@query` 或 `@depends` 变量重名；违规在解析期报错。
- CLI 用 `--input name=value` 提供/覆盖；缺失必填输入或出现未声明输入都报错。
- 将来的 nvim/TUI 在缺省时弹输入框；被 `@trigger` 调度的笔记必须给出默认值（v0.4 实现）。

#### `@depends`

- [`@depends var = [[笔记|显示名]]`](docs/cli.md#单篇笔记依赖) 读取一篇磁盘上的完整 Markdown，注入一个 `QueryResultNote` 字典。链接按文件名、标题的顺序解析。沿用 `@input` 的变量规则。拒绝锚点、自引用、重复文件、歧义和扫描不完整的库。
- 运行前用 `--bind var=相对路径` 或编辑器确认，成功快照记录库根摘要、变量、目标名、路径和注入内容摘要。首次使用和更换目标都要确认，预览缓存丢失也需再次确认。
- 必须有 `@py`，禁止 `@trigger`。仅手动执行下游。`@output` 在执行前和写出前都检查上游路径。脚本本身仍以当前用户权限执行。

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
- 每次定时触发后 daemon 都会自动发桌面通知（无需任何指令，见 [docs/history.md](docs/history.md) §7.3）。
- 从未匹配过的 cron（如 2 月 31 日）不会触发；`triggers` 中状态为 `never`。搜索下次运行时间最多向后看 9 年（覆盖 2 月 29 日的最长间隔）。
- v0.4 起由 `notee daemon` 调度（见 [docs/history.md](docs/history.md) §7.3）；解析与校验仍在解析器阶段完成。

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
  → 核对 @depends 并执行 @query（如有），从同一份库快照生成变量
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
- 含 `@py` 的手动和定时运行在 `.state/rendered/v1/<相对路径 SHA-256>.cache` 记录上次成功输出和最近一次尝试。分别限制输出与错误为 16 KiB。输入按执行时实际使用的内容求摘要，不另存参数原值和查询正文。只在开始和结束时短暂加锁并原子替换，较早启动的任务不能覆盖新预览。缓存写入失败只告警。
- [`notee preview`](docs/cli.md) 只读核对，涉及 `@query` 或 `@depends` 时重新扫描，扫描不完整或缺必填参数时标为尚未核对。TUI 和 Neovim 先展示旧结果再异步核对，仍由用户或既有定时任务发起运行。
- `.state/` 不参与笔记扫描和 `@query`。
- 库根解析优先级：`--root DIR`（必须存在且包含笔记）→ 笔记祖先中含 `.notee` 标记的最近目录 → 笔记所在目录。
- v0.1 不使用 SQLite；v0.4 也暂不引入（JSON/JSONL + `.state/vault-index.json` 解析缓存足够，数据量小）。之后若引入，SQLite 只能是可随时删除并重建的索引/缓存，不能成为事实来源。

## 5. CLI 与接口契约

CLI 命令参数、退出码、JSON 契约与内部机器接口已移至 [docs/cli.md](docs/cli.md)；核心执行模型与状态约定仍以本文件 §3、§4 为准。

## 6. 安全模型

- v0.1 明确采用**受信任代码**模型：笔记里的 Python 以当前用户权限运行，和 Makefile/npm scripts 同级。cwd、环境变量、`@output` 相对路径限制都只是**便利与防误操作**，不是安全隔离；不要用它运行不受信任的笔记。
- 超时是可靠性保护，不是安全边界。
- 不做半吊子的“写文件/联网需确认”（容易绕过、给人假安全感）。
- 将来如果加沙箱或权限系统，会使用真实的 OS 机制（Linux 上如 bwrap/Landlock/seccomp）并单独设计声明与确认流程。
- 2026-12-28 补：手动运行是显式触发；但启用 `notee daemon` 就等于把已登记工作区里带 `@trigger`（且所有 `@input` 都有默认值）的笔记交给它定时自动执行，网络/文件/子进程都不受限。因此只应登记完全信任的目录（`notee workspace add`、`notee tui --root DIR`、TUI 工作区选择页 `a` 与 `quick` 收纳都会自动登记）；别人发来的、下载的、同步盘里来源不明的笔记不要放进已登记库。目前没有按工作区/按笔记的信任标记或武装机制，需要时再单独设计。

## 7. 编辑器与 UI 方向

已确认方向：

- **编辑和双链交互放在 nvim 插件里（v0.2）**；TUI 不自研编辑器，只负责浏览与随手记。
- nvim 插件负责：`:ce` 编译并运行、检查、查看/清除输出；双链 `[[...]]` 高亮、`Enter`/`gd` 跳转、`Ctrl+O` 返回、反向链接与未解析链接新建。具体实现见 [docs/history.md](docs/history.md) §7.1。
- **TUI（v0.3，ratatui + crossterm）**：合集总览（顶部横排合集 tab，当前合集粗下划线、其他细下划线；下方笔记卡片显示标题和预览）；只读阅读器（Markdown/Python 语法高亮）；随手记（当前终端内用你的 nvim 写草稿，退出编辑器后在同一终端弹合集选择；可新建合集；`Esc` 可跳过，草稿不丢）；支持“未收纳/Inbox”。
- **TUI 实现（v0.3，2026-12-23 已实现）**：见 [docs/history.md](docs/history.md) §7.2。
- **索引（v0.2/v0.3）**：v0.2 先用 Lua 内存索引；v0.3 起 Rust 核心 `Vault::load` 带 `.state/vault-index.json` 落盘解析缓存；2026-12-24 起 nvim 也改为消费 `notee links --json`（5 秒内存缓存、写盘/改名/删除失效，当前 buffer 用 `--stdin-note` overlay），Lua 侧不再维护第二套索引/解析器（见 [docs/history.md](docs/history.md) §7.5）。SQLite 仍作为可丢弃缓存后置。
- **触发器（v0.4）**：`notee daemon` 常驻调度（普通前台进程，不依赖特定 init/桌面环境；systemd user service 只是仓库提供的可选模板）；不生成 systemd timer；解析 `@trigger` 的既有三种形式；调度运行与手动运行共用执行链路与状态文件。
- **不做独立模板系统**：模板需求直接用「模板合集 + 普通笔记」实现——建一个放模板笔记的合集，用 `@property`/`tag`/`@query` 组织；新建时复制一篇再改 `collection` 即可，属性、标签、搜索、双链全部照常复用；需要动态填充时用 `@query` + `@py` 从模板笔记生成，不另造槽位/占位符语法，也不撑大解析器。
- **AI 接口**：v0.1 已有 `--json` 与退出码；AI 会话 JSON 协议等有需要时再做。AI 只生成/修改文件，执行权留给用户。

> §7.1–§7.20 的逐次实现记录已移至 [docs/history.md](docs/history.md)。

## 8. 路线图

当前重点、已完成迭代、候选方向与明确不做的事项见 [docs/roadmap.md](docs/roadmap.md)；候选设计分析见 [docs/analysis/](docs/analysis/)。

## 9. 测试

完整测试矩阵见 [docs/testing.md](docs/testing.md)；提交前运行 [`scripts/check.sh`](scripts/check.sh)。
