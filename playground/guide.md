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
| `:links` | 链接统计浮窗（按合集统计 + 坏链列表） |
| `:ce` | 运行当前笔记的 Python 块 |
| `:ck` | 只做语法检查 |
| `:co` | 清掉运行输出 |

回到 [[welcome]]；也可以跳到 [[reference#标题里有 空格 和 中文]] 试试带空格的标题。

## TUI 与随手记

在终端里运行 `notee tui --root ~/notee-playground` 直接进本库；在任意目录直接运行 `notee tui` 会先到工作区选择页（`Enter` 打开并恢复上次合集、`a` 输入路径新建/添加工作区、`q` 退出），选择页只列登记过的库（`notee workspace` 列出路径、`notee workspace add DIR` 添加、`notee workspace remove DIR` 移出登记）。库内顶部合集 tab（`h`/`l` 或 `Tab` 切换）、卡片列表、`n` 输入标题在当前合集新建笔记、`t` 触发器浮层（`j/k` 选择、`Enter` 打开对应笔记、`r` 刷新、`Esc`/`q` 关闭）、`w` 切工作区、`Enter` 进入只读阅读器（Markdown/Python 语法高亮、`j/k`/`PgUp`/`PgDn` 滚动）、`q` 退出。
`notee tui --cwd-file PATH` 退出时会把当前工作区根目录写进 `PATH`；在 fish 里包一层（和 yazi 的 `--cwd-file` 一样）就能在 `q` 退出后让当前 shell 留在所选工作区目录：

```fish
function notee
    if test (count $argv) -ge 1; and test "$argv[1]" = tui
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

## 定时触发与执行历史

在任意目录运行 `notee triggers` 会列出所有已登记工作区的 `@trigger`、状态、下次运行时间和笔记标题（按工作区分组；`--root ~/notee-playground` 只看本库，`--last` 只看最近使用的库）。`notee daemon --root ~/notee-playground --once` 只检查本库当前分钟到期项；不带 `--root` 的 `notee daemon --once` 检查所有已登记工作区；常驻的 `notee daemon` 默认盯所有已登记工作区并每分钟重读登记表。`notee history` 默认聚合所有工作区（`--root`/`--last` 可缩小范围）。每个 `@trigger` 被 daemon 定时触发后都会自动发一条桌面通知（`notify-send`，标题=笔记标题，正文取 stdout 第一行，没有就显示定时提醒），手动运行不弹。示例见 [[trigger-demo]]。
