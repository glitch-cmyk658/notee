# 参考手册

[[welcome]] 里很多操作都在这里展开。

## 安装

把 NoteE 的 `nvim/` 目录放进 lazy.nvim，并在库根放 `.notee`。

## 语法

普通正文默认不参与执行，代码写在 `@py` 和 `@end` 之间；输入用 `@input`，查询用 `@query`。

## 定时触发

`@trigger at HH:MM` 是一次性触发（同一内容只触发一次，修改笔记内容后重新武装）；`@trigger every day HH:MM` 每天触发；`@trigger cron="分 时 日 月 周"` 按五字段 cron 的本地时间触发。调度由 `notee daemon` 负责，被调度的笔记里 `@input` 必须有默认值。每次运行（包括手动 `:ce` / `notee run`）都会追加到 `.state/history.jsonl`，可用 `notee history` 查看。写了 `@notify 文案` 的笔记在定时触发后会发桌面通知（`notify-send`）；裸 `@notify` 用 stdout 第一行当正文，手动运行不弹通知。

## 常见问题

索引是内存索引，无需手动重建。

## 标题里有 空格 和 中文

用来测试 `[[reference#` 之后的标题补全。
