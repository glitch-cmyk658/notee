# NoteE 操作指南

## 双链补全怎么用

1. 插入模式输入 `[[`，弹出文件名列表；直接打字过滤，`Tab` 接受。
2. 接受后光标停在 `]]` 前面，输入 `#` 就会弹出这篇笔记的标题，再 `Tab` 接受。
3. 输入 `[[#` 补全当前笔记里的标题。
4. 在已有链接里修改也会提示；`|` 后面是显示文本，不再弹补全。

## 键位速查

| 键 | 作用 |
| --- | --- |
| `<CR>` / `gd` | 跳转 |
| `<C-o>` | 回到跳转前 |
| `n`（未解析链接上） | 选择合集（可新建/不归类）后新建目标笔记 |
| `<C-b>` | 反向链接浮窗（当前笔记被谁引用） |
| `K` | LSP hover：看指令语法说明 / 双链目标信息 / `@py` Python 类型与文档 |
| `:links` | 链接统计浮窗（按合集统计 + 坏链列表） |
| `:ce` | 运行当前笔记的 Python 块 |
| `:ck` | 只做语法检查 |
| `:co` | 清掉运行输出 |

回到 [[welcome]]；也可以跳到 [[reference#标题里有 空格 和 中文]] 试试带空格的标题。

## 实时语法检查（LSP）

在 `.notee` 库内打开 Markdown 笔记时，nvim 插件会自动启动 `notee lsp`：

1. 写错指令（例如行首 `@propery`、`@trigger cron="99 99 * * *"`、没写 `@end` 的 `@py` 块）时，对应行会立刻标红并进入 `vim.diagnostic`（LazyVim 下显示为虚拟文本/符号列）；改对后马上消失，不用保存，一次会报出全部错误。
2. 光标移到行首的 `@` 指令上按 `K` 看该指令的语法说明；移到 `[[双链]]` 上按 `K` 看目标路径、标题和锚点（断链/多义会给原因）；移到 `@py` 代码上按 `K` 看 Python hover（`@input`/`@query` 变量也带类型）。
3. 行首输入 `@` 会补全指令名；`@property`/`@query` 后补全 `collection`/`tag`（`@query` 还有 `sort`）以及库内出现过的自定义属性键（如 `priority`、`status`）；条件操作符后补值（自定义属性值来自 `.notee-properties.json` 和笔记观测值），`sort` 也会补全 `key`/`-key`（等号/引号/逗号会自动触发，空格后的键名菜单按 `<C-Space>`）。
4. `@py` 块里写 Python：输入 `.`、`[`、`"`、`'` 会自动弹补全（`<C-Space>` 手动弹），`Tab` 接受；`gd` 跳到同块里定义的函数（对注入的 `@input`/`@query` 变量或查询结果字段会跳回对应指令行）；类型/语法错误实时标出（来源 `basedpyright`），和 NoteE 自己的诊断一起显示，改对就消失。只对 `@py` 代码行生效，块外和普通 Markdown 不会弹 Python 补全；没写 `@end` 的未闭合 `@py` 块也能补全。
5. Python 代理用 basedpyright（`uv tool install basedpyright` 装到 `~/.local/bin`，也会自动找 `pyright-langserver`）；没装时只提示一次，NoteE 原有功能照常。`NOTEE_PY_LSP` 可覆盖启动命令，`NOTEE_PY_LSP=""` 禁用。想关掉整个 LSP 自动启动：`require("notee").setup({ lsp = false })`；`:ck` 仍是整篇离线语法检查，断链高亮由插件自己负责。

## TUI 与随手记

在终端里运行 `notee tui --root ~/notee-playground` 直接进本库；在任意目录直接运行 `notee tui` 会先到工作区选择页（`Enter` 打开并恢复上次合集、`a` 输入路径新建/添加工作区、`q` 退出），选择页只列登记过的库（`notee workspace` 列出路径、`notee workspace add DIR` 添加、`notee workspace remove DIR` 移出登记）。库内顶部合集 tab（`h`/`l` 或 `Tab` 切换）、卡片列表（标题、标签、自定义属性 `key=value`、时间与预览）、`/` 全文搜索当前库（输入词回车进结果页，`j/k` 选择、`Enter` 打开阅读器并滚到首个命中行、`e` 编辑、`/` 改搜索词、`Esc`/`q` 返回列表）、`n` 输入标题在当前合集新建笔记、`c` 输入名字新建合集（空合集也会保留在库根 `.notee-collections.json`，退出重开仍在）、`e` 用外部编辑器编辑当前笔记（列表里改选中的、阅读器里改正看的；`$VISUAL`/`$EDITOR`/`nvim`，退出后自动刷新并保持位置）、`t` 触发器浮层（`j/k` 选择、`Enter` 打开对应笔记、`r` 刷新、`Esc`/`q` 关闭）、`w` 切工作区、`Enter` 进入只读阅读器（Markdown/Python 语法高亮、`j/k`/`PgUp`/`PgDn` 滚动）、`q` 退出。
`notee tui --cwd-file PATH` 退出时会把当前工作区根目录写进 `PATH`；在 fish 里包一层（和 yazi 的 `--cwd-file` 一样）就能在 `q` 退出后让当前 shell 留在所选工作区目录：

```fish
function notee
    if test (count $argv) -eq 0; or test "$argv[1]" = tui
        set -l tmp (mktemp -t notee-cwd.XXXXXX)
        command notee $argv --cwd-file="$tmp"
        set -l cwd (string trim -- (cat -- "$tmp" 2>/dev/null))
        rm -f -- "$tmp"
        if test -n "$cwd"; and test -d "$cwd"; and test "$cwd" != "$PWD"
            cd -- "$cwd"
        end
    else
        command notee $argv
    end
end
```

`notee quick` 会在当前终端里用 nvim 写随手记；不带 `--root` 时退出后先选工作区再选合集（草稿放全局状态目录 `~/.local/state/notee/quick-draft.md`），`notee quick --root ~/notee-playground` 跳过工作区选择直接选合集。

## 自定义属性与全文搜索

`@property` 可写任意 `key="value"`（如 `status="doing" priority="P2"`）；本库根 `.notee-properties.json` 的 `orders` 声明 `priority`/`status` 的从小到大顺序。`@query` 支持 `= != > >= < <=` 属性条件和 `sort=key`/`-key`；`notee search 示例 --root ~/notee-playground` 跨笔记全文搜索（`--regex`/`--collection`/`--tag`/`--property`/`--limit`/`--json`，不带 `--root` 搜所有已登记工作区）。细节见 [[reference]]。

## 一行提醒

`notee remind` 不需要库也不需要建笔记，任何目录都能用：

```text
notee remind 17:00 去看电路实验
notee remind tomorrow 09:30 交作业
notee remind daily 08:00 吃药
notee remind
notee remind cancel 3
```

到点由常驻 daemon 弹桌面通知；`notee remind` 顶部会显示提醒服务是否在运行；睡眠/关机后错过的一次性提醒会补发一次，每天提醒只补最近一次（通知带 `补发 · `）。

## 定时触发与执行历史

在任意目录运行 `notee triggers` 会列出所有已登记工作区的 `@trigger`、状态、下次运行时间、每条 trigger 自己的上次结果和笔记标题（按工作区分组；`--root ~/notee-playground` 只看本库），最上面一行显示 daemon 是否在运行、心跳多久前、有没有监听当前工作区——没在跑时会明确警告 `@trigger` 不会自动触发。常驻的 `notee daemon` 默认盯所有已登记工作区并每分钟重读登记表；想在 playground 试触发，先看 `notee triggers --root ~/notee-playground` 顶部：如果已经显示「运行中」且监听本库（例如全局 systemd 服务已经把它纳入），就直接等到点；只有显示未运行/没有心跳时，才在另一个终端运行 `notee daemon --root ~/notee-playground`（等下一分钟或到点，看完 `<C-c>` 停止）。同一个库有 flock 锁，即使重复起 daemon 也不会重复执行（后来者会跳过该库并告警）。想立刻验证动作和通知，用 `notee run 笔记.md --notify`，它走和定时触发相同的 `notify-send` 链路，但不消耗 trigger 状态，手动不加 `--notify` 则不弹通知。睡眠/关机或 daemon 停了一阵后，唤醒/重启会补发最近 24 小时内错过的最近一次触发（通知带 `补发 · `，历史来源带 `（补发）`）。`notee history` 默认聚合所有工作区（`--root` 可缩小范围）。示例见 [[trigger-demo]]。
