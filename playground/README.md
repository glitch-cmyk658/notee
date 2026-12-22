# NoteE 体验区

这里是一个独立的测试库：根目录有 `.notee` 标记，可以随便改，坏了也不影响你的主笔记库。

```bash
cd ~/notee-playground
nvim welcome.md
```

想恢复初始内容：如果这个目录是 git 仓库，用 `git reset --hard HEAD && git clean -fd`；
否则从 NoteE 仓库的 `playground/` 重新复制一份。

## TUI / 随手记

```bash
notee tui --root ~/notee-playground
notee quick --root ~/notee-playground
```
