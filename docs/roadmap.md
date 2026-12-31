# 路线图

> 当前重点、已完成迭代、候选方向与明确不做的事项。候选方向的详细分析见 [analysis/candidates.md](analysis/candidates.md)、[analysis/reactive-links.md](analysis/reactive-links.md)，成本与内存估算见 [analysis/performance.md](analysis/performance.md)。

## 当前重点

- **[v0.1.0 发布后审查](analysis/review-v0.1.0.md)**：v0.1.1 修复了草稿保护、同名笔记创建、输出路径与定时执行一致性问题，并完成[单库性能复测](analysis/performance.md)。下一步验证 Arch 软件包并提交 AUR。

- **预编译发布**：在 Linux x86_64 仓库根目录运行 `./scripts/package.sh`，从 `target/dist/` 取得安装包和 SHA-256。推送与 Cargo 版本一致的 `v主.次.补丁` 标签会触发[发布工作流](../.github/workflows/release.yml)，通过完整检查、安装和示例测试后创建草稿。人工核对标签、附件和说明，再公开发布。

- **安装脚本**：[安装脚本](../install.sh) 已覆盖用户级/系统级、nvim 插件、systemd 用户服务、桌面菜单项与图标。已在 [KDE 与 GNOME 隔离会话](testing.md#kde-与-gnome-桌面实测)验证菜单项、终端启动、通知投递和用户服务。完整登录后仍需确认 Plasma 通知服务就绪时机与重登录自启动。
- **用户配置文件 v1**：[全局与工作区配置](settings.md)已接入默认编辑器、执行超时、TUI 键位和配色、定时笔记通知策略及 Python 语言服务开关，与工作区登记表分开。不做内嵌脚本语言、插件系统或事件钩子。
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

- 重命名/移动时更新双链（仅作为用户确认的编辑器重构，不后台批改正文）；阅读视图内联渲染 `@query`/`@py` 结果；AI 接入（`notee mcp` 薄层或 `--json` 接口 + `AGENTS.md` 模板）；`notee export --html` 静态导出。
- **按需渲染缓存**：打开带 `@py` 的笔记时按输入快照读取 `.state/rendered/` 结果；未变则显示上次结果和计算时间，变了标 stale 并手动重跑。不常驻依赖图、不接文件事件，先于推送式响应式评估；见 [analysis/reactive-links.md](analysis/reactive-links.md) §2.4。
- **推送式响应式上下游联动（门槛后）**：仅当存在一个 `@query`/只读视图/按需缓存都替代不了、且必须提前算完的具体任务时再设计；默认只对显式声明依赖的下游生效，不做通用消息总线，文件事件只作为变更检测，批量外部写入默认不自动执行；见 [analysis/reactive-links.md](analysis/reactive-links.md) §1.2。
- **双链绑定上下游依赖**：复用 `[[wikilink]]` 与反链索引，被链接笔记为上游、写链接笔记为下游（出链知道依赖谁，反链知道被谁依赖），不新增依赖清单；需划清知识链接与数据依赖的边界、处理循环依赖，并为 `@py` 提供链接上游的只读访问视图。
- **其他候选方向**：属性驱动的今日/待办视图、LSP 快速修复、标题锚点级依赖；详见 [analysis/candidates.md](analysis/candidates.md)。
- **响应式上下游联动 + 双链绑定依赖**的详细设计、边界与数据形态见 [analysis/reactive-links.md](analysis/reactive-links.md)。

## 更后面

AI CLI 会话协议、SQLite 缓存（数据量变大后再考虑）、`@query` 函数式查询、Web/移动端、同步适配、插件安全元数据等。

## 明确不做（至少现在）

行内计算、实时编译、单行运行、`:ce` 执行单块、内嵌 REPL、自研编辑器、云同步服务、账号体系、Notion 式块编辑器、TUI 图谱视图、一开始做插件市场、后台自动批量改写用户 Markdown 以维护双链、启动补跑或批量外部写入时自动执行响应式下游。
