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

在终端里运行 `notee tui --root ~/notee-playground` 直接进本库；在任意目录直接运行 `notee tui` 会先到工作区选择页（`Enter` 打开并恢复上次合集、`q` 退出）。库内顶部合集 tab（`h`/`l` 或 `Tab` 切换）、卡片列表、`t` 触发器浮层（`j/k` 选择、`Enter` 打开对应笔记、`r` 刷新、`Esc`/`q` 关闭）、`w` 切工作区、`Enter` 进入只读阅读器（Markdown/Python 语法高亮、`j/k`/`PgUp`/`PgDn` 滚动）、`q` 退出。
`notee quick --root ~/notee-playground` 会在当前终端里用 nvim 写随手记，退出后选合集收纳。

## 定时触发与执行历史

在库根运行 `notee triggers --root ~/notee-playground` 查看所有 `@trigger`、状态、下次运行时间和笔记标题（按下次运行时间排序）；`notee daemon --root ~/notee-playground --once` 执行当前分钟到期的笔记；`notee history --root ~/notee-playground` 查看最近的执行记录。每个 `@trigger` 被 daemon 定时触发后都会自动发一条桌面通知（`notify-send`，标题=笔记标题，正文取 stdout 第一行，没有就显示定时提醒），手动运行不弹。示例见 [[trigger-demo]]。
