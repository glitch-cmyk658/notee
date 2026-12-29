# NoteE

> 本地 Markdown 笔记工作台：收集、整理、查询、执行、提醒和定时任务都围绕同一个纯文本笔记库展开。
>
> 设计取向是“轻量化”：专注于 Markdown，正文就是正文，只有显式标出的 `@py ... @end` 块是程序；索引、状态和历史都是可删除重建的派生数据。
>
> 当前状态：**v0.1（core + CLI）+ v0.2 nvim 插件 + v0.3 ratatui TUI / 随手记 + v0.4 `@trigger` 调度 daemon / 桌面通知 / 执行历史 + 一行提醒 `notee remind` + LSP 实时语法检查 + `@py` Python 补全（basedpyright 代理）+ 自定义属性 / `@query` 条件排序 / 全文搜索**。显示名 **NoteE**，命令与包名 `notee`。个人项目，Linux 是主要目标平台，功能与接口仍在演进。

## 它是什么

NoteE 是一个以本地 Markdown 库为中心的轻量工作台：

- **一个库，多种入口**：CLI、TUI、nvim 插件、`notee lsp`、`notee daemon` 和 `notee remind` 共用同一套 Rust 解析/索引/执行核心和同一份笔记数据，不是几个互不相干的工具拼在一起。
- **收集与整理**：TUI 里按合集浏览、阅读、新建、编辑笔记和合集，按 `/` 全文搜索；`notee search` 跨所有登记工作区全文搜索（支持正则与合集/标签/属性过滤），nvim 里 `:NoteeSearch` 在当前库搜索并弹出结果浮窗/quickfix；`notee quick` 随手记；`[[双链]]` 支持高亮、跳转、反向链接和输入补全。合集默认由笔记里的 `@property collection` 决定，从 TUI 创建的空合集单独记在库根 `.notee-collections.json`。
- **查询与执行**：`@query` 按合集/标签/自定义属性筛选并排序笔记，再注入 Python；`@py ... @end` 块整篇先编译、再在同一 Python 命名空间里按顺序执行一次。正文默认不参与执行，结果不写回正文，stdout/stderr 和状态记录在 `.state/`，`@output` 可选把 stdout 导出到文件。
- **调度与提醒**：`@trigger` 交给 `notee daemon` 按本地时间执行并发出桌面通知，睡眠/停机错过会补发；`notee remind` 提供不依赖笔记库的一行提醒。
- **编辑器与语言支持**：nvim 插件提供 `:ce`/`:ck`/`:co`、双链跳转/反链/统计、`:NoteeSearch` 全文搜索、NoteE 感知的语法高亮（指令/字符串/数字 + `@py` 内 Python treesitter 高亮）；`notee lsp` 提供实时 NoteE 语法诊断、指令补全、hover 和双链跳转，并代理 basedpyright/pyright 为 `@py` 块提供补全、hover、跳转和实时诊断。
- **纯文本与派生数据**：笔记是普通 Markdown 文件，合集、标签、自定义属性、查询、输入、输出、触发都写在笔记里；索引、运行状态、历史、锁和心跳都在 `.state/`，属于可重建的派生数据。

完整设计见 [DESIGN.md](DESIGN.md)，全部文档见下方[文档导航](#文档导航)。

## 文档导航

| 文档 | 内容 |
|---|---|
| [DESIGN.md](DESIGN.md) | 架构、核心模型、语法、执行链路、状态模型与安全边界 |
| [docs/cli.md](docs/cli.md) | 完整 CLI 参考、退出码、JSON 契约与内部机器接口 |
| [docs/tui.md](docs/tui.md) | TUI、阅读器、全文搜索与 `notee quick` |
| [docs/nvim.md](docs/nvim.md) | nvim 插件、宿主配置 API 与 `notee lsp` |
| [docs/daemon.md](docs/daemon.md) | `@trigger`、daemon、执行历史与 `notee remind` |
| [docs/roadmap.md](docs/roadmap.md) | 已完成版本、下一步、候选方向与明确不做 |
| [docs/history.md](docs/history.md) | 逐次迭代与实现细节记录（原 DESIGN §7.1–§7.20） |
| [docs/testing.md](docs/testing.md) | 测试矩阵与一键检查 |
| [docs/analysis/reactive-links.md](docs/analysis/reactive-links.md) | 响应式上下游 + 双链绑定依赖的候选设计（未排期） |
| [docs/analysis/candidates.md](docs/analysis/candidates.md) | 其他候选方向与实现/运行成本（未排期） |
| [docs/analysis/performance.md](docs/analysis/performance.md) | 二进制、内存与 `.state` 磁盘占用的实测基线和估算 |

## 快速开始

需要 Rust stable 和 `python3`（`--python` 可换解释器）。平台与依赖说明：

- **Linux 是主要目标平台**：`run`/`check` 超时会杀掉整个子进程组；其他 Unix 同样走进程组；非 Unix（例如 Windows）超时只杀直接子进程，它派生的孙进程可能继续存活。
- **不依赖桌面环境或终端模拟器**：NoteE 不调用窗口管理器/桌面环境的接口，也不硬编码某个终端模拟器；`tui`、`quick`、`daemon` 只要求普通 Linux 终端。`quick` 使用 `nvim`（`NOTEE_NVIM` 可覆盖）。桌面快捷键和浮窗规则由用户在自己的桌面环境里用惯用的终端包一层，属于可选集成，不是运行依赖。
- **输出用临时文件捕获，不走管道**：笔记里的 `subprocess.Popen(...)` 即使启动了继承 stdout/stderr 的后台进程，Python 主体退出后 `notee run` 也会正常返回，不会被占用管道的孙进程卡住；除超时外不会主动清理这类后台进程。
- **桌面通知**：`@trigger` 和 `notee remind` 通过 `notify-send`（libnotify）发通知，需要系统有 `notify-send` 和正在运行的通知服务（Noctalia 等）；缺失时 `@trigger` 静默跳过（`notee run --notify` 会提示失败），`remind` 不吞提醒而是下一分钟重试并告警。通知内容会发到桌面，锁屏时也可能显示，提醒内容属于个人数据。
- **nvim 插件**需要 Neovim 0.10+（使用 `vim.system`），并且 `notee` 在 PATH 中；双链补全依赖 blink.cmp，没装时插件不会接管插入模式键位；blink 相关键位和自动弹菜单默认关闭（`complete_keymaps = false`、`complete_auto_show = false`），需要时在 `setup()` 里显式打开（见 [docs/nvim.md](docs/nvim.md)）。marksman、render-markdown.nvim 都是可选的：相关私有 API 调用集中在 `notee/adapters/`，没装或内部接口变化时自动降级；marksman 误报过滤兼容层可用 `setup({ marksman_filter = false })` 关闭。库内笔记的实时语法检查由插件自动启动的 `notee lsp`（同一个二进制，无额外依赖）提供，可用 `setup({ lsp = false })` 关闭。**`@py` 的 Python 补全、hover、跳转和实时诊断**由 `notee lsp` 内部代理 basedpyright（优先探测 `basedpyright-langserver`，其次 `pyright-langserver`；`uv tool install basedpyright` 一条命令装好）；没装时保持原有 NoteE 功能并提示一次，可用 `NOTEE_PY_LSP` 覆盖命令或设为空串禁用。`@py` 语法高亮用 Python treesitter（缺 parser/query 时自动降级只高亮指令）；如果用了 render-markdown 一类的渲染插件，请把它渲染视图的 `conceallevel` 设为 2（`win_options = { conceallevel = { rendered = 2 } }`），`conceallevel=3` 会隐藏被还原的括号/下划线等字符，并挂上 `custom_handlers = require("notee.integration").markdown_handlers()` 避免 `@py` 块内顶格 `#` 被当成标题。
- **笔记库索引缓存**在 `.state/vault-index.json`，由 Rust 核心统一解析；按文件大小 + mtime + ctime（Unix）校验，删除、损坏或版本过旧会自动重建，缓存写入失败不影响笔记库读取。万一在保留 mtime 的备份/恢复或粗粒度时间戳介质上遇到陈旧结果，删掉该文件即可重建。

```bash
cargo build --release

./target/release/notee check examples/hello.md
./target/release/notee run examples/hello.md
```

## 安全模型（受信任代码）

NoteE 里的 Python 以你当前用户权限运行，没有沙箱；`@output` 路径限制和 `--timeout` 只是防误操作与可靠性保护，不是安全边界。手动 `notee run` / nvim `:ce` 是显式触发，但**启用 `notee daemon` 就等于把已登记工作区里带 `@trigger` 且所有 `@input` 都有默认值的笔记交给它定时自动执行**（网络、文件、子进程都不受限）。

所以只把你完全信任的目录登记成工作区：`notee workspace add`、`notee tui --root DIR`、TUI 工作区选择页的 `a` 和 `quick` 收纳都会自动登记。别人发来的、网上下载的或同步盘里来源不明的笔记，不要放进已登记库，也不要用 `notee tui --root DIR` 打开（会自动登记）；目前没有按工作区或按笔记的“信任标记/武装”机制。

一个笔记长这样：

````markdown
# 待办汇总

这段普通正文不会参与编译。从工作合集里拉出代办笔记：

@property collection="笔记" tag="示例" status="doing"
@input who="world"
@query todos = collection="工作" tag="代办","其他" status!="done" sort=-priority
@output out/todos.md

@py
for todo in todos:
    print(f"- {todo['title']}")
@end

@py
print(f"generated by {who}")
@end
````

## 语法速查

| 写法 | 作用 |
|---|---|
| `@py` ... `@end` | Python 代码块；一篇笔记可以有多个，共享命名空间 |
| `@property collection="学习" tag="代办","其他" status="doing"` | 当前笔记自己的合集（单个）、标签（多个）和任意自定义 `key="value"` 属性；`collection` 与自定义键重复时后者覆盖，`tag` 累积去重 |
| `@input date` / `@input date="2026-12-23"` | 声明运行输入；无默认值为必填，`--input date=...` 传入；nvim `:ce` 通过 `notee inspect --json` 读取必填项 |
| `@query todos = collection="工作" tag="代办","其他" priority>="P2" status!="done" sort=-priority` | 查询笔记库并注入为变量；`todos` 是 `list[dict]` |
| `@trigger at 21:30` / `every day 21:30` / `cron="30 21 * * *"` | 定时声明；`notee daemon` 按本地时间调度，被调度笔记的 `@input` 必须有默认值 |
| `@output result.md` | 运行成功时把 stdout 原子写入该文件（相对笔记目录，不能含 `..`；父目录解析符号链接后仍须在库内） |

规则要点：

- 指令从行首第 0 列开始；行首 `\@` 转义为普通正文；未知 `@xxx` 是编译错误。
- Markdown 围栏代码块（三个反引号或三个波浪线）里的 `@...` 示例不解析。
- 参数用空白分词；值含空格用双引号；多值用逗号（`tag="a","b"`）。
- `@input` / `@query` 的变量名必须是 ASCII 标识符，不能是 Python 关键字或 `__name__`/`__file__`/`__note__`，且两者不能重名（解析期报错，不会静默覆盖）。
- 合集/标签/属性条件：不同条件之间 AND，同一字段多值之间 OR；排除当前笔记。属性条件支持 `key="v"`、`key!="v"`、`key>"v"`、`key>="v"`、`key<"v"`、`key<="v"`（缺该属性的笔记不匹配，含 `!=`）；自定义属性键是 ASCII 标识符（字母或 `_` 开头，后接字母/数字/`_`/`-`），`collection`/`tag`/`sort` 保留；值一律字符串。
- 自定义属性比较顺序：默认两边都是数字时按数字比较，否则按字符串；库根 `.notee-properties.json` 可给枚举属性声明顺序（`{"version":1,"orders":{"priority":["P3","P2","P1"]}}`，数组从小到大，未知值排在声明值之后）。排序支持 `sort=key` / `sort=-key`，没有该属性的笔记总排在最后。
- `@query` 结果字段：`title`、`text`、`collection`、`tags`、`properties`（`dict[str, str]`）、`path`。
- `__note__`：运行时注入的当前笔记自身属性，字段 `title`、`collection`、`tags`、`properties`（`dict[str, str]`）、`path`（不含正文；正文可用 `__file__` 打开）。
- `@py` 块内的报错会定位回原笔记文件与行号；语法错误发生在任意块时，所有块都不会执行。

## 常用命令

```text
notee                         # 打开 TUI（等同 notee tui）
notee tui [--root DIR]        # 工作区选择页 / 合集总览 / 只读阅读器
notee quick [--root DIR]      # 在当前终端用 nvim 写随手记，退出后选工作区与合集
notee run <note.md> [--input KEY=VALUE ...] [--notify]
notee check <note.md>         # 只做语法检查，不执行
notee search QUERY... [--regex] [--collection NAME] [--tag TAG] [--property KEY=VALUE]
notee triggers                # @trigger 状态、下次运行与 daemon 心跳
notee history [--limit N]     # 最近执行记录
notee daemon                  # 常驻调度 @trigger；通常交给 systemd
notee remind 17:00 内容       # 一行提醒（另有 tomorrow / daily / cancel）
notee workspace [add DIR | remove DIR]
notee lsp                     # stdio 语言服务器（nvim 插件自动启动）
```

完整参数、退出码、JSON 契约和内部机器接口见 [docs/cli.md](docs/cli.md)。

## 开发

```bash
# 一键检查：fmt + clippy + cargo test（含 JSON 契约测试）+ 构建 + 五套 nvim headless
./scripts/check.sh
```

也可以手动分步执行（nvim 测试会自动优先使用 `target/debug/notee`）：

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo build --workspace
nvim --headless -u NONE --cmd 'set rtp+=./nvim' -l nvim/tests/headless.lua
nvim --headless -u NONE --cmd 'set rtp+=./nvim' -l nvim/tests/run_headless.lua
nvim --headless -u NONE --cmd 'set rtp+=./nvim' -l nvim/tests/complete_headless.lua
nvim --headless -u NONE --cmd 'set rtp+=./nvim' -l nvim/tests/lsp_headless.lua
```

## License

MIT OR Apache-2.0
