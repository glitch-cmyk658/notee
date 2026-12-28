# 参考手册

[[welcome]] 里很多操作都在这里展开。

## 安装

把 NoteE 的 `nvim/` 目录放进 lazy.nvim，并在库根放 `.notee`。

## 语法

普通正文默认不参与执行，代码写在 `@py` 和 `@end` 之间；输入用 `@input`，查询用 `@query`。

## 自定义属性与顺序配置

`@property` 除了 `collection` 和 `tag`，还能写任意 `key="value"`（值一律字符串），例如 `@property collection="学习" tag="示例" status="doing" priority="P2"`。自定义键是 ASCII 标识符（字母或 `_` 开头，后接字母/数字/`_`/`-`），`collection`/`tag`/`sort` 保留不能占用。

本库根目录的 `.notee-properties.json` 给枚举属性声明了从小到大顺序：

```json
{
  "version": 1,
  "orders": {
    "priority": ["P3", "P2", "P1"],
    "status": ["todo", "doing", "done"]
  }
}
```

`version` 是文件格式版本（现在固定写 `1`，缺省或 `0` 当 1；以后格式不兼容升级时才加，旧程序读到更大的版本会报错而不是悄悄忽略）；`orders` 里每个数组从小到大，未列出的值排在所有声明值后面。没有声明的属性默认两边都是数字就按数值比，否则按字符串。

`@query` 支持属性条件 `key="v"`、`key!="v"`、`key>"v"`、`key>="v"`、`key<"v"`、`key<="v"`（逗号多值 OR；缺该属性的笔记不匹配，含 `!=`），并可按自定义属性排序：

```text
@query todos = collection="工作" status!="done" priority>="P2" sort=-priority
```

注入结果每项多出 `properties` 字段（`dict[str, str]`）。`notee inspect --json`、`notee links --json` 和 TUI 卡片也会带上自定义属性；`notee lsp` 会补全库内出现过的自定义属性键、值以及 `sort=key`/`-key`。

## 全文搜索

```bash
notee search 示例                          # 搜所有已登记工作区；空格分隔的多个词都要命中，不区分大小写
notee search 示例 --root ~/notee-playground
notee search '示例|手册' --regex            # 整条查询作为不区分大小写的多行正则（^/$ 匹配行首尾）
notee search 示例 --collection 学习 --tag 示例
notee search 示例 --property status=doing   # 可重复，AND；collection/tag 可重复，同标志内 OR
notee search 示例 --limit 5 --json
```

搜索范围包括文件名、标题、合集、标签、自定义属性 `key=value` 和正文原文；人类输出是 grep 风格的 `路径:行号: 片段`，只有标题/文件名/元数据命中时显示 `路径: (匹配标题/文件名)`。在 TUI 列表页按 `/` 也能搜当前库：结果页 `j/k` 选择、`Enter` 打开阅读器并滚到首个命中行、`e` 编辑、`/` 改搜索词、`Esc`/`q` 返回原列表。

## 定时触发

`@trigger at HH:MM` 是一次性触发（同一内容只触发一次，修改笔记内容后重新武装）；`@trigger every day HH:MM` 每天触发；`@trigger cron="分 时 日 月 周"` 按五字段 cron 的本地时间触发。调度由 `notee daemon` 负责，被调度的笔记里 `@input` 必须有默认值。每次运行（包括手动 `:ce` / `notee run`）都会追加到 `.state/history.jsonl`，可用 `notee history` 查看。每次定时触发后会自动发桌面通知（`notify-send`）：标题是笔记标题，正文取 stdout 第一行（没有就取已写入的 `@output` 文件名，再回退 `定时提醒 · <trigger>`）；只有标题和 `@trigger` 的纯提醒笔记不用写 `@py`，手动运行不弹通知。`notee triggers` 显示下次运行时间、每条 trigger 自己的上次结果（没有定时记录时显示最近手动运行并标 `（手动）`）和 daemon 心跳（daemon 没运行会警告）；`notee run 笔记.md --notify` 可提前试通知且不消耗 trigger 状态（运行/解析失败也会发失败通知）。daemon 把心跳写在本库 `.state/daemon.json`（每个库独立）；睡眠/关机或 daemon 停了一阵后，唤醒/重启会按上次评估到的分钟回看最近 24 小时，只补发最近一次错过的触发（通知正文以 `补发 · ` 开头，历史来源带 `（补发）`），错过时刻之后才新建/修改的一次性 `at` 会等下一次。

## 一行提醒

`notee remind 17:00 去看电路实验` 直接用一行命令设一次性提醒（已经过点就自动算明天）；`notee remind tomorrow 09:30 交作业` / `notee remind daily 08:00 吃药` 分别是明天和每天（也认中文的「明天」「每天」）；`notee remind` 列出当前提醒和服务状态；`notee remind cancel <编号>` 取消。提醒存在全局状态目录（`~/.local/state/notee/reminders.json`），不依赖笔记库，到点由 `notee daemon` 用 `notify-send` 弹桌面通知，错过会补发最近一次（`补发 · `）。

## 常见问题

解析缓存写在库根 `.state/vault-index.json`，按文件大小/mtime/ctime 自动失效，删除或损坏会自动重建，不用手动维护；`.notee-properties.json` 和 `.notee-collections.json` 是手写配置，不会被自动改写。

## 标题里有 空格 和 中文

用来测试 `[[reference#` 之后的标题补全。
