# NoteE 体验区

这里是一个独立的测试库：根目录有 `.notee` 标记，可以随便改，坏了也不影响你的主笔记库（`~/notes`）。

```bash
cd ~/notee-playground
nvim welcome.md
```

`welcome.md` 是按「操作 / 预期」整理的用例手册，覆盖双链跳转、未解析链接新建、双链补全、反向链接、链接统计、代码笔记、TUI 与搜索、随手记、定时触发/执行历史和实时语法检查（LSP）。

想恢复初始内容：如果这个目录是 git 仓库，用 `git reset --hard HEAD && git clean -fd`（未提交的本地改动会丢失）；
否则从 NoteE 仓库的 `playground/` 重新复制一份。想拿到仓库里最新的 playground 模板，也可以直接重拷。

## TUI / 随手记

```bash
notee tui --root ~/notee-playground
notee quick --root ~/notee-playground
# 在任意目录（不带 --root 时默认作用于所有已登记工作区）
notee workspace
notee quick
notee search 示例 --root ~/notee-playground
notee search 示例      # 搜所有已登记工作区
```

## 定时触发与执行历史

```bash
notee triggers --root ~/notee-playground
notee daemon --root ~/notee-playground        # 仅在 triggers 显示未监听时另开终端运行，按 <C-c> 停止
notee run ~/notee-playground/trigger-demo.md --notify   # 立刻发一条测试通知
notee history --root ~/notee-playground --limit 5
# 全局（所有已登记工作区）
notee triggers
notee history --limit 5
```
