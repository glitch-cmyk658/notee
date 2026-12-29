# 资源占用：实测基线与功能估算

> 本文区分**实测**与**估算**。实测数据采集于 2026-12-29，release 构建，本机（CachyOS / Linux）；其中包含一组 20 MB 合成库压测，用来暴露当前 `Vault::load` 的峰值和分配器保留特性。候选功能尚未实现，对应数字是数量级估算，不是承诺。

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

### 20 MB 合成库压力测试（当前加载方式）

在临时目录构造 1000 篇、每篇约 20 KB 的合成 Markdown 库（总计约 20 MB，生成的 `.state/vault-index.json` 也约 20 MB），对当前 release 测量：

| 场景 | 结果 |
|---|---:|
| `notee triggers --root` 单次峰值（冷/热缓存） | 约 65 MB |
| `notee daemon --root` 热缓存启动后 `VmRSS` | 约 65 MB（`RssAnon` 约 60 MB） |
| 同一 daemon 的 `VmHWM` 峰值 | 约 124 MB |
| `notee daemon --root` 冷启动后 `VmRSS` | 约 6–66 MB 间波动 |

说明：

- `Vault::load` 加载时会同时持有反序列化后的旧缓存、克隆出的 `cache`、带正文克隆的 `notes`、待写回的 `fresh`，写缓存时还有整份 JSON 缓冲；20 MB 原始正文在单次加载时即可放大到 3～5 倍，daemon 启动阶段叠加两次加载后峰值可到约 6 倍。
- daemon 启动时会先用 `list_triggers` 加载一次库，首轮 tick 再加载一次，因此热缓存下 `VmHWM` 可到约 124 MB。
- tick 结束后活对象很少，但 glibc 分配器不一定把释放的页还给系统，所以热缓存后 `VmRSS` 可停在约 65 MB；冷启动时是否归还并不稳定，表现为 6～66 MB 波动。
- 这些数字说明：**当前 `Vault::load` 的加载方式不适合直接作为大库 daemon 的常驻模型**；它们是实现风险，不是响应式功能必需的成本。

### `.state/` 磁盘占用

| 库 | Markdown 大小 | `.state/vault-index.json` | 比例 |
|---|---:|---:|---:|
| 小库 | 126 KB | 135 KB | 约 1.07× |
| 中型库 | 2.05 MB | 2.1 MB | 约 1.07× |

`history.jsonl` 有 500 条上限（每条约最多 16 KiB stdout/stderr），当前主库只有几 KB；触发器状态和心跳都是小文件。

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

范围包括：`notee doctor`、属性驱动今日/待办视图、TUI 结构化搜索、LSP 快速修复、标题锚点级依赖，以及响应式上下游联动 + 双链依赖。响应式主链路仍需先通过 [reactive-links.md](reactive-links.md) §1.2 的场景门槛，本表给的是“若全部实现”的上界。

| 部分 | 当前实测 | 全部做完后估算（按轻量目标） | 沿用当前加载方式的风险 | 主要变量 |
|---|---:|---:|---:|---|
| release 二进制 | 6.3 MB | **7–8 MB** | — | 业务代码增量几百 KB；若引入 `notify`/`sha2` 等 crate 可能到 8–9 MB |
| NoteE 安装占用 | 约 7 MB | **8–10 MB** | — | 二进制 + nvim Lua 插件 + systemd 模板 + 文档；不含 basedpyright |
| TUI 常驻 RSS | 6.2–12.0 MB | **7–10 MB**（小库）<br>**12–20 MB**（2 MB 库） | 20 MB 库会随全文常驻显著上升（估 60 MB+） | 几乎全部来自已加载的笔记正文 |
| daemon 常驻 RSS | 16.8 MB（2.2 MB 实库） | 当前规模 **10–20 MB**<br>20 MB 库 **15–30 MB**<br>tick 峰值目标 **30–50 MB** | 20 MB 库 **60–100 MB**（实测约 65 MB RSS / 约 124 MB 峰值） | 是否常驻全文、`Vault::load` 的复制次数 |
| `notee lsp`（仅 NoteE） | 5.1 MB 空载 | **7–15 MB**（典型库） | — | LinkIndex 元数据，不含全文 |
| basedpyright（可选） | 约 112 MB RSS / 225 MB 磁盘 | 不变 | — | 现有 `@py` LSP 的大头，新功能不增加 |
| `notee doctor` / `agenda` 等一次性 CLI | — | **0 常驻**；峰值随优化后的加载路径下降 | 20 MB 库当前约 65 MB 峰值 | 执行期间加载 Vault/索引，进程退出即释放 |
| `@py` 自动重算时 | — | 短暂增加 **10–30 MB** | — | 仅 Python 子进程执行期间存在，取决于脚本本身 |
| `.state/` 磁盘 | 约原文 1.07× | 约原文 **1.1–1.3×** | — | 依赖快照 + 每个响应式下游的渲染结果 JSON |

> 20 MB 库的 **60–100 MB 常驻**是“沿用当前 `Vault::load` 全量复制路径”的风险值，不是响应式功能的必需成本，不作为目标；压测依据见 §1。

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
- 响应式结果：阅读时只加载当前笔记对应的一份 `.state/rendered/*.json`，通常几 KB 到几十 KB，不会一次读入全库结果。

因此 TUI 内存仍主要由 Vault 中的 Markdown 正文决定。

### 2.3 daemon（响应式联动的主要新增负担）

如果监听、依赖推导、重算全部并进现有 daemon，就不需要额外常驻进程。响应式 daemon 的常驻状态应限制在：

- 各库的轻量 `LinkIndex`（路径、标题、合集、属性、标题行、预览、链接与反链）和监听状态；
- 双链推导出的依赖边（每条链接几十到几百字节）；
- 文件时间戳/哈希、脏标记与节哈希；
- 渲染结果摘要（完整 stdout 留在 `.state/rendered/`，按需读取）。

**硬约束**：daemon 不常驻全库正文（`NoteRecord.text`）。只有真正需要执行的下游和它实际引用的上游，才按需读入正文，执行完释放。`vault-index.json` 可以继续作为磁盘缓存，但 daemon 不长期持有它反序列化后的全文副本。

按这个约束，当前规模只增加几 MB；20 MB 库的常驻目标是 15–30 MB，tick 峰值目标 30–50 MB。前提是先收掉 `Vault::load` 的多份正文复制（见 §3）。若沿用当前加载方式，20 MB 库会出现 §1 的约 65 MB RSS 和约 124 MB 峰值；那是现有加载路径的实现风险，不是响应式功能的固有成本，也不作为启动响应式实现的理由。daemon 仍由现有的每库独立线程模型执行重算，慢脚本不阻塞其他库和 `notee remind`。

### 2.4 LSP

NoteE 的 LSP 只缓存 `LinkIndex`，不加载全文；快速修复只在收到 `codeAction` 请求时生成临时编辑，几乎不增加常驻内存。开启 Python 代理后，basedpyright 的约 112 MB RSS 才是主要成本；它本来就有，且可关闭/不安装。

### 2.5 一次性命令与脚本执行

`doctor`、`agenda`、`search` 等每次都是独立短命进程，峰值取决于加载的库大小，退出即释放，**不增加常驻内存**。响应式重算触发 `@py` 时，执行期间会出现 Python 子进程的临时内存；这跟手动 `notee run` 一样，不是常驻成本。

## 3. 压低内存的前提与实现选择

1. **清理 `Vault::load` 的正文复制（现有缺陷，独立修复）**：加载时不要同时持有旧缓存、克隆的 `cache`、`notes`、待写回的 `fresh` 和整份 JSON 缓冲；能移动的就不要克隆，并把“元数据/索引”与“正文”分开。它不依赖响应式是否立项，是当前 daemon、`triggers` 和一次性命令就会遇到的成本，应单独修复；不要把它当成响应式的“阶段零”。
2. **daemon 只常驻轻量索引**：tick 之间只保留 `LinkIndex`、依赖图、时间戳/哈希和渲染状态摘要；需要执行某篇笔记时再按需读取它和上游正文，执行完释放。
3. 不把 `.state/rendered/` 的全部结果装入内存，只读当前查看笔记的一份结果。
4. 依赖图能由 `LinkIndex` 实时推导时，`.state/dependencies.json` 只作为性能缓存。
5. 大输出的渲染结果按上限截断或落盘引用。
6. 保持 basedpyright 为可选依赖，不随 NoteE 打包。

## 4. 结论

全部做完后，NoteE 仍然是**二进制约 7 MB** 的轻工具。按上面的轻量约束实现，典型常驻进程应在**十几到三十 MB RSS**；20 MB 大库的 daemon 目标也是常驻 15–30 MB、tick 峰值 30–50 MB，而不是容忍 60–100 MB 常驻。

新功能中只有推送式响应式联动会增加 daemon 的常驻依赖图和文件监听状态，但主要成本来自“保留什么、何时加载”，不是功能本身。当前 `Vault::load` 的多份正文复制会把 20 MB 库推到约 65 MB RSS / 124 MB 峰值；这是当前就存在的独立缺陷，应先修，不必等响应式立项。

如果只做声明式查询、原生只读视图和按需渲染缓存，不启用推送式重算，daemon 不需要常驻依赖图和文件监听状态，常驻内存会更接近当前规模。随库规模增长的主要变量仍是 Markdown 正文；磁盘上真正的大头是可选的 basedpyright，而不是 NoteE 本体或 `.state/`。
