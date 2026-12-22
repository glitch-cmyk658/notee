# NoteE 体验区

这里是一个独立的测试库：根目录有 `.notee` 标记，可以随便改，坏了也不影响你的主笔记库（`~/notes`）。

```bash
cd ~/notee-playground
nvim welcome.md
```

`welcome.md` 是按「操作 / 预期」整理的用例手册，覆盖双链跳转、未解析链接新建、双链补全、反向链接、链接统计、代码笔记、TUI 和随手记浮窗。

想恢复初始内容：如果这个目录是 git 仓库，用 `git reset --hard HEAD && git clean -fd`（未提交的本地改动会丢失）；
否则从 NoteE 仓库的 `playground/` 重新复制一份。想拿到仓库里最新的 playground 模板，也可以直接重拷。

## TUI / 随手记

```bash
notee tui --root ~/notee-playground
notee quick --root ~/notee-playground
```
