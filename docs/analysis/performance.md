# 资源占用：实测基线与功能估算

> 2026-12-31 在 CachyOS / Linux x86_64 上对比了 v0.1.0 与本轮修复的 release 构建。小库与可选 Python 服务的数据保留 2026-12-29 的测量值。第 2 节的候选功能估算沿用当时的基线。

## 1. 实测基线

### 二进制大小

```text
target/release/notee   6.3 MB
text 4,777,533 B   data 278,504 B   bss 1,280 B
```

### 进程内存

| 进程 | 场景 | VmRSS | RssAnon | RssFile |
|---|---|---:|---:|---:|
| `notee tui` | 小库：32 篇 / 126 KB Markdown | 6.2 MB | 1.2 MB | 5.0 MB |
| `notee tui` | 中型库：87 篇 / 2.05 MB Markdown | 12.0 MB | 6.5 MB | 5.5 MB |
| `notee daemon` | 同时监听上述两个库（约 2.2 MB Markdown） | 16.8 MB | 11.0 MB | 5.7 MB |
| `notee lsp` | 空载（未加载库） | 5.1 MB | 0.6 MB | 4.5 MB |
| `basedpyright-langserver`（可选） | Python 包装进程 | 16.9 MB | 5.9 MB | 11.1 MB |
| Node（basedpyright 服务） | `langserver.index.js --stdio` 空载 | 95.5 MB | 50.9 MB | 44.6 MB |
| `basedpyright` 安装目录 | uv tool 安装 | **225 MB 磁盘** | — | — |

说明：

- RSS 包含共享库和文件映射，不等于私有增量内存；私有增量更接近 `RssAnon`。
- `Vault` 会把全部笔记正文读入内存（`NoteRecord.text`），因此 TUI/daemon 的增长主要来自 Markdown 正文。实测 2 MB 正文让 TUI 私有内存从 1.2 MB 涨到 6.5 MB，约为原文的 2.5～3 倍（含解析分配与分配器保留）。
- `LinkIndex`（LSP 使用）只保存标题、属性、标题列表、两行预览、链接和反链，不保存全文，所以 LSP 内存不会按正文大小线性膨胀。
- basedpyright 是 `@py` Python LSP 的可选外部依赖，不属于 NoteE 二进制；不安装时 NoteE 功能照常，只是没有 Python 补全/类型诊断。

### v0.1.0 发布后复测

每个构建使用独立临时目录，生成 1,000 篇各 20 KiB 的 Markdown，正文合计约 19.5 MiB。下表为 5 轮的中位数。冷、热指 NoteE 索引是否存在，操作系统页缓存不清空。

| 场景 | v0.1.0 峰值 | 修复后峰值 | v0.1.0 耗时 | 修复后耗时 |
|---|---:|---:|---:|---:|
| `triggers` 首次建索引 | 67.1 MiB | 26.6 MiB | 76.4 ms | 80.0 ms |
| `triggers` 复用索引 | 66.7 MiB | 46.3 MiB | 63.3 ms | 42.5 ms |
| 改动 1 篇后运行 `triggers` | 103.9 MiB | 46.1 MiB | 91.0 ms | 73.4 ms |
| `daemon` 复用索引，完成首轮 | 127.5 MiB | 46.2 MiB | 104.6 ms | 42.3 ms |
| `run` 查询全部正文并由 Python 校验 | 86.8 MiB | 53.6 MiB | 277.3 ms | 264.9 ms |

- 单次命令用 Linux `wait4` 读取峰值 RSS。小库的读数可能包含执行前 Python 启动器的内存，脚本会把接近启动器 RSS 的数值标为上界。查询包含 Python，峰值取单个进程最高值，不能当作整个进程树的同时占用。
- daemon 使用普通文本模式。脚本每 5 ms 检查一次心跳，在首轮完成约 50 ms 后读取 `/proc/<pid>/status`。此时 RSS 从 67.2 MiB 降至 27.8 MiB。表中峰值取 `VmHWM`。该结果只覆盖单库启动，长期驻留和并发多库需要另测。
- `Vault::load` 直接接收缓存中的笔记，写回时借用记录、分块序列化并原子替换。磁盘格式仍为 v3。首次建索引的耗时在这组样本中增加了 3.6 ms，主要收益是降低峰值内存。
- daemon 由首轮调度扫描工作区，启动日志只列工作区。Python 执行数据流式写入临时文件。多个编辑器缓冲区合并后只重建一次查找表。
- 读取已有索引仍会同时保留 JSON 输入和反序列化结果。编辑一篇仍需写回完整索引。多条覆盖全库的 `@query` 也会各自持有结果。

复测需要 Linux、Python 3 和 release 二进制。在仓库根目录运行以下命令。可在命令中传入多个二进制路径来对比版本。

```bash
cargo build --release --locked
python3 scripts/bench-vault.py target/release/notee --runs 5
```

[测试脚本](../../scripts/bench-vault.py) 可用 `--notes` 和 `--kib` 调整规模。它为每个构建设置独立的 HOME，只执行脚本生成的笔记。

### `.state/` 磁盘占用

| 库 | Markdown 大小 | `.state/vault-index.json` | 比例 |
|---|---:|---:|---:|
| 小库 | 126 KB | 135 KB | 约 1.07× |
| 中型库 | 2.05 MB | 2.1 MB | 约 1.07× |

`history.jsonl` 在有效记录超过 550 条时裁剪到最近 500 条（每条约最多 16 KiB stdout/stderr），当前主库只有几 KB；触发器状态和心跳都是小文件。

### 复现方法

```bash
ls -lh target/release/notee
size target/release/notee

# 在 tmux 或终端启动 TUI 后查看进程
grep -E 'VmRSS|VmSize|RssAnon|RssFile' /proc/<pid>/status

# daemon / LSP 同理；基于进程号读取 status
ls -lh ~/your-vault/.state/ ~/your-vault/.state/rendered/ 2>/dev/null
```

## 2. 全部候选功能做完后的估算

范围包括：`notee doctor`、属性驱动今日/待办视图、TUI 结构化搜索、LSP 快速修复、标题锚点级依赖，以及响应式上下游联动 + 双链依赖。[双链草案](reactive-links.md)第 1.2 节验证了计算耗时，尚未验证自动化需求。下表按包含自动重算的情况估算。

| 部分 | 当前实测 | 全部做完后估算（按轻量目标） | v0.1.0 加载方式的风险 | 主要变量 |
|---|---:|---:|---:|---|
| release 二进制 | 6.3 MB | **7–8 MB** | — | 业务代码增量几百 KB；若引入 `notify`/`sha2` 等 crate 可能到 8–9 MB |
| NoteE 安装占用 | 约 7 MB | **8–10 MB** | — | 二进制 + nvim Lua 插件 + systemd 模板 + 文档；不含 basedpyright |
| TUI 常驻 RSS | 6.2–12.0 MB | **7–10 MB**（小库）<br>**12–20 MB**（2 MB 库） | 20 MB 库会随全文常驻显著上升（估 60 MB+） | 几乎全部来自已加载的笔记正文 |
| daemon 常驻 RSS | 16.8 MB（2.2 MB 实库） | 当前规模 **10–20 MB**<br>20 MB 库 **15–30 MB**<br>tick 峰值目标 **30–50 MB** | 20 MB 库 **60–100 MB**（实测约 65 MB RSS / 约 124 MB 峰值） | 是否常驻全文、`Vault::load` 的复制次数 |
| `notee lsp`（仅 NoteE） | 5.1 MB 空载 | **7–15 MB**（典型库） | — | LinkIndex 元数据，不含全文 |
| basedpyright（可选） | 约 112 MB RSS / 225 MB 磁盘 | 不变 | — | 现有 `@py` LSP 的大头，新功能不增加 |
| `notee doctor` / `agenda` 等一次性 CLI | — | **0 常驻**；峰值随优化后的加载路径下降 | 旧版单库测量约 65 MB 峰值 | 执行期间加载 Vault/索引，进程退出即释放 |
| `@py` 自动重算时 | — | 短暂增加 **10–30 MB** | — | 仅 Python 子进程执行期间存在，取决于脚本本身 |
| `.state/` 磁盘 | 约原文 1.07× | 约原文 **1.1–1.3×** | — | 依赖快照 + 每个响应式下游的渲染结果 JSON |

> 本表保留原始容量估算。单库加载路径的修复及复测见第 1 节。

### 2.1 二进制

新增部分主要是业务逻辑，不依赖大型框架：

- `doctor`、agenda 视图、结构化搜索、LSP code actions：合计预计只增加几百 KB 编译产物；
- 响应式监听可以复用已有 `libc` 做 inotify，或在 daemon 内轮询 mtime/ctime，不一定要引入 `notify`；
- 哈希可以避免重依赖，或按需要加一个轻量 crate；
- 测试代码和文档不进入发布二进制。

所以合理预期是 **7 MB 上下，最坏 8–9 MB**；真正巨大的磁盘占用来自可选的 basedpyright（225 MB），且与这些功能无关。

### 2.2 TUI

新增视图复用已加载的笔记列表：

- 今日/待办视图：只做线性过滤与排序，不复制正文；
- 结构化搜索：搜索条件和结果只存在于本次搜索，退出即释放；
- [结果预览](reactive-links.md)只读取当前笔记的一份 `.state/rendered/v1/*.cache`。输出与错误各限 16 KiB，输入摘要另计。含查询时需要再扫描一次库，见下方实测。

因此 TUI 内存仍主要由 Vault 中的 Markdown 正文决定。

### 2.3 daemon（响应式联动的主要新增负担）

如果监听、依赖推导、重算全部并进现有 daemon，就不需要额外常驻进程。响应式 daemon 的常驻状态应限制在：

- 各库的轻量 `LinkIndex`（路径、标题、合集、属性、标题行、预览、链接与反链）和监听状态；
- 显式声明的依赖边（每条预计几十到几百字节）。
- 文件时间戳/哈希、脏标记与节哈希；
- 渲染结果摘要。完整的最近一次 stdout 仍在 `.state/<相对笔记路径>.json` 中。

**硬约束**：daemon 不常驻全库正文（`NoteRecord.text`）。只有真正需要执行的下游和它实际引用的上游，才按需读入正文，执行完释放。`vault-index.json` 可以继续作为磁盘缓存，但 daemon 不长期持有它反序列化后的全文副本。

按这个约束，20 MB 单库的常驻目标是 15–30 MB，单轮峰值目标是 30–50 MB。复测已覆盖首轮，跨多个调度周期的内存占用仍需验证。

### 2.4 LSP

NoteE 的 LSP 只缓存 `LinkIndex`，不加载全文；快速修复只在收到 `codeAction` 请求时生成临时编辑，几乎不增加常驻内存。开启 Python 代理后，basedpyright 的约 112 MB RSS 才是主要成本；它本来就有，且可关闭/不安装。

### 2.5 一次性命令与脚本执行

`doctor`、`agenda`、`search` 等每次都是独立短命进程，峰值取决于加载的库大小，退出即释放，**不增加常驻内存**。响应式重算触发 `@py` 时，执行期间会出现 Python 子进程的临时内存；这跟手动 `notee run` 一样，不是常驻成本。

## 3. 压低内存的前提与实现选择

1. **减少正文复制（已完成首轮优化）**。后续在多库并发和大查询场景下，分别测量热缓存读取、查询结果分配及 Python 子进程开销。
2. **daemon 只常驻轻量索引**：tick 之间只保留 `LinkIndex`、依赖图、时间戳/哈希和渲染状态摘要；需要执行某篇笔记时再按需读取它和上游正文，执行完释放。
3. 不把 `.state/rendered/` 的全部结果装入内存，只读当前查看笔记的一份结果。
4. 按需解析数据依赖声明，复用双链解析规则。第一版无需额外的全库依赖文件。
5. 大输出的渲染结果按上限截断或落盘引用。
6. 保持 basedpyright 为可选依赖，不随 NoteE 打包。

## 4. 结论

全部做完后，NoteE 仍然是**二进制约 7 MB** 的轻工具。按上面的轻量约束实现，典型常驻进程应在**十几到三十 MB RSS**；20 MB 大库的 daemon 目标也是常驻 15–30 MB、tick 峰值 30–50 MB，而不是容忍 60–100 MB 常驻。

推送式联动需要评估依赖图和文件监听状态的额外常驻成本。第 1 节的优化独立于是否启用联动。

如果只做声明式查询、原生只读视图和按需渲染缓存，不启用推送式重算，daemon 不需要常驻依赖图和文件监听状态，常驻内存会更接近当前规模。随库规模增长的主要变量仍是 Markdown 正文；磁盘上真正的大头是可选的 basedpyright，而不是 NoteE 本体或 `.state/`。


## 结果预览实测

2026-12-31，Linux x86_64，release 构建，临时库中两篇采样笔记和一篇报告，取 5 次中位数。下面的命令在大库中额外生成 1,000 篇各 20 KiB 的无关笔记。

```bash
python3 scripts/bench-render.py target/release/notee --preview --runs 5
python3 scripts/bench-render.py target/release/notee --preview --extra-notes 1000 --runs 5
```

| 操作 | 3 篇 | 1,003 篇 |
|---|---:|---:|
| 运行含 10,000 次重采样的报告 | 1,382 ms | 1,412 ms |
| `preview --cached` 只读旧结果 | 1.9 ms | 1.9 ms |
| `preview` 含查询核对 | 1.7 ms | 28.3 ms |

两条预览命令分别计时，包含进程启动和 JSON 解析。小库差值在启动耗时的波动范围内。大库核对的峰值 RSS 约 26.5 MiB。Linux `wait4` 统计可能包含执行前 Python 父进程占用，约 20 MiB 以下的读数仅作上界。

另用 110 × 36 的伪终端测试已打开的 TUI 工作区。测试报告执行一次空结果查询，库中另有 1,000 篇各 20 KiB 的笔记。按 Enter 到显示旧结果约 0.9 ms，到显示核对结果约 66 ms，进程峰值 RSS 从 45.4 增到 48.1 MiB。包括终端输出，不含启动和打开库。等待核对时按 16 ms 间隔检查，空闲时恢复 200 ms。
