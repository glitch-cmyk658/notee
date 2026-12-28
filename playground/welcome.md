# 欢迎体验 NoteE

这是独立的体验库（根目录有 `.notee`），**里面的东西可以随便改、随便新建**，坏了也不影响主库 `~/notes`。下面按用例逐条列出「操作 / 预期」，建议在库根用 `nvim welcome.md` 从上往下试；`:ce`、`:ck`、`:co`、`:links`、`:NoteeSearch`（简写 `:ns`）都在库内笔记里执行。

## 双链跳转用例

### 用例 1：跳转、返回与中文文件名

**操作**

- [ ] 光标移到 [[guide]] 上按 `<CR>`（或 `gd`）跳转；再按 `<C-o>` 返回本页。
- [ ] 分别跳到标题锚点：[[guide#双链补全怎么用]]、带空格和中文的标题 [[reference#标题里有 空格 和 中文]]，以及本页内标题 [[#双链补全用例]]。
- [ ] 光标移到 [[随手记]] 上按 `<CR>`。

**预期**

- 跳转打开目标笔记并把光标放到对应标题（无锚点时到链接目标处）；`<C-o>` 回到跳转前的位置。
- 中文文件名 `随手记.md` 能正常解析、跳转。

## 未解析链接新建用例

### 用例 2：在坏链上按 n 新建笔记

**操作**

- [ ] 光标移到未解析链接 [[待新建笔记]] 上按 `n`，弹出合集选择：`（不归类，放未收纳）`、`学习`、`工作`、`＋ 新建合集…`。
- [ ] 选 `学习`（或 `工作` / 新建一个合集）；可以再建一篇选 `（不归类，放未收纳）` 对比。
- [ ] 想取消时按 `<Esc>`。

**预期**

- 选完会**在库根真的创建并打开** `待新建笔记.md`：标题 `# 待新建笔记`，光标停在标题行（playground 可随便建）。
- 选了合集时文件开头写 `@property collection="学习"`（你选的合集名），笔记仍平铺在库根；选「不归类」则只写标题，归入 `未收纳`。
- 新建合集时会先弹输入框输入名字；`<Esc>` 取消则不创建文件。
- 回到本页后该链接应变为已解析；想再试就删掉新建的文件，或在别处写新的未解析链接。

## 双链补全用例

### 用例 3：插入模式补全文件名与标题

**操作**

- [ ] 在库内任意笔记插入模式新起一行，输入 `[[`，弹出文件名补全；打 `gui` 过滤，按 `Tab` 接受。
- [ ] 接受文件名后会自动补上 `]]`，光标停在 `]]` 前；紧接着输入 `#`，弹出 `guide` 的标题补全，选 `键位速查` 接受。
- [ ] 另起一行输入 `[[#`，弹出**当前笔记**（welcome）的标题补全。
- [ ] 菜单打开时：`↑` / `↓`（或 `<C-n>` / `<C-p>`）只移动高亮不改正文；`Tab` / `<C-y>` 接受，已有选中项时 `<CR>` 也接受；`<Esc>`（或 `<C-e>`）关闭菜单。
- [ ] 试空格规范化：同一行输入 `[[guide `（末尾带空格）再输入 `#` 触发标题补全，接受 `键位速查`。

**预期**

- 文件名补全只列库内 `.md` 文件名（不含当前笔记），`Tab` 后写成 `[[guide]]`，光标位于收尾括号前，可直接续写 `#标题`。
- 接受标题补全后链接规范成 `[[guide#键位速查]]`（`#` 前后的空格被去掉）。
- 菜单未打开时 `↑/↓`、`Tab`、`<CR>` 保持 nvim 默认行为；该补全依赖 blink.cmp，且只在链接上下文内生效。
- 若装了 marksman LSP：已解析的 NoteE 链接不再出现 `Link to non-existent ...` 误报（如带空格标题、按标题回退的链接）；真正的坏链（例如本页的 `待新建笔记`）仍会报。

## 反向链接用例

### 用例 4：反向链接浮窗

**操作**

- [ ] 在 `welcome` 里按 `<C-b>` 打开反向链接浮窗（本页被 [[guide]]、[[随手记]]、`学习示例`、`工作示例` 等引用）。
- [ ] 用 `j` / `k` 选择一条引用，按 `<CR>` 跳到来源行；再按 `<C-b>` 或 `q` / `<Esc>` 关闭浮窗。

**预期**

- 浮窗列出所有引用 `welcome` 的来源和行内容（至少包含 `guide.md`、`reference.md`、`随手记.md`、`学习示例.md`、`工作示例.md`）。
- `<CR>` 跳到来源文件对应行并关闭浮窗；`q` / `<Esc>` 只关闭浮窗。
- 若刚新建了引用，保存文件后回到本页即可看到最新反链。

## 链接统计用例

### 用例 5：:links 统计浮窗

**操作**

- [ ] 在库内笔记里执行 `:links`（完整名 `:NoteeLinks`）打开链接统计浮窗。
- [ ] 查看顶部总数、按合集分组和坏链列表；把光标移到坏链行按 `<CR>`；最后按 `q` / `<Esc>` 关闭。

**预期**

- 顶部一行显示：笔记 / 链接 / 已解析 / 坏链 / 多义 / 缺标题 / 孤儿 总数。
- 「按合集」分组包含 `学习`、`工作`、`（未收纳）`；`学习` 和 `工作` 各有 1 篇示例笔记（`学习示例`、`工作示例`）。
- 坏链列表包含 `待新建笔记`（来源 `welcome.md`，按 `<CR>` 跳到本页用例 2 那行）；若你已在用例 2 建好并保留该文件，这条坏链会消失。多义、缺标题目前为 0（自己加一条不存在的标题锚点会多一条坏链并计入缺标题）。
- 坏链行 `<CR>` 跳转后浮窗关闭；`q` / `<Esc>` 关闭浮窗。

## 代码笔记用例

### 用例 6：运行、检查与输入提示

**操作**

- [ ] 打开 [[code-demo]]，按 `:ce` 运行；再按 `:co` 关闭输出区；按 `:ck` 只做语法检查。
- [ ] 打开 [[prompt-demo]]，按 `:ce`，在弹出提示里输入名字。

**预期**

- `code-demo` 输出 `hello world`、`1..10 = 55`、`loop 0` / `loop 1` / `loop 2`，底部出现可滚动输出分屏。
- `:ck` 只检查不执行、不产生新输出；`:co` 关闭输出分屏并清理 quickfix（输出区里按 `q` / `<Esc>` 也可关闭）。
- `prompt-demo` 有必填 `@input who`（无默认值），所以 `:ce` 会弹输入提示；填名字后输出 `你好，<名字>！`。

## TUI 用例

### 用例 7：终端 TUI 浏览与阅读

**操作**

- [ ] 终端运行 `notee tui --root ~/notee-playground`。
- [ ] 顶部合集 tab：`学习` / `工作` / `未收纳`（当前 tab 粗体+下划线）。用 `h`/`l`、`←`/`→` 或 `Tab`/`Shift+Tab` 切换。
- [ ] 卡片列表：用 `j`/`k` 或 `↑`/`↓` 选择，`g`/`G` 跳首/尾；卡片显示标题、标签、自定义属性（如 `priority=P2 status=doing`）、相对时间和正文预览。
- [ ] 列表里按 `/` 输入 `示例` 回车进入搜索结果页：`j`/`k` 选择，`Enter` 打开阅读器并滚到首个命中行，`q`/`Esc` 回到搜索结果；在结果页按 `/` 带原词改搜索、按 `e` 编辑当前结果、`Esc`/`q` 返回原列表；按 `/` 后直接回车会提示搜索词不能为空，搜 `不存在的词` 显示 0 篇匹配但不会崩。
- [ ] 切到 `学习` tab，选中 `学习示例` 按 `Enter` 进入只读阅读器；按 `j`/`k` 滚动、`PgUp`/`PgDn`（或 `u`/`d`）翻页、`g`/`G` 首尾、`q`/`Esc` 回列表（应仍在 `学习` 并选中 `学习示例`）。
- [ ] 列表里按 `n`，输入标题（例如 `TUI 新建测试`）回车：在库根新建 `TUI-新建测试.md` 并出现在当前合集 tab；再切到 `未收纳` tab 按 `n` 建一篇，确认不会写 `@property`；输入框里按 `Esc` 取消不会建文件。
- [ ] 列表里按 `c`，输入一个还没出现的合集名（例如 `TUI 新合集`）回车：顶部出现新合集 tab 并切过去，列表提示还没有笔记；在里面按 `n` 新建一篇笔记，确认写入了 `@property collection="TUI 新合集"`；按 `q` 退出后重新运行 `notee tui --root ~/notee-playground`，确认这个合集还在（库根会多出 `.notee-collections.json`）。再按 `c` 输入已有的合集名（例如 `学习`）回车，应直接切过去而不是报错；输入空名或 `未收纳` 回车会提示错误。
- [ ] 列表里选中一篇笔记按 `e`：会用你的编辑器（`$VISUAL`/`$EDITOR`，默认 `nvim`）打开该文件；改一行保存退出，TUI 自动刷新并提示「已重新加载」，合集和选中项不变；在阅读器里按 `e` 同样能编辑，退出后仍留在阅读器并保持滚动位置。
- [ ] 观察语法高亮：标题（统一青色加粗，`#` 暗灰）、粗细体/斜体/删除线、行内代码、引用（暗灰斜体）、列表/任务标记、围栏代码块、指令行（`@name` 洋红加粗、双引号字符串绿、数字黄），以及 `@py`/Python 代码块的关键字（洋红加粗）、内建与类型（蓝）、函数调用（青）、字符串（绿）、常量/数字（黄）、注释（暗灰斜体）；双链仍有独立高亮。nvim 里同一篇笔记也是同一套配色角色，且被 markdown 误判的方括号会正常显示。
- [ ] 库内按 `w` 打开工作区选择页（`Esc` 返回当前库）；选择页里按 `a`，输入一个不存在的目录（如 `/tmp/notee-tui-new`）回车：自动创建目录和 `.notee`、登记并直接打开；再按 `w`、`a` 输入 `~/notee-playground` 可切回本库。
- [ ] 列表或阅读器里按 `t` 打开触发器浮层：看 [[trigger-demo]] 的 `cron="* * * * *"` 条目；用 `j`/`k` 或 `G`/`g` 移动，`Enter` 打开对应笔记，`r` 刷新，`Esc` 或 `q` 关闭浮层（阅读器不会被关掉）。
- [ ] 在库外（例如 `~`）运行 `notee tui`：出现工作区选择页，用 `j`/`k` 选择库、`Enter` 打开并恢复上次合集。
- [ ] 在任意目录运行 `notee workspace`：每行打印一个工作区绝对路径；没用过的库可用 `notee workspace add ~/notee-playground` 登记；直接运行 `notee`（不带子命令）等同 `notee tui`。
- [ ] 想验证退出留目录：`notee tui --cwd-file /tmp/notee-cwd`（或在 shell 里按 [[guide]] 的 fish 包装运行 `notee tui`），进入工作区后按 `q` 退出；`/tmp/notee-cwd` 里是当前工作区根路径（配合 shell 包装则当前 shell 直接留在该目录）。
- [ ] 按 `q` 退出 TUI。

**预期**

- tab 顺序为 `学习`、`工作`、`未收纳`；非当前合集为细下划线，当前合集为粗体+下划线。
- 卡片信息完整（`学习示例`/`工作示例` 的标签为 `示例`）；列表按修改时间倒序。
- `/` 搜索结果页顶部显示 `搜索：<词> · N 篇匹配`，卡片显示标题、相对路径和首行命中 `L行号: 片段`；`Enter` 打开的阅读器定位在首个命中行附近；结果页 `e`/`/`/`Esc` 行为如操作所述，`q` 同样返回原列表。
- 阅读器里 Markdown、指令行与 Python 代码块都有语法高亮（配色角色与 nvim 侧一致），双链高亮优先，底部显示链接总数；`q`/`Esc` 回列表时仍停在原合集和原笔记。
- `n` 新建的笔记文件名按标题清洗（空格变 `-`、重名自动加 `-2`），当前合集 tab 下的文件开头有 `@property collection="<合集>"`，`未收纳` tab 下只有 `# 标题`；只生成标题骨架，正文用 nvim 写；空标题会提示不能为空。
- `c` 创建的空合集保存在库根 `.notee-collections.json`，没有笔记也保留并在重开后出现；同名合集不会重复创建；空合集里 `n` 新建的笔记归入该合集。
- `e` 用 `$VISUAL`/`$EDITOR`/`nvim` 编辑当前笔记；退出编辑器后 TUI 自动重载并保持合集、选中项和阅读器滚动位置；编辑器非零退出时状态栏显示「编辑器失败：…」且 TUI 继续可用。
- `w` 进入工作区选择页，`Esc` 返回原库且状态保留；库外运行 `notee tui` 不再报错，选择页列出登记表里的库（`a` 新建/添加后直接打开，`notee workspace add` 也可添加；打开过的库自动登记；不再自动扫描 home）；选择页输入无效路径（例如指向文件）会留在输入框并显示错误。
- 触发器浮层按下次运行时间排序，每行显示下次运行时间、状态（`armed`/`fired`/`disabled`/`never`）、笔记标题和表达式；底部显示所选笔记的相对路径及提示（如缺默认值 `@input` 的 `disabled` 原因）；`Enter` 打开的笔记在阅读器里，回列表时会自动切到它所在合集。

## 随手记用例

### 用例 8：notee quick 随手记与合集收纳

**操作**

- [ ] 终端运行 `notee quick`（不带 `--root`：在当前终端里打开 nvim，退出后先选工作区再选合集；默认选中当前目录所在库或最近使用的库）；想直接写进本库可运行 `notee quick --root ~/notee-playground`（跳过工作区选择）。
- [ ] 编辑器里打开的是你平时的 nvim 配置（LazyVim/配色/键位都在），只额外加了自动保存和提示；写几行字，例如首行 `# 周末计划` 再写一条待办。
- [ ] 退出 nvim（`:wq` 或 `:q`）；不带 `--root` 时先出现工作区选择器（`Enter` 进入，`←`/`h` 可以回去换库），然后出现合集选择器，列出 `学习`、`工作`、`＋ 新建合集…`、`（不归类，放未收纳）`。
- [ ] 用 `↑`/`↓`（或 `j`/`k`）选择后按 `Enter`：选 `学习` 或 `工作`；也可以试 `＋ 新建合集…` 内联输入名字，或选不归类。
- [ ] 再运行一次 `notee quick --root ~/notee-playground`，写点内容后退出 nvim，在合集选择器里按 `Esc` 或 `q` 跳过；随后重新运行 `notee quick --root ~/notee-playground`。

**预期**

- 写作时草稿自动保存（带 `--root` 时在库内 `.state/quick-draft.md`，不带时在全局 `~/.local/state/notee/quick-draft.md`），直接关掉终端窗口也不会丢内容。
- 选合集收纳后：库根新增笔记，文件名取草稿标题行（跳过 `@` 指令，清洗非法字符，重名自动加 `-2`、`-3`），开头写 `@property collection="学习"`（所选合集；不归类则不写；草稿里已经写了 `@property` 时保留不重复），草稿清空。
- 选择器里按 `Esc` / `q` 跳过时草稿保留在 `.state/quick-draft.md`，下次 `notee quick` 继续编辑上次内容，可再次退出后重试收纳。

## 定时触发与执行历史用例

### 用例 9：@trigger 调度、下次运行与历史

**操作**

- [ ] 终端在任意目录运行 `notee triggers`（默认列出所有已登记工作区，按库分组；`notee triggers --root ~/notee-playground` 只看本库）。看最上面一行 daemon 状态（是否运行、心跳多久前、有没有监听本库），再看 [[trigger-demo]] 的 `cron="* * * * *"` 下次运行时间和状态。
- [ ] 在 `notee tui` 里按 `t` 也能看到同样的触发器列表（按下次运行时间排序，带笔记标题和提示），`Enter` 直接打开对应笔记。
- [ ] 复制 [[trigger-demo]] 或新建一篇笔记，写 `# 测试提醒` + `@trigger cron="* * * * *"`（不用写 `@py`）。先运行 `notee triggers --root ~/notee-playground` 确认状态 `armed` 和下次运行时间；再运行 `notee run 那篇笔记.md --notify`，立即观察桌面测试通知（不消耗 trigger，再看 `notee triggers --root ~/notee-playground` 仍然是 `armed`）。
- [ ] 看 `notee triggers --root ~/notee-playground` 顶部：如果已经显示「运行中」并监听本库（比如全局 systemd 服务已把它纳入），直接等下一分钟自动触发；否则在另一个终端运行 `notee daemon --root ~/notee-playground` 等下一分钟，看完按 `<C-c>` 停止。同一个库不要同时跑两个 daemon。观察桌面通知和 `notee history --root ~/notee-playground --limit 5`。
- [ ] 运行 `notee run 那篇笔记.md`（不带 `--notify`）确认手动运行不弹通知；再看不带 `--root` 的 `notee history` 会聚合所有工作区（每条带工作区路径）。
- [ ] 用 nvim 打开 [[trigger-demo]] 按 `:ce` 手动运行一次，再执行 `notee history --root ~/notee-playground --limit 5`。

**预期**

- `notee triggers` 顶部显示 daemon 状态：在跑且监听本库时显示「运行中（心跳 N 秒前）」；没在跑时显示「未运行（没有心跳 / 最后心跳 N 分钟前）—— @trigger 不会自动触发」；daemon 在跑但没监听本库时会列出没监听的库。下面列出 `trigger-demo.md` 与 `[cron="* * * * *"]`，状态 `armed`，下次运行时间是下一个整分钟；如果它之前跑过，行尾还会显示「上次 时间 状态」。
- `notee run 笔记.md --notify` 会立即弹出一条和定时触发同样格式的桌面通知（标题=笔记标题；正文=stdout 第一行，没有就看 `@output`，纯提醒笔记显示 `定时提醒 · <trigger>`）；它不会写/消耗 trigger 状态，历史里仍记为手动来源 `[manual]`。不带 `--notify` 的手动运行 / `:ce` 不弹通知。
- 常驻 `notee daemon --root ~/notee-playground` 到点触发时会打印类似 `…… run trigger-demo.md [cron="* * * * *"] → ok (20ms)`，并弹桌面通知；`notee history` 里出现 `trigger-demo.md` 的记录：状态 `ok`、来源 `[cron="* * * * *"]`；手动 `:ce` 之后会多一条来源为 `[manual]` 的记录。多库时笔记路径会带工作区；`daemon` 默认盯所有已登记工作区并每分钟重读登记表，`--root` 只盯本库。
- 笔记自身的输出 `[时:分:秒] 定时触发：world` 记录在状态/历史里；手动 `:ce` 或 `notee run ~/notee-playground/trigger-demo.md` 会直接把它打印出来。
- 常驻 `notee daemon` 每分钟检查一次到期的 `@trigger`：`at HH:MM` 是一次性（同一内容只触发一次，改笔记内容后重新武装），`every day HH:MM` 每天触发，`cron="..."` 按五字段 cron 的本地时间触发。睡眠/关机或 daemon 停了一阵后，唤醒/重启会补发最近 24 小时内错过的最近一次触发（通知正文以 `补发 · ` 开头，历史来源带 `（补发）`），不会把漏掉的每个分钟都刷一遍。
- 被调度的笔记如果有 `@input`，必须带默认值（如 `@input who="world"`）；没有默认值时 `notee triggers` 会显示 `disabled` 并跳过，不会执行。
- 每次定时触发后都会弹出标题为笔记标题的桌面通知；正文取 stdout 第一行（去掉 `#`），没有 stdout 时取 `@output` 文件名或 `定时提醒 · <trigger>`；运行失败时正文为 `运行失败：…`；只有标题和 `@trigger` 的纯提醒笔记直接成功、不启动 Python；手动 `:ce` / `notee run` 不弹（`--notify` 除外）。
- 历史保存在 `~/notee-playground/.state/history.jsonl`（被 git 忽略，最多保留最近 500 条）；长期常驻可交给你的系统自启动方式（Linux 上用 systemd 的话，仓库有可选模板 `packaging/notee-daemon.service`）。

## 实时语法检查用例

### 用例 10：写错指令立刻报错、hover 与补全

**操作**

- [ ] 在库内任意笔记（例如在文末新起一行）输入 `@propery collection="学习"`，停一两秒不保存，观察这一行；再把它改回 `@property collection="学习"`。
- [ ] 再新起一行写 `@py` 但不写 `@end`，观察报错；然后删掉这一行。
- [ ] 把光标移到一行 `@property` 的 `@` 附近按 `K`；把光标移到 [[guide]] 上按 `K`。
- [ ] 新起一行输入 `@` 等补全（或按 `<C-Space>`），选 `property` 后按空格，再按 `<C-Space>` 补全 `collection`，输入 `=` 补全值 `学习`。
- [ ] 在 `@property ` 后补全时确认除了 `collection`/`tag` 还有本库出现过的 `priority`、`status`；输入 `status="` 看值补全 `todo`/`doing`/`done`；在 `@query q = ` 后补全自定义属性键并输入 `priority>=` 看值补全，`sort=` 后除了六种内置排序还有 `priority`/`-priority`/`status`/`-status`。
- [ ] 在文末写 `@input greeting="hi"` 和一个 `@py ... @end` 块，在块里输入 `greeting.` 等 Python 补全弹出，打 `up` 后按 `Tab` 接受 `upper`。
- [ ] 在块里写 `print(greeting.`（或停在 `greeting` 上按 `K`）看 Python hover；再写 `def helper(x: int) -> str:` 和 `print(helper("bad"))`，观察报错后把 `"bad"` 改成 `1`。
- [ ] 把光标放在 `@py` 块内新起一行的空行上按 `<C-Space>`，确认也能弹 Python 补全；回到普通正文行输入 `greeting.`，确认不弹补全。

**预期**

- 改成 `@propery` 后立刻出现红色诊断（来源 `notee`），提示未知指令 `@propery`；改回 `@property` 后诊断立刻消失，不用保存文件。
- `@py` 缺 `@end` 时在 `@py` 那行提示 unclosed `@py`（同样的实时诊断）。
- `K` 在指令上显示该指令的语法说明；在双链上显示目标笔记（`guide.md`）的路径/标题（断链会说明目标不存在）。
- 补全菜单给出指令名、`collection`/`tag`/自定义属性键（`priority`/`status`）和当前库里的合集/标签/属性值（顺序来自库根 `.notee-properties.json`）；`[[...]]` 的候选补全仍是原来的 blink 来源。
- `@py` 里 `greeting.` 弹出 Python 方法补全，`Tab` 后写成 `greeting.upper()`；hover 显示 `(variable) greeting: str`；在 `greeting` 上按 `gd` 跳到 `@input greeting="hi"` 那一行；`@py` 里的类型错误实时标出（来源 `basedpyright`），改成 `1` 后立刻消失；普通正文里不弹 Python 补全。
- `@py` 缺 `@end` 时块内仍可补全；若没装 basedpyright/pyright，会提示一次「未找到 Python 语言服务器」，NoteE 的诊断/hover/补全照常。
- 诊断同时检查 NoteE 指令语法和 `@py` 里的 Python（basedpyright basic）；`:ck`/`:ce` 仍做整篇编译检查。

## 自定义属性与全文搜索用例

### 用例 11：自定义属性、@query 条件与 notee search

**操作**

- [ ] 终端运行 `notee inspect ~/notee-playground/学习示例.md`：确认输出里有 `properties:` 和 `priority=P2 status=doing`；加 `--json` 看 `properties` 对象。
- [ ] 运行 `notee search 示例 --root ~/notee-playground`：看 grep 风格输出；再分别试 `notee search 示例 --property status=doing --root ~/notee-playground`、`notee search 示例 --collection 学习 --tag 示例 --root ~/notee-playground`、`notee search '示例|手册' --regex --root ~/notee-playground`、`notee search 示例 --limit 1 --root ~/notee-playground`。
- [ ] 在任意目录运行 `notee search 示例`（不带 `--root`）：默认搜所有已登记工作区。
- [ ] 在库内笔记（如本页）执行 `:NoteeSearch 示例` 或简写 `:ns 示例`：看悬浮结果列表（路径/行号/命中词/提示有不同配色，选中行高亮）；用 `j`/`k` 选一条按 `<CR>` 跳到命中行，浮窗关闭；再试 `:ns --collection 学习 示例`、`:NoteeSearch --regex 示例` 看过滤效果；执行不带查询词的 `:NoteeSearch` 或 `:ns` 看输入提示（`Esc` 取消）；`q` 关闭浮窗。再执行 `:copen` 查看同时写入的 quickfix。
- [ ] 新建一篇笔记（可放在本库根），写：

  ```text
  # 属性查询演示
  @property collection="学习" status="doing" priority="P1"
  @query q = collection="学习" status!="done" priority>="P2" sort=-priority
  @py
  for note in q:
      print(note["title"], note["properties"])
  @end
  ```

  然后 `notee run 那篇笔记.md`。
- [ ] 改本库 `.notee-properties.json` 里 `priority` 的顺序（或删掉文件再 `notee search`/`notee run`），观察结果变化；再改回原样。写一个非法配置（例如 `{"version":1,"orders":{"sort":["a"]}}`）看加载报错，然后恢复。

**预期**

- `notee search` 字面模式空格分词、全部命中且不区分大小写；`--regex` 整条作为不区分大小写的多行正则（`^`/`$` 匹配行首尾）；`--property` 精确匹配且可重复（AND），`--collection`/`--tag` 同标志内 OR、标志间 AND；`--limit` 截断并提示总篇数；无结果显示 `（没有匹配的笔记）`；`--json` 给出 `query`/`regex`/`results`/`warnings`（单库带 `root`，多库带 `roots` 且每条结果带 `root`）。
- `:NoteeSearch`（简写 `:ns`，可带参数）只在当前笔记库内搜索，悬浮结果每行显示 `相对路径:行号  片段`（只有标题/文件名/元数据命中时显示 `(匹配标题/文件名)`，字面查询会在片段里高亮查询词）；`<CR>` 跳到对应笔记的命中行并关闭浮窗，`q`/`Esc` 关闭；同样的命中写入标题为 `NoteE: search <查询>` 的 quickfix，可用 `:cnext`/`:copen` 导航，`:co` 一并清掉。
- `@query` 的属性条件 `!=`/`>`/`>=` 按字符串精确比较或 `.notee-properties.json` 的声明顺序比较；缺该属性的笔记不匹配（含 `!=`）；`sort=-priority` 按声明顺序倒序，没有 `priority` 的笔记排最后；注入结果每项有 `properties` 字典。
- 把 `.notee-properties.json` 删掉后，数字仍按数字比较、其余按字符串；`"sort"` 是保留键，配置里声明它会让加载直接报错（TUI/查询等读库操作失败），不会悄悄忽略。

## 重置用例

### 用例 12：恢复 playground 初始内容

**操作**

- [ ] 若目录是 git 仓库，在 `~/notee-playground` 执行 `git reset --hard HEAD && git clean -fd`；或直接从 NoteE 仓库的 `playground/` 重新复制一份。

**预期**

- 回到干净的初始体验库；未提交的本地改动（包括改过的 `welcome.md`、新建的示例/随手记笔记）会被丢弃。
- `.state/` 下的执行历史 `history.jsonl` 和触发状态 `triggers.json` 被 git 忽略，默认仍会保留；想连它们一起清掉用 `git clean -fdx` 或手动删 `.state/`。
- 如果本地 git 的 `HEAD` 还没包含最新版 welcome，重置后请从 NoteE 仓库的 `playground/` 重拷，拿到本手册最新版本。
