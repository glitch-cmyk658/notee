# 测试与检查

> 以下命令均在仓库根目录执行。日常提交前直接运行 [`scripts/check.sh`](../scripts/check.sh)；架构见 [../DESIGN.md](../DESIGN.md)，开发命令摘要见 [../README.md](../README.md)。

## 9. 测试

常规检查覆盖定时笔记的三种通知策略。要验证常驻 daemon 在下一分钟重读策略，可单独运行以下测试。它使用临时工作区和模拟的 `notify-send`，最长等待 70 秒。

```bash
cargo test -p notee --test settings daemon_reloads_notifications_each_minute -- --ignored
```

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
- 双链依赖（`crates/notee-core/tests/depends.rs`、`crates/notee/tests/depends.rs`、`nvim/tests/depends_headless.lua`）覆盖变量冲突、手动绑定、改绑、源文件保护、只读检查和反向查询。TUI 测试核对分页确认，LSP 测试覆盖未保存标题、Python 类型和声明跳转。
- 结果预览（`crates/notee/tests/preview.rs`、`nvim/tests/preview_headless.lua`）覆盖输入和查询变化、并发完成顺序、失败保留上次结果、缓存异常、跨笔记未保存编辑及只读查看。
- nvim 插件（`nvim/tests/headless.lua`、`nvim/tests/run_headless.lua`、`nvim/tests/complete_headless.lua`、`nvim/tests/lsp_headless.lua`、`nvim/tests/syntax_headless.lua`）：链接解析（经 Rust `notee links`：文件名优先/标题兜底/歧义/缺失/本地标题）、extmark 高亮、`<CR>` 跳转与标题锚点、`n` 新建（不归类/已有合集/新建合集、`@property` 写入与跳转行号）、反向链接浮窗与 `<CR>` 跳转（含路径/行号/提示高亮）；`link_stats` 统计与 `open_stats` 浮窗（含标题/合集/坏链/警告/提示高亮）；未保存 buffer overlay 链接/本地标题/坏链与不污染磁盘索引；命令 `NoteeRun`/`NoteeCheck`/`NoteeClear`、输出分屏、语法错误 quickfix、`ce`/`ck`/`co`/`links`/`ns` 缩写注册与输出面板分段高亮；补全上下文解析、文件名候选与重名目录提示、已有 `]]`/锚点保留、标题候选与当前笔记标题、空格归一化、自动补 `]]` 标记、blink adapter 返回值；`line_links` 与 marksman 诊断过滤（只过滤已解析链接的误报，坏链保留）、marksman 适配器幂等包装；`required_inputs`/`inspect` 消费 CLI JSON、无 blink 时不安装插入键位、blink 适配器无 blink 降级与默认保守开关、`integration.complete`/`integration.markdown_handlers`、`LspAttach` 后两层 schedule 重挂且 `CursorMoved` 不再重挂键位；LSP 自动启动与实时诊断/hover/definition/completion；`:NoteeSearch` 覆盖悬浮结果（命中行/仅元数据命中/正则与合集过滤/未知选项报错）、`<CR>` 跳到命中行并关闭浮窗、quickfix 标题与条目、无参数输入提示与 `q` 关闭、`NoteeSearch` 命令参数转发、`:ns` 缩写 feedkeys 调用、浮窗分段高亮（路径/行号/命中词/元数据/底部提示）；语法高亮与 render-markdown 适配。真实终端里的 `:ce`/`:ck`/`:co`、输入提示、补全菜单与 Tab 接受、↑/↓ 只选不写、marksman 误报消失、LazyVim 键位和 tmux 交互另做手动验证（2026-12-28 已用真实 LazyVim + blink + tmux 验证 `@py` 内补全/`K` hover/`gd`/诊断出现与消失/未闭合 `@py` 补全/正文不弹）。
- Rust TUI / quick（`cargo test --workspace`）：TUI 纯函数（宽度截断、预览提取、阅读器换行/标题滚动、语法高亮分类与样式优先级、合集 tab 宽行全显示/窄行围绕当前合集滚动/超长名截断）；`run_terminal` 清理（正常返回与 panic 取消展开时都会调用，且 panic 后恢复原 panic hook）；工作区登记表读写/去重/排序、`prepare_workspace`（缺目录/缺标记/非目录）、`mark_used`/`remove_workspace`、计数；恢复上次合集（含未收纳）、`t` 触发器浮层（排序、刷新、空库、打开对应笔记、阅读器内可用）、`w` 键与阅读器优先级、选择页导航/退出/`a` 输入校验、`n` 输入新建笔记（当前合集/未收纳/空标题报错/取消）、`c` 输入创建合集（空合集持久化与重开保留、清单写入、空合集内新建笔记、同名切换、空名/保留名报错、损坏清单状态与弹窗错误）、`e` 编辑（列表/阅读器返回当前笔记路径、空合集无动作、`Session::after_edit` 成功重载/失败报错）、编辑后重载（内容刷新、保留滚动与选中、阅读器/列表删除笔记提示、解析失败关闭阅读器或显示警告）、`Session` 打开库/新建并登记工作区/切回工作区/持久化上次合集、`cwd-file` 写入；`note_file` 合集写入与重名唯一化；quick 草稿标题与文件名清洗（跳过 `@` 指令）、`@property` 写入与保留已有合集、同名唯一化、空草稿拒绝、工作区→合集选择流程与跳过保留草稿、非交互终端下 `quick` 明确报错且不改动草稿；tmux 手动验证工作区选择页、`w`/`Esc` 切换、恢复上次合集、触发器浮层、全局 TUI 启动、合集切换、阅读器滚动/语法高亮、`e` 调起 `$EDITOR` 编辑后自动刷新/错误恢复、当前终端内的 `quick` 编辑/自动保存/退出后选工作区与合集流程、用户自身 nvim 配置加载与自动保存。playground `welcome.md` 为全部功能的「操作 / 预期」用例手册（含定时触发与历史用例）。
- v0.4 手动验证：playground 中实际运行 `notee triggers`、临时 `notee daemon --root`、`notee history`；主库 systemd 用户服务 `notee-daemon.service` 启动并检查日志与 `triggers` 心跳；`trigger-demo` 按分钟触发与历史追加。

提交前检查：直接运行 `./scripts/check.sh`（依次执行 `cargo fmt --all -- --check`、`cargo clippy --workspace --all-targets -- -D warnings`、`cargo test --workspace`、`cargo build --workspace` 以及下面的 headless 测试）。手动分步执行：

```bash
nvim --headless -u NONE --cmd 'set rtp+=./nvim' -l nvim/tests/headless.lua
nvim --headless -u NONE --cmd 'set rtp+=./nvim' -l nvim/tests/run_headless.lua
nvim --headless -u NONE --cmd 'set rtp+=./nvim' -l nvim/tests/preview_headless.lua
nvim --headless -u NONE --cmd 'set rtp+=./nvim' -l nvim/tests/depends_headless.lua
nvim --headless -u NONE --cmd 'set rtp+=./nvim' -l nvim/tests/complete_headless.lua
nvim --headless -u NONE --cmd 'set rtp+=./nvim' -l nvim/tests/lsp_headless.lua
```

## KDE 与 GNOME 桌面实测

2026-12-29 在 Arch Linux 系环境用提交 `12b60d4` 的 release 构建执行用户级 `./install.sh --all --binary target/release/notee`。两个桌面分别使用独立 HOME、D-Bus、虚拟 Wayland 显示器和临时工作区。用桌面自身的应用接口激活安装生成的 `notee.desktop`，再核对终端进程和伪终端上的 `notee tui`。

| 环境 | 入口与终端 | 结果 |
|---|---|---|
| Plasma / KWin 6.8.4 | `kwin_wayland --virtual` + `plasmashell`，用 `kbuildsycoca6 --noincremental` 刷新应用缓存后执行 `kstart --application notee` | KServiceGroup 的 Office 菜单中有可见的 NoteE，Konsole 26.12.0 启动 TUI，`kiconfinder6 notee` 找到用户目录中的 SVG |
| GNOME Shell / Mutter 51.2 | `gnome-shell --headless --virtual-monitor=1280x800`，通过 Shell.AppSystem 查询并激活 `notee.desktop` | `visible=true icon=notee`，Ghostty 和 GNOME Console 51.0 均能启动 TUI |

- **终端选择**。桌面项使用 `Terminal=true`。GNOME 在多终端环境中选了 Ghostty。通过 `xdg-terminal-exec` 指定 Console，以及移除该选择器并隐藏 Ghostty、Konsole、Kitty 后，都观察到 `kgx -e …/notee tui`。
- **服务**。用临时委派的控制组运行独立的 `systemd --user`，确认加载路径为 `~/.local/share/systemd/user/notee-daemon.service`，初始为 `disabled`。在两个环境分别启动、重启，均为 `active`，临时库的 `.state/daemon.json` 更新了 PID 和心跳。验证启用与禁用后停止服务，状态为 `inactive`。
- **通知**。运行 `notee run hello.md --notify`，用 `dbus-monitor` 核对两个桌面通知服务收到的标题 `Hello NoteE` 和正文 `hello from NoteE`。Plasma 的通知服务尚未取得总线名称时，测试曾达到外层 `timeout 8` 的时限。在全新的 Plasma 面板配置下，用 `busctl --user list` 确认 plasmashell 已持有 `org.freedesktop.Notifications` 后复测，退出码为 0。复用面板配置的隔离会话曾等待 35 秒仍未就绪，完整登录环境下是否出现同样现象有待确认。
- **范围**。这些检查独立于 `scripts/check.sh`。未覆盖显示管理器登录、鼠标点击、图标和横幅的实际渲染、重登录自启动或系统级安装。
