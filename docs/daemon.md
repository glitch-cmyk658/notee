# 定时触发、daemon 与提醒

**简体中文** · [English](daemon.en.md)

> 命令参数总览见 [cli.md](cli.md)；逐次实现记录见 [history.md](history.md) §7.3、§7.9、§7.10。

## @trigger、daemon 与执行历史

给笔记加上 `@trigger`，常驻的 `notee daemon` 会在到点时按和手动运行相同的链路执行它（同一个 Python 编译/执行、超时、`@output`、状态文件）：

```markdown
@trigger every day 08:00
@input who="world"

@py
print(f"早上好，{who}")
@end
```

三种写法（都是本机本地时间）：

| 写法 | 含义 |
|---|---|
| `@trigger at 21:30` | 一次性：下一次到 21:30 触发一次；同一份笔记内容不会再次触发，修改笔记内容后会重新武装 |
| `@trigger every day 21:30` | 每天 21:30 触发 |
| `@trigger cron="30 21 * * *"` | 标准五字段 cron（分 时 日 月 周）；支持 `*`、列表、`a-b` 范围、`/步长`；周日可写 `0` 或 `7`；日与周同时受限时按 Vixie cron 的“任一匹配”语义 |

- 一篇笔记可以写多个 `@trigger`；同一分钟有多个触发到期时只运行一次。
- **被 `@trigger` 调度的笔记，所有 `@input` 都必须有默认值**；缺默认值的笔记会被跳过，`notee triggers` 里显示 `disabled`。
- **桌面通知**：daemon 每定时触发一个 `@trigger` 都会调用 `notify-send --app-name=NoteE` 发系统通知。安装版使用 NoteE 图标，找不到图标时回退到系统的 `dialog-information`。这条通知自动发送（`@notify` 指令已移除，不再需要）。标题是笔记标题；正文优先取 stdout 第一条非空行（去掉行首 `#`，最多 200 字符），没有 stdout 时取已写入的 `@output` 文件名，再回退 `定时提醒 · <trigger>`；运行失败或执行前错误显示 `运行失败：…`。没有 `@py` 的提醒笔记（只有标题和 `@trigger`）会直接成功、不启动 Python。手动 `notee run` / nvim `:ce` 不弹；`notee run 笔记.md --notify` 可以按同一链路发一条测试通知（笔记解析错误、缺必填 `@input`、找不到笔记、`--input` 格式错误等执行前错误也会发 `运行失败：…` 通知；`--timeout` 这类全局用法错误仍只报命令行错误；不消耗 trigger 状态）。需要系统有 `notify-send` 和正在运行的通知服务（Noctalia 等）。每次发送最多等待 3 秒，超时会终止发送进程。这个时限不影响横幅显示时长。发送失败时，`@trigger` 静默跳过通知，`run --notify` 会提示失败，`notee remind` 会告警并在下一分钟重试。
- **提前检查一个闹钟**：`notee triggers` 会显示每个 trigger 的状态和下次运行时间、以及**这条 trigger 自己的上次运行结果**（没有定时记录时显示最近一次手动运行并标 `（手动）`），并在最上面显示 daemon 是否在运行、心跳多久前、当前这些工作区有没有被监听；daemon 没在跑时会警告 `@trigger` 不会自动触发。想验证动作或通知，用 `notee run 笔记.md --notify` 立即试一次，不用等到点。
- **错过会补发**：daemon 每分钟把心跳写到每个监听库的 `.state/daemon.json`（`heartbeat_ms` 表示还活着，`evaluated_ms` 表示上次完整评估到哪一分钟）。如果电脑睡眠/关机或 daemon 停了一阵，启动/唤醒后会按 `evaluated_ms` 回看最近 24 小时内错过的时间点，每个 trigger 只补最近一次（不会把漏掉的每个分钟刷一遍）；补发时 history 的触发表达式带 `（补发）`，桌面通知正文以 `补发 · ` 开头。错过时刻之后才新建/修改的一次性 `at` 不会补跑之前的时刻（当前分钟内新建/修改仍按准点处理），而是按 `next_run_ms` 等下一次。
- **同一个库同一时间只有一个 daemon 在跑**：daemon 每个 tick 会按库抢 `<库>/.state/daemon.lock`（flock）；抢不到就跳过该库并告警（全局 daemon 只跳过那一个库，其他库照常；`daemon --once` 走同一把锁），所以 systemd 服务在跑时临时再起 `notee daemon --root DIR` 或 `--once` 不会重复执行 trigger。心跳只由持锁的 daemon 写；不同库的锁和心跳互不干扰。
- 命令：

  ```bash
  notee triggers                              # 所有登记工作区的 @trigger + daemon 心跳 + 上次结果（--root DIR 单库）
  notee run ~/notes/电路实验.md --notify       # 立刻试跑并发一条和 @trigger 相同的通知（不动 trigger 状态）
  notee daemon                                # 常驻调度所有登记工作区（通常由 systemd 管理）
  notee history --limit 10                    # 最近执行记录（手动 + 定时，默认聚合所有工作区）
  ```

- 派生数据都在 `.state/` 下（不进入笔记扫描）：
  - `.state/<相对笔记路径>.json`：最新一次运行状态；`trigger` 为触发表达式，手动运行为 `null`。
  - `.state/history.jsonl`：每次已执行的运行追加一行（手动 `run`/`:ce` 和定时都记），最多保留约 500–550 条（超过 550 条时裁剪到最近 500 条；追加与裁剪加文件锁，避免 daemon 与手动运行并发丢记录）；历史里的 stdout/stderr 每条最多 16 KiB，完整输出仍看最新状态文件。历史是派生数据，写入失败只在 stderr 告警，不影响本次运行结果或 trigger 状态。
  - `.state/triggers.json`：调度器的内部状态（每个 trigger 上次触发的分钟、一次性 `at` 的内容指纹），删掉后最多导致一次性触发重新武装，不影响笔记正文。
  - `.state/daemon.json`：当前库的 daemon 心跳（`version`/`pid`/`heartbeat_ms`/`evaluated_ms`），只用于 `notee triggers` 判断监听状态与重启补发；删掉只会让正在运行的 daemon 下一分钟重写（或重启时只看当前分钟）。
  - `.state/daemon.lock`：每库 daemon 调度锁（flock，进程退出自动释放）；抢不到锁的 daemon 会跳过该库。
  - `.state/vault-index.json`：`@query`、TUI、`quick` 合集选择、`triggers`/daemon、`links`、`search` 共用的 Rust 侧解析缓存（相对路径、大小、mtime、ctime、标题、正文、合集/标签/自定义属性、触发器、必填输入）；按文件大小 + mtime + ctime（Unix）校验，Markdown 始终是权威数据源，删除/损坏/版本过旧会自动重建；万一在保留 mtime 的备份/恢复或粗粒度时间戳介质上遇到陈旧结果，删掉该文件即可重建。
- 库根的 `.notee-collections.json` 只记录从 TUI 显式创建的空合集（`{"version":1,"collections":["…"]}`），让没有笔记的合集也保留在合集 tab 和 `quick` 合集选择里，`notee workspace` 的合集计数也会算上；损坏或版本过新时会提示错误、不会覆盖原文件。有笔记的合集仍以笔记里的 `@property collection` 为准。
- 库根的 `.notee-properties.json` 可选地给自定义属性声明比较/排序顺序：`{"version":1,"orders":{"priority":["P3","P2","P1"],"status":["todo","doing","done"]}}`（数组从小到大，只影响 `@query` 条件与排序；未知值排在声明值之后；缺省或 `version:0` 当 1，`>1` 或格式错误会报错拒绝；没有该文件时数字按数值、其余按字符串比较）。
- 长期运行：`notee daemon` 是普通前台进程，不依赖特定 init 系统或桌面环境。你可以把它放进自己的自启动方式（会话启动脚本、tmux 等）；如果你用 systemd，仓库另附 [`packaging/notee-daemon.service`](../packaging/notee-daemon.service) 用户服务模板作为可选集成：

  ```bash
  cp packaging/notee-daemon.service ~/.config/systemd/user/
  # 编辑其中的 /path/to/notee 和 /path/to/vault
  systemctl --user daemon-reload
  systemctl --user enable --now notee-daemon.service
  journalctl --user -u notee-daemon.service -f
  ```

  一个服务实例就够：不带 `--root` 时 daemon 每分钟重读工作区登记表，盯住所有已登记库（新登记的库下一分钟自动纳入，移出登记表则停止盯）；想只盯单库就加 `--root DIR`。`notee workspace` 可随时查看/增删登记表。同一个 daemon 也负责投递 `notee remind` 的提醒；提醒不依赖工作区，即使没有登记任何库，daemon 也会继续投递提醒（只是会提示还没有登记工作区）。每个库的定时执行在各自线程里跑，某个库里的笔记跑得久不会拖慢其他库或提醒投递（同一个库上一轮没结束时这一分钟会跳过，结束后下一分钟补发）。

## 一行提醒（notee remind）

不想建笔记、不想进库，只想要个闹钟：

```bash
notee remind 17:00 去看电路实验        # 今天 17:00；已经过点就自动算明天
notee remind tomorrow 09:30 交作业      # 明天 09:30（也可以写「明天 09:30 交作业」）
notee remind daily 08:00 吃药           # 每天 08:00（也可以写「每天 08:00 吃药」）
notee remind                            # 查看当前提醒（带编号）和提醒服务状态
notee remind cancel 3                   # 取消编号 3 那条
```

- 时间用 24 小时制 `HH:MM`（`8:00` 也行），并且必须放在最前面（`daily`/`tomorrow`/`每天`/`明天` 可选地放在时间前）；时间后面的词都算提醒内容，通常不用额外加引号（想保留多余空格或词里带 `-` 等特殊字符时按 shell 习惯加引号）。如果内容里有像选项一样的词（以 `-` 开头）或字面量 `--json`，在内容前加 `--` 分隔：`notee remind 17:00 -- -x内容`。不带前缀的是“下一个 `HH:MM`”：今天还没到就是今天，已经过了就自动算明天。
- 提醒独立保存在 `~/.local/state/notee/reminders.json`（遵循 `XDG_STATE_HOME`），不依赖任何笔记库/工作区；跟笔记的 `@trigger` 是两套东西，互不影响。
- 到点由常驻 daemon（`notee-daemon.service` 或 `notee daemon`）发桌面通知，走和 `@trigger` 同一套 `notify-send` 链路：标题是提醒内容，正文是 `定时提醒 · 每天 08:00` / `定时提醒 · 今天 17:00`。`notee remind` 顶部显示提醒服务是否在运行，没运行会明确提示到点不会弹；加提醒时若服务没在跑也会在 stderr 提醒。
- 错过会补发：电脑睡眠/关机或 daemon 停了一阵后，一次性提醒会在 daemon 下次运行时补一次；每天提醒只补最近一次（不会把漏掉的几天都刷一遍）。补发通知正文以 `补发 · ` 开头；`notee remind` 列表里的每天提醒会带「上次 时间」。如果当时 `notify-send` 失败（通知服务没就绪等），提醒不会被吞掉：daemon 会告警并在下一分钟重试，直到发出去才把一次性提醒移除/记上次时间。
- 一次性提醒触发后自动从列表消失；每天提醒保留，编号稳定不重用（取消 #2 后剩下的还是 #1/#3/#4）。
- 多个 daemon 同时运行时，提醒的读取→通知→回写全程用文件锁串行，不会重复弹。daemon 每分钟把提醒服务心跳写到 `~/.local/state/notee/remind-daemon.json`。
