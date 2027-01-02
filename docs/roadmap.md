# 路线图

**简体中文** · [English](roadmap.en.md)

> 当前重点、已完成迭代、候选方向与明确不做的事项。候选方向的详细分析见 [analysis/candidates.md](analysis/candidates.md)、[analysis/reactive-links.md](analysis/reactive-links.md)，成本与内存估算见 [analysis/performance.md](analysis/performance.md)。

## 当前重点

- **[双链依赖](cli.md#单篇笔记依赖)** 已在源码中实现。`@depends before = [[基线]]` 读取上游原文和属性。`notee deps 基线.md --reverse` 列出直接使用它的报告。执行仍需手动发起。

- **[过期报告中心](tui.md#过期报告中心)** 已在源码中实现。TUI 合集列表按 `P` 核对已保存的报告，检查不会运行 Python。

- **[结果预览](tui.md#结果预览)** 已在源码中实现。CLI、TUI 和 Neovim 可查看上次成功输出、核对参数与查询结果、区分过期与失败。见[实测](analysis/performance.md#结果预览实测)和[双链依赖设计](analysis/reactive-links.md)。

- **[v0.1.0 发布后审查](analysis/review-v0.1.0.md)**：v0.1.1 修复了草稿保护、同名笔记创建、输出路径与定时执行一致性问题，并完成[单库性能复测](analysis/performance.md)。下一步验证 Arch 软件包并提交 AUR。

- **预编译发布**：在 Linux x86_64 仓库根目录运行 `./scripts/package.sh`，从 `target/dist/` 取得安装包和 SHA-256。推送与 Cargo 版本一致的 `v主.次.补丁` 标签会触发[发布工作流](../.github/workflows/release.yml)，通过完整检查、安装和示例测试后创建草稿。人工核对标签、附件和说明，再公开发布。

- **安装脚本**：[安装脚本](../install.sh) 已覆盖用户级/系统级、nvim 插件、systemd 用户服务、桌面菜单项与图标。已在 [KDE 与 GNOME 隔离会话](testing.md#kde-与-gnome-桌面实测)验证菜单项、终端启动、通知投递和用户服务。完整登录后仍需确认 Plasma 通知服务就绪时机与重登录自启动。
- **用户配置文件 v1**：[全局与工作区配置](settings.md)已接入默认编辑器、执行超时、TUI 键位和配色、定时笔记通知策略及 Python 语言服务开关，与工作区登记表分开。不做内嵌脚本语言、插件系统或事件钩子。
- **[今日与待办](tui.md#今日与待办)** 按属性列出今天到期、已逾期和未来的任务。
- **[TUI 结构化搜索](tui.md#按属性搜索)**：`/` 可组合关键词、标签、合集和自定义属性，也可单独筛选。
- **[阅读器运行](tui.md#运行当前笔记)**：按 `R` 填写参数、确认执行并查看结果。
- **[其他编辑器兼容](editors.md)**：已用 Helix 和 Emacs Eglot 实测 `notee lsp` 的诊断、补全、悬停和双链跳转。
- **[环境与工作区自检](cli.md#环境与工作区自检)**：`notee doctor` 只读检查已登记库，可用 `--root` 限定单库。

## 版本与已完成迭代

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

## 以后（候选，未排期）

以下是备选功能和建议顺序。命令与语法仅作示意，具体范围和版本待定。

### 笔记联动

Neovim 源码版已支持 [`:NoteeRefresh`](nvim.md)，每次可选择一篇直接依赖当前笔记的报告。普通保存不会运行 Python。

| 功能 | 使用场景 |
|---|---|
| 段落级依赖 | 用 `@depends data = [[实验记录#第三次实验]]` 仅读取指定标题下的章节。 |
| 结果差异对比 | 对比同一份报告两次运行的输出，找出发生变化的数据。 |
| 自动重算 | 若实际使用中经常漏掉刷新，再考虑保存后自动重算，仅限用户在本机明确授权的报告。 |

保存与自动执行的边界见[双链依赖设计草案](analysis/reactive-links.md)第 5 节。文件变化本身不能授权执行 Python。

### 日常笔记体验

| 功能 | 使用场景 |
|---|---|
| 双链重构 | 重命名或移动笔记时，先预览受影响的引用，确认后再由编辑器更新。 |
| LSP 快速修复 | 在编辑器中选择修复建议，补齐缺失的 `@end` 或纠正写错的指令。 |
| 笔记模板 | 用预设格式创建日记、周报、实验记录或任务。 |
| 每日笔记 | 运行 `notee daily` 直接打开当天的笔记。 |
| 收藏与最近访问 | 固定常用笔记，快速回到最近读过的内容。 |
| 保存搜索条件 | 把常用筛选保存为动态视图，例如每次打开时列出当前未完成的任务。 |

LSP 快速修复和段落级依赖的实现难点见[候选分析](analysis/candidates.md)。

### 能力扩展

| 功能 | 使用场景 |
|---|---|
| HTML 导出 | 用 `notee export --html` 将笔记、计算结果和双链导出为可浏览的静态网页。 |
| MCP 服务 | 让 Codex 等 AI 工具搜索、阅读和分析笔记库。可比较轻量的 `notee mcp` 服务与现有 `--json` 接口配合 `AGENTS.md` 模板两种方案。 |
| 属性类型系统 | 为日期、数字、布尔值和枚举等属性声明类型，校验填写的值。 |
| Python 虚拟环境管理 | 为不同工作区选择独立的 Python 环境，隔离项目依赖。 |
| 图表支持 | 在支持图片的终端中预览 Python 生成的图表。 |

### 建议开发顺序

| 顺序 | 功能 | 工作量粗估 |
|---|---|---|
| 1 | 保存并刷新（Neovim 单篇版已实现，待体验验证） | 中到大 |
| 2 | 过期报告中心（TUI 首版待验收） | 中 |
| 3 | 双链重构 | 中到大 |
| 4 | LSP 快速修复 | 中 |
| 5 | 笔记模板与每日笔记 | 小到中 |
| 6 | 段落级依赖 | 中到大 |
| 7 | HTML 导出 | 中到大 |
| 8 | MCP 服务 | 中 |

### TUI 命令行与图谱工具（候选，未排期）

读月报时，按 `:` 在底部打开命令行，输入 `:graph deps` 查看它读取了哪些账单。桌面环境可选用独立窗口绘图，SSH 或无图形环境仍能查看文字关系列表、查询路径和导出数据。以下命令名均为设想。

- 保留快捷键，命令行提供补全和 `:help`。`:reports` 打开报告中心，`:run` 沿用现有运行确认流程，`:plot` 查看已有图表。
- `:graph` 查看全库，`:graph local` 聚焦当前笔记。双链箭头从引用者指向目标，`@depends` 箭头从数据来源指向读取它的报告。月报读取账单、年报读取月报时，年报拿到的是月报原文。箭头不代表结果传递或自动执行顺序。
- 按合集、标签或报告状态着色，也可用图着色算法区分相邻节点。先探索最短路径和强连通分量，帮助找出笔记间的联系和循环引用。中心性和社区发现可通过导出到 NetworkX 试验。浏览关系不执行笔记代码。

### 让其他前端复用 NoteE（候选，未排期）

优先完善 TUI 和共享接口。比如 VS Code 或 Zed 扩展想在侧栏列出今日待办，应能直接获得与 TUI 一致的列表。桌面小组件、启动器和其他终端客户端也能复用这些查询。

- 逐步提取待办日期校验、筛选、报告处理原因和排序规则，供 TUI 与 CLI 共用。界面负责按键、布局和本地化，JSON 返回结构化状态和原因。
- 已有 `notee workspace --json` 可列出登记的库。候选接口包括 `notee agenda --json`、`notee reports --json`、`notee config --json`（生效配置）和 `notee graph --json`（节点和带类型的有向边）。搜索可考虑允许只按属性筛选。
- 整理 Neovim 已使用的 `inspect`、`links`、`deps` 和运行复核流程，说明如何配合 LSP 使用。当前 `--review-id` 核对被执行笔记的路径和源码，`--bind` 核对依赖路径，两者都不冻结依赖正文。
- 接口可分为内部（Internal）、实验（Experimental）和稳定（Stable）三级。先给实验接口提供示例和 JSON 格式版本，经过实际客户端验证后再承诺兼容性并说明迁移办法。

## 更后面

### 桌面 GUI 探索（未排期）

是否开发完整桌面客户端，留待社区需求更明确后再决定。现阶段继续使用用户已有的编辑器，图谱和图表窗口可以独立试验。

更新一笔账单后，可以先沿双链找到提到它的旅行日记，再切到运行依赖图，看看哪些月报读取了这份账单。选中一份过期月报，填好参数、确认运行，就能在原文旁查看新的支出图表。

- **可定制的工作台**。借鉴 Codex 和 Claude Code 的交互方式，把笔记、命令输入、运行历史和结果放在同一工作区。参考 Obsidian 的界面定制，允许用户调整主题、拖放和停靠面板，为写作、分析和看报表分别保存布局。
- **双链图谱**。在全库概览和当前笔记的局部关系之间切换，按标签或合集筛选、着色，点击节点打开原文。
- **运行依赖图谱**。用从数据笔记指向报告的箭头表示 `@depends`，高亮过期或上次运行失败的报告。浏览图谱不会运行 Python。

桌面端可复用本地 Markdown 文件和 NoteE 核心。编辑、运行和查看结果都能离线完成，AI 交互可作为可选扩展。

#### 可以尝试的七种玩法

如果开始做 GUI 原型，建议先试前三项，看看用户能否用自己的 Markdown 和 Python 搭出日常工具。原文和脚本仍保存在本地，离开 GUI 也能阅读和修改。

| 方向 | 使用场景 |
|---|---|
| 可执行无限画布 | 把各月账单和年度报告拖到画布上，连线后预览建议添加的 `@depends`，确认后写回 Markdown。另行选择并运行报告，在节点旁查看图表。 |
| 笔记小应用 | 根据 `@input` 生成表单，用金额输入框、年限下拉框和利率滑块操作房贷计算器。把常用工具固定到侧边栏。 |
| 自定义仪表盘 | 将今日待办、支出趋势和服务器状态拖到同一页面，显示各自的更新时间。已配置 `@trigger` 的笔记可按计划更新结果。 |
| 时间轴与回放 | 对比两次运行的参数和输出，沿时间轴回看笔记与图谱的变化。完整回放需要额外保存笔记和依赖数据的版本快照。 |
| 工作区个性化 | 日记库用暖色纸张和日历，实验库用公式、表格和依赖画布。按工作区应用主题包和 CSS 片段，导入或导出布局。 |
| 桌面小组件 | 把倒计时、待办或系统监控结果固定到桌面，复用后台服务定时更新的结果，无需打开主窗口。 |
| 可分享的笔记应用 | 将笔记、依赖、布局和资源打包，分享记账工具或实验分析流程。导入时默认禁用 Python 和定时触发，审查后须在本机明确授权才能执行。 |

### 其他方向

AI CLI 会话协议、SQLite 缓存（数据量变大后再考虑）、`@query` 函数式查询、Web/移动端、同步适配、插件安全元数据等。

## 明确不做（至少现在）

行内计算、实时编译、单行运行、`:ce` 执行单块、内嵌 REPL、自研编辑器、云同步服务、账号体系、Notion 式块编辑器、直接在终端内绘制交互式图谱、一开始做插件市场、后台自动批量改写用户 Markdown 以维护双链、启动补跑或批量外部写入时自动执行响应式下游。
