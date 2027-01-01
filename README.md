# <img src="packaging/notee.svg" width="40" height="40" align="absmiddle" alt=""> NoteE

**简体中文** · [English](README.en.md)

**让你的 Markdown 笔记自己干活。**

![NoteE 桌面演示：浏览任务，在 Neovim 中标记完成，再运行看板查看剩余待办。](docs/assets/desktop.gif)

*在 niri + Ghostty 中实录。用 Neovim 的 `:ce` 运行看板，最后的桌面通知由 `notee run board.md --notify` 单独触发。*

你在几篇笔记里分别记了要做的事。每天早上，打开哪一篇才能知道今天先做什么？

在 NoteE 里，你可以写一篇[汇总笔记](examples/tasks/board.md)，让它找出所有未完成的任务，按优先级排好。以后只改各自的任务笔记，重新运行就能得到最新清单。

```markdown
# 今天先做什么？

@query tasks = collection="任务" status!="done" sort=-priority

@py
print(f"还有 {len(tasks)} 项待办")
for task in tasks:
    print(f"- {task['title']}")
@end
```

用仓库里的[三篇任务笔记](examples/tasks/)运行，结果是：

```text
还有 2 项待办
- 录制演示
- 发布新版本
```

NoteE 是一个面向 Linux 的本地 Markdown 笔记工具。你可以用任何编辑器写笔记，在终端里搜索、浏览和运行，也可以直接在 Neovim 里操作。普通正文照常写，只有 `@py` 和 `@end` 之间的代码会交给 Python。

[快速开始](#快速开始) · [安装与卸载](#linux-安装与卸载) · [语法速查](#语法速查) · [常用命令](#常用命令) · [文档导航](#文档导航)

## 快速开始

![在终端写下任务，运行 NoteE 汇总两项待办，将其中一项标为完成后再次运行，清单只剩一项。](docs/assets/tasks.gif)

Linux x86_64 用户可先查看[预编译安装包](#预编译安装包)。如果还没有发布对应版本，请按下面的源码方式安装。

在 Linux 上准备好 Git、Bash、Rust stable 和 Python 3.9+。下面的命令会从源码构建并安装到 `~/.local`，无需 sudo，也不会启动后台服务。

> **只运行你信任的笔记。** Python 以当前用户权限执行，没有沙箱。`check` 只检查语法，无法判断代码是否安全。启用定时任务前请阅读[安全模型](#安全模型)。

```bash
git clone https://github.com/glitch-cmyk658/notee.git
cd notee
./install.sh
export PATH="$HOME/.local/bin:$PATH"
cd ..
notee demo --lang zh-CN
```

`notee demo` 会在当前目录新建 `notee-demo/`，写入三篇任务笔记和一篇看板，立即用 Python 运行内置看板（[中文](examples/tasks/board.md) / [English](examples/tasks-en/board.md)）。你会看到两项待办。示例库不会登记到工作区，也不会启动后台服务。建议在个人笔记库外试用。

终端界面、示例、常用命令和桌面通知默认跟随系统语言，中文环境生成中文笔记，其他环境生成英文笔记。上面的 `--lang zh-CN` 让本次演示使用中文。用 `notee --lang zh-CN` 或 `notee --lang en` 打开指定语言的界面，也可以在[全局配置](docs/settings.md#语言)里指定语言。

已有同名文件或目录时，命令会停止，保留你的修改。要重新计算，请确认看板代码可信后运行 `notee run notee-demo/board.md`。

只想试跑？在仓库根目录执行 `cargo run --locked -p notee -- demo --lang zh-CN` 即可，无需安装。

### 完成一项任务

打开 [`notee-demo/demo.md`](examples/tasks/demo.md)，你会看到：

```markdown
# 录制演示

@property collection="任务" status="todo" priority="3"
```

把 `status="todo"` 改成 `status="done"` 并保存。使用当前源码版时，先运行 `notee preview notee-demo/board.md`，会看到上次结果和“已过期”提示。TUI 阅读器和 Neovim 的 `:NoteePreview` 也能查看预览。查看预览不会运行 Python。

运行 `notee run notee-demo/board.md` 重新计算。

```text
还有 1 项待办
- 发布新版本
```

`@property` 记录这篇笔记的属性，`@query` 把匹配的笔记交给 Python。这里的数字越大，优先级越高。运行结果显示在终端，原笔记保持不变。

### 换成你自己的工作流

- **每天早上看待办**。在汇总笔记里单独写一行 `@trigger every day 08:00`，按[调度指南](docs/daemon.md)配置工作区和 daemon。桌面通知会显示输出的第一条非空行，比如“还有 2 项待办”。
- **接着上次的工作做**。让 AI 把交接记录写成 Markdown，标上 `@property collection="交接"`。用 `@query notes = collection="交接" sort=-mtime` 取出最近修改的记录，再用 Python 打印标题。下次运行时，新记录就会出现在列表里。
- **在阅读器里运行笔记**。按 [`R` 填写参数](docs/tui.md#运行当前笔记)，核对路径后按 `y` 运行，在弹窗里查看结果。Python 没有沙箱，只运行你信任的笔记。
- **查看今天要做的事**。给笔记写上 `@property status="todo" due="2026-12-30"`。在合集列表按 `A` 查看逾期和今天到期的任务，按 `→` 查看[全部待办](docs/tui.md#今日与待办)。
- **查找需要更新的报告**。在合集列表按 `P` 打开[过期报告中心](docs/tui.md#过期报告中心)，查看变化原因，按 `Enter` 阅读报告。
- **随手记下想法**。用 [`notee quick`](docs/tui.md) 在 Neovim 里写，退出时再选合集。之后用 `notee` 打开终端界面，按 `/` 全文搜索，也可以输入 [`status:todo` 按自定义属性筛选](docs/tui.md#按属性搜索)，或在 [Neovim](docs/nvim.md) 里用 `:NoteeSearch` 搜索、用 `[[双链]]` 跳转。

## Linux 安装与卸载

### Arch Linux（x86_64）

目前尚未发布到 AUR。发布后可用 `paru -S notee-bin` 安装预编译版，或用 `paru -S notee` 从源码编译，二选一。

现在可以在仓库根目录用 Rust、Python 和 Arch 的 `base-devel` 构建本地包。第一条命令会编译当前工作区并生成两份 PKGBUILD。第二条命令用刚编译的二进制文件打包并安装。

```bash
./scripts/arch.sh
(cd target/arch/local/notee-bin && makepkg -Cfsi)
```

要测试源码包，把第二条命令中的 `notee-bin` 换成 `notee`。两种包均安装到 `/usr`，包含桌面入口、图标、Neovim 插件和默认未启用的 systemd 用户服务。若之前用 `install.sh` 安装过，请先按原安装方式卸载，避免旧版本优先加载。用 `paru -R notee-bin` 或 `paru -R notee` 卸载对应的 Arch 包。

### 预编译安装包

从 [GitHub Releases](https://github.com/glitch-cmyk658/notee/releases) 下载同一版本的 `linux-x86_64.tar.gz` 和 `.tar.gz.sha256` 两个附件，放在空目录里。适用于 Linux x86_64（在 Ubuntu 24.04 上构建，使用 glibc），需要 Bash 和 Python 3.9+，无需 Rust。旧系统或其他架构请从源码安装。

以下以 `v0.1.1` 为例，按下载的版本修改第一行。校验失败请停止安装。校验和能检查下载是否损坏，请同时确认文件来自官方仓库。

```bash
pkg=notee-v0.1.1-linux-x86_64
sha256sum -c "$pkg.tar.gz.sha256" &&
  tar -xzf "$pkg.tar.gz" &&
  cd "$pkg" &&
  ./install.sh
```

安装成功后，回到解压目录的上一级，运行[快速开始](#快速开始)里的演示。请先阅读[内置看板](examples/tasks/board.md)，只运行可信代码。

```bash
export PATH="$HOME/.local/bin:$PATH"
cd ..
notee demo --lang zh-CN
```

### 安装选项

在可信的源码目录或解压目录中以普通用户运行。源码构建另需 Rust stable。默认安装到 `~/.local`，包含 `bin/notee`、桌面菜单入口（在终端打开 TUI）和图标。请确保 `~/.local/bin` 在 PATH 中。以下示例按需选择。

```bash
./install.sh --dry-run           # 预览并检查冲突，不构建、不写文件
./install.sh                     # 用户级安装或升级
./install.sh --nvim              # 另装 Neovim 原生包
./install.sh --daemon            # 另装 systemd 用户服务文件
./install.sh --all               # 同时包含上述两个可选组件
./install.sh --system --all      # /usr/local，构建后使用 sudo 写入
./install.sh --uninstall         # 卸载用户级安装
./install.sh --system --uninstall
```

- 安装器默认先读取全局设置中的 `language`，再按系统语言选择。用 `--lang zh-CN` 或 `--lang en` 指定本次安装的语言，`--lang auto` 跳过配置，直接跟随系统语言。
- 已有构建可加 `--binary ./target/release/notee`。打包时可指定绝对路径 `DESTDIR` 暂存文件，此时不调用 sudo。安装路径采用 Linux 默认目录，自定义 XDG 数据目录时需确保相应的 `share` 在搜索路径中。
- 再次安装会保留之前选装的组件。脚本依据安装前缀下的 `share/notee/install.json` 校验文件。遇到同名外部文件、软链接或本地修改会停止，请先检查并移走冲突项。卸载保留笔记、配置、运行数据和空目录。
- `--nvim` 安装到 `share/nvim/site/pack/notee/start/notee`。在自己的 nvim 配置里调用 `require("notee").setup()`，脚本不修改配置。已通过插件管理器加载时跳过该选项。
- `--daemon` 只放置用户单元。确认所有登记库都可信后，才考虑执行 `systemctl --user daemon-reload` 和 `systemctl --user enable --now notee-daemon.service`。已启用的服务升级后可手动重启，卸载前请先 `systemctl --user disable --now notee-daemon.service`，卸载后再 reload。详见 [daemon 文档](docs/daemon.md)。

<details>
<summary>平台差异、可选依赖与索引缓存</summary>

运行 Python 时可用 `--python` 指定解释器。

- **Linux 是主要目标平台**：`run`/`check` 超时会杀掉整个子进程组；其他 Unix 同样走进程组；非 Unix（例如 Windows）超时只杀直接子进程，它派生的孙进程可能继续存活。
- **不依赖桌面环境或终端模拟器**：NoteE 不调用窗口管理器/桌面环境的接口，也不硬编码某个终端模拟器；`tui`、`quick`、`daemon` 只要求普通 Linux 终端。`quick` 使用 `nvim`（`NOTEE_NVIM` 可覆盖）。桌面快捷键和浮窗规则由用户在自己的桌面环境里用惯用的终端包一层，属于可选集成，不是运行依赖。
- **输出用临时文件捕获，不走管道**：笔记里的 `subprocess.Popen(...)` 即使启动了继承 stdout/stderr 的后台进程，Python 主体退出后 `notee run` 也会正常返回，不会被占用管道的孙进程卡住；除超时外不会主动清理这类后台进程。
- **桌面通知**：`@trigger` 和 `notee remind` 通过 `notify-send`（libnotify）发通知，需要系统有 `notify-send` 和正在运行的通知服务（Noctalia 等）；缺失时 `@trigger` 静默跳过（`notee run --notify` 会提示失败），`remind` 不吞提醒而是下一分钟重试并告警。通知内容会发到桌面，锁屏时也可能显示，提醒内容属于个人数据。
- **nvim 插件**需要 Neovim 0.10+（使用 `vim.system`），并且 `notee` 在 PATH 中；双链补全依赖 blink.cmp，没装时插件不会接管插入模式键位；blink 相关键位和自动弹菜单默认关闭（`complete_keymaps = false`、`complete_auto_show = false`），需要时在 `setup()` 里显式打开（见 [docs/nvim.md](docs/nvim.md)）。marksman、render-markdown.nvim 都是可选的：相关私有 API 调用集中在 `notee/adapters/`，没装或内部接口变化时自动降级；marksman 误报过滤兼容层可用 `setup({ marksman_filter = false })` 关闭。库内笔记的实时语法检查由插件自动启动的 `notee lsp`（同一个二进制，无额外依赖）提供，可用 `setup({ lsp = false })` 关闭。**`@py` 的 Python 补全、hover、跳转和实时诊断**由 `notee lsp` 内部代理 basedpyright（优先探测 `basedpyright-langserver`，其次 `pyright-langserver`；`uv tool install basedpyright` 一条命令装好）；没装时保持原有 NoteE 功能并提示一次，可用 `NOTEE_PY_LSP` 覆盖命令或设为空串禁用。`@py` 语法高亮用 Python treesitter（缺 parser/query 时自动降级只高亮指令）；如果用了 render-markdown 一类的渲染插件，请把它渲染视图的 `conceallevel` 设为 2（`win_options = { conceallevel = { rendered = 2 } }`），`conceallevel=3` 会隐藏被还原的括号/下划线等字符，并挂上 `custom_handlers = require("notee.integration").markdown_handlers()` 避免 `@py` 块内顶格 `#` 被当成标题。
- **笔记库索引缓存**在 `.state/vault-index.json`，由 Rust 核心统一解析；按文件大小 + mtime + ctime（Unix）校验，删除、损坏或版本过旧会自动重建，缓存写入失败不影响笔记库读取。万一在保留 mtime 的备份/恢复或粗粒度时间戳介质上遇到陈旧结果，删掉该文件即可重建。

</details>

## 用户配置

用 `~/.config/notee/settings.toml` 设置语言、TUI 编辑器、快捷键、界面颜色、默认执行超时、定时笔记通知和 Python 语言服务开关。耗时较长的报表库可以在库根的 `.notee.toml` 单独加长超时。两份文件均可省略，详见[配置示例与优先级](docs/settings.md)。

## 安全模型

NoteE 里的 Python 以你当前用户权限运行，没有沙箱；`@output` 路径限制和 `--timeout` 只是防误操作与可靠性保护，不是安全边界。手动 `notee run` 和 nvim `:ce` 是显式触发，源码版 [`:NoteeRefresh`](docs/nvim.md) 保存数据笔记后运行你选中的报告，但**启用 `notee daemon` 就等于把已登记工作区里带 `@trigger` 且所有 `@input` 都有默认值的笔记交给它定时自动执行**（网络、文件、子进程都不受限）。

**用 TUI 打开笔记库会自动登记该库。** 在库根目录或其子目录运行 `notee` 或 `notee tui`，以及通过 `NOTEE_ROOT` 或 `--root DIR` 指定 TUI 打开的库，都会触发登记。使用 `notee workspace add`、在工作区选择页按 `a` 添加目录或用 `quick` 收纳笔记也会登记工作区。

只用 TUI 打开完全信任的库。不要把来源不明的下载、共享或同步笔记放进已登记的库。NoteE 不会逐个工作区或逐篇笔记再询问你是否信任。

## 语法速查

| 写法 | 作用 |
|---|---|
| `@py` ... `@end` | Python 代码块；一篇笔记可以有多个，共享命名空间 |
| `@property collection="学习" tag="代办","其他" status="doing"` | 当前笔记自己的合集（单个）、标签（多个）和任意自定义 `key="value"` 属性；`collection` 与自定义键重复时后者覆盖，`tag` 累积去重 |
| `@input date` / `@input date="2026-12-23"` | 声明运行输入；无默认值为必填，`--input date=...` 传入；nvim `:ce` 通过 `notee inspect --json` 读取必填项 |
| `@depends before = [[基线]]` | 读取整篇笔记，注入为单个 Python 字典。首次运行用 [`--bind`](docs/cli.md#单篇笔记依赖) 核对路径，当前源码版可用。 |
| `@query todos = collection="工作" tag="代办","其他" priority>="P2" status!="done" sort=-priority` | 查询笔记库并注入为变量；`todos` 是 `list[dict]` |
| `@trigger at 21:30` / `every day 21:30` / `cron="30 21 * * *"` | 定时声明；`notee daemon` 按本地时间调度，被调度笔记的 `@input` 必须有默认值 |
| `@output result.md` | 运行成功时把 stdout 原子写入该文件（相对笔记目录，不能含 `..`；父目录解析符号链接后仍须在库内） |

规则要点：

- 指令从行首第 0 列开始；行首 `\@` 转义为普通正文；未知 `@xxx` 是编译错误。
- Markdown 围栏代码块（三个反引号或三个波浪线）里的 `@...` 示例不解析。
- 参数用空白分词；值含空格用双引号；多值用逗号（`tag="a","b"`）。
- `@input` / `@query` / `@depends` 的变量名必须是 ASCII 标识符，不能是 Python 关键字或 `__name__`/`__file__`/`__note__`，且三者不能重名（解析期报错，不会静默覆盖）。
- 合集/标签/属性条件：不同条件之间 AND，同一字段多值之间 OR；排除当前笔记。属性条件支持 `key="v"`、`key!="v"`、`key>"v"`、`key>="v"`、`key<"v"`、`key<="v"`（缺该属性的笔记不匹配，含 `!=`）；自定义属性键是 ASCII 标识符（字母或 `_` 开头，后接字母/数字/`_`/`-`），`collection`/`tag`/`sort` 保留；值一律字符串。
- 自定义属性比较顺序：默认两边都是数字时按数字比较，否则按字符串；库根 `.notee-properties.json` 可给枚举属性声明顺序（`{"version":1,"orders":{"priority":["P3","P2","P1"]}}`，数组从小到大，未知值排在声明值之后）。排序支持 `sort=key` / `sort=-key`，没有该属性的笔记总排在最后。
- `@query` 结果字段：`title`、`text`、`collection`、`tags`、`properties`（`dict[str, str]`）、`path`。
- `__note__`：运行时注入的当前笔记自身属性，字段 `title`、`collection`、`tags`、`properties`（`dict[str, str]`）、`path`（不含正文；正文可用 `__file__` 打开）。
- `@py` 块内的报错会定位回原笔记文件与行号；语法错误发生在任意块时，所有块都不会执行。

## 常用命令

```text
notee                         # 打开 TUI（等同 notee tui）
notee tui [--root DIR]        # 工作区选择页 / 合集总览 / 阅读器
notee quick [--root DIR]      # 在当前终端用 nvim 写随手记，退出后选工作区与合集
notee run <note.md> [--input KEY=VALUE ...] [--bind NAME=PATH ...] [--notify]
notee deps <note.md> [--reverse]
notee preview <note.md> [--input KEY=VALUE ... | --cached]
notee check <note.md>         # 只做语法检查，不执行
notee search QUERY... [--regex] [--collection NAME] [--tag TAG] [--property KEY=VALUE]
notee doctor                  # 只读检查环境、工作区、双链和定时任务
notee triggers                # @trigger 状态、下次运行与 daemon 心跳
notee history [--limit N]     # 最近执行记录
notee daemon                  # 常驻调度 @trigger；通常交给 systemd
notee remind 17:00 内容       # 一行提醒（另有 tomorrow / daily / cancel）
notee workspace [add DIR | remove DIR]
notee lsp                     # stdio 语言服务器（nvim 插件自动启动）
```

完整参数、退出码、JSON 契约和内部机器接口见 [docs/cli.md](docs/cli.md)。

## 文档导航

| 文档 | 内容 |
|---|---|
| [DESIGN.md](DESIGN.md) | 架构、核心模型、语法、执行链路、状态模型与安全边界 |
| [docs/cli.md](docs/cli.md) | 完整 CLI 参考、退出码、JSON 契约与内部机器接口 |
| [docs/settings.md](docs/settings.md) | 语言、编辑器、快捷键、执行超时与配置优先级 |
| [docs/tui.md](docs/tui.md) | TUI、阅读器、全文搜索与 `notee quick` |
| [docs/nvim.md](docs/nvim.md) | nvim 插件、宿主配置 API 与 `notee lsp` |
| [docs/editors.md](docs/editors.md) | Helix 和 Emacs 的 LSP 配置与验证步骤 |
| [docs/daemon.md](docs/daemon.md) | `@trigger`、daemon、执行历史与 `notee remind` |
| [docs/roadmap.md](docs/roadmap.md) | 已完成版本、下一步、候选方向与明确不做 |
| [docs/history.md](docs/history.md) | 逐次迭代与实现细节记录（原 DESIGN §7.1–§7.20） |
| [docs/testing.md](docs/testing.md) | 测试矩阵与一键检查 |
| [docs/analysis/reactive-links.md](docs/analysis/reactive-links.md) | 结果预览与双链依赖设计 |
| [docs/analysis/candidates.md](docs/analysis/candidates.md) | 其他候选方向与实现/运行成本（未排期） |
| [docs/analysis/performance.md](docs/analysis/performance.md) | 二进制、内存与 `.state` 磁盘占用的实测基线和估算 |

## 开发

```bash
# 一键检查：fmt + clippy + cargo test（含 JSON 契约测试）+ 构建 + 七套 nvim headless + 安装脚本测试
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
nvim --headless -u NONE --cmd 'set rtp+=./nvim' -l nvim/tests/preview_headless.lua
nvim --headless -u NONE --cmd 'set rtp+=./nvim' -l nvim/tests/depends_headless.lua
nvim --headless -u NONE --cmd 'set rtp+=./nvim' -l nvim/tests/complete_headless.lua
nvim --headless -u NONE --cmd 'set rtp+=./nvim' -l nvim/tests/lsp_headless.lua
nvim --headless -u NONE --cmd 'set rtp+=./nvim' -l nvim/tests/syntax_headless.lua
./scripts/test-install.sh
```

## License

MIT OR Apache-2.0
