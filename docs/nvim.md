# nvim 插件与 LSP

**简体中文** · [English](nvim.en.md)

> 插件源码在 [`nvim/`](../nvim/)。逐次实现记录见 [history.md](history.md) §7.1、§7.13、§7.14。

## 安装与功能

**安装**（lazy.nvim）：

```lua
{
  dir = "/path/to/notee/nvim",
  name = "notee",
  lazy = false,
  config = function()
    require("notee").setup()
  end,
}
```

把笔记目录标记为库：在目录里放一个空文件 `.notee`（例如 `~/notes/.notee`）。

**自带体验库（playground）**

仓库里带了一份独立的示例库 [`playground/`](../playground/)（自带 `.notee`、示例笔记和 `code-demo.md` 可执行笔记）。想直接体验：

```bash
cp -r playground ~/notee-playground
cd ~/notee-playground && nvim welcome.md
```

里面的 `welcome.md` 是按「操作 / 预期」整理的功能用例手册（双链、补全、反链、`:links`、`:NoteeSearch`、代码笔记、TUI 与搜索、随手记、定时触发与执行历史）；`code-demo.md` 可以 `:ce` 运行，`prompt-demo.md` 演示 `@input` 输入提示，`trigger-demo.md` 用 `cron="* * * * *"` 演示 `notee triggers` / `notee daemon` / `history`，`reference.md` 附自定义属性、`.notee-properties.json` 与 `notee search` 示例。

**命令**（库内 markdown buffer 里可用；也可用完整命令）：

| 命令 | 作用 |
|---|---|
| `:ce` | 编译并运行当前笔记（缺必填 `@input` 时会弹输入） |
| `:ck` | 只做语法检查，不执行 |
| `:co` | 关闭输出分屏并清理本插件写入的 quickfix |
| `:NoteeRun` / `:NoteeCheck` / `:NoteeClear` | 上面三个命令的完整名 |
| `:NoteeDeps` / `:NoteeDependents` | 只读查看磁盘上的 `@depends` 来源或直接使用当前笔记的报告 |
| `:NoteeRefresh` | 保存当前笔记，选择并运行一篇通过 `@depends` 直接使用它的报告 |
| `:NoteePreview` | 只读核对并在输出分屏查看上次成功结果及最近错误，不保存或执行笔记 |
| `:NoteeBacklinks` | 切换反向链接浮窗 |
| `:links` / `:NoteeLinks` | 链接统计浮窗：总数/已解析/坏链/多义/缺标题/孤儿、按合集统计、坏链列表（`<CR>` 跳到来源行） |
| `:NoteeSearch` / `:ns` | 在当前笔记库全文搜索（参数同 `notee search`：`--regex`/`--collection`/`--tag`/`--property`/`--limit`，不带查询词时提示输入）；结果同时写入 quickfix 并弹出悬浮列表（`j/k` 选择、`<CR>` 跳到命中行、`q`/`<Esc>` 关闭；路径/行号/命中词/提示分别着色，选中行高亮） |

把预算从 100 改成 120 后，执行 `:NoteeRefresh`，按库内相对路径选择余额报告。选择即表示同意运行该报告的 Python，只有一篇也需要选择。必填参数和依赖确认沿用 `:ce` 的流程，结果显示在分屏里，光标留在预算笔记。报告本身有改动时请先保存报告。若选择报告、填写参数或确认依赖期间，数据笔记或报告在磁盘上发生变化，刷新会停止。核对内容后再执行 `:NoteeRefresh`。取消选择会保留已保存的数据，不执行脚本。普通 `:w` 不会运行 Python。列表不含间接依赖、普通双链或 `@query` 匹配。

运行含 [`@depends`](cli.md#单篇笔记依赖) 的报告时，`:ce` 会先保存当前笔记，首次绑定或目标变化时列出变量、链接和实际路径。默认取消，选“运行”才执行。库内还有未保存的笔记时会提醒本次只读磁盘。上游脚本不会运行。

打开运行过的笔记时，首行下方的虚拟行先展示上次结果，再异步核对输入。当前笔记未保存，或带查询或依赖的报告所在库有未保存的 NoteE 笔记时，会显示“尚未核对”。虚拟行不会写入 Markdown。用 `require("notee").setup({ preview = false })` 关闭自动展示，仍可使用 `:NoteePreview`。

运行结果显示在底部可滚动 scratch 分屏；失败时 Python traceback 里的笔记行号会进 quickfix（`:copen`）；输出区按 `q` / `<Esc>` 关闭。

**宿主配置 API 与默认行为**

插件自己的第三方集成（blink.cmp、render-markdown.nvim、marksman）都收敛在 `nvim/lua/notee/adapters/`，缺失或不兼容时静默降级。个人 Neovim 配置只需要依赖 `notee.integration` 的少量公开函数：

| API | 作用 |
|---|---|
| `require("notee.integration").complete(buf, row, col)` | 返回当前补全上下文：`"link"`（未闭合 `[[双链]]`）、`"lsp"`（`@` 指令行或 `@py` 代码）、`nil`（普通正文 / fence / 不适用）；`buf`/`row`/`col` 省略时用当前 buffer 和光标 |
| `require("notee.integration").markdown_handlers()` | render-markdown.nvim 的 `custom_handlers` 表；未安装 render-markdown 时是无操作 |
| `require("notee").setup(opts)` | 插件配置 |

`setup(opts)` 默认值：`bin = "notee"`、`timeout = 30`、`output_height = 12`、`preview = true`、`keymaps = true`（双链/命令/运行键位）、`complete_keymaps = false`（插入模式补全键位，需要 blink.cmp）、`complete_auto_show = false`（在 `[[` 上下文自动拉起 blink 菜单）、`marksman_filter = true`、`lsp = true`。`complete_keymaps` / `complete_auto_show` 默认保守关闭：想沿用插件接管 Tab/CR 键位和自动弹菜单的行为，在个人配置里显式打开：

```lua
require("notee").setup({
  complete_keymaps = true,
  complete_auto_show = true,
})
```

`notee.complete.active()` / `active_at()` / `lsp_active()` / `lsp_active_at()` 和 `notee.markdown.custom_handlers()` 仍然保留（旧配置/测试兼容），新配置建议用上面的 `notee.integration`。

**语法高亮**

- 库内笔记自动附加 NoteE 感知高亮（不依赖 LSP）：第 0 列 `@` 指令行（`@property`/`@trigger`/`@py`/`@end` 等）标出指令名（`NoteeDirective`，默认链到 `Keyword`）、双引号字符串（`NoteeString`，链到 `String`）和数字（`NoteeNumber`，链到 `Number`）；`@py ... @end` 块内把代码交给 Python treesitter 着色（关键字/字符串/注释/数字/内建/函数调用等，`hl_group` 走 `@capture.python` 回退），不执行、不依赖 LSP。
- 按 Rust 解析器的结构规则扫描 buffer：指令只在第 0 列且不看 fence/`@py` 块内部，`\@` 不算指令，fence 最多 3 个前导空格，`@end` 行尾允许空白，未闭合的 `@py` 一直吃到文件末尾；`@py` 代码里被 markdown_inline 误当链接/代码段/强调的字符（`[str(health), "--no-color"]` 等）用去重后的 Python 捕获覆盖颜色，并用 `conceal = false` 还原被隐藏的括号/反引号/下划线/`_` 等字符；所有高亮优先级低于诊断（150），LSP 错误下划线和虚拟文本照常显示。颜色通过 `nocombine` 包装组随 `ColorScheme` 刷新。
- 刷新：`TextChanged`/`TextChangedI` 60ms 防抖，`InsertLeave`/`BufWritePost`/`BufReadPost` 立即刷新，buffer 关闭时清理定时器；没有 Python treesitter parser/query 时静默降级为只高亮指令行。`render-markdown.nvim` 等渲染插件需把渲染时的 `conceallevel` 设为 2（`win_options = { conceallevel = { rendered = 2 } }`），否则 `conceallevel=3` 会隐藏上述还原字符。
- 用 `render-markdown.nvim` 时，再在插件 `opts` 里挂上 `opts.custom_handlers = require("notee.integration").markdown_handlers()`：它复用内置 markdown 节点渲染，但跳过落在 `@py ... @end` 块内的 heading 节点，避免顶格 `# 注释` 被画成 Markdown 标题（边框、背景带、`#` 图标）；普通标题和其他节点渲染不变。没装 render-markdown 时该模块是无操作，不影响其他功能。

**实时语法检查（LSP）**

- 打开 `.notee` 库内的 markdown 笔记时，插件自动启动 `notee --root <库根> lsp`（LSP 客户端名 `notee`），编辑时实时检查 NoteE 语法：打开/修改/保存时由 `notee` 解析器一次报出全部指令错误（未知 `@xxx`、`@property`/`@input`/`@query`/`@trigger`/`@output` 参数错误、未闭合的 `@py` 代码块等），诊断来源 `notee`，行内标红并进入 `vim.diagnostic`（LazyVim 默认显示虚拟文本/符号列）；改对后立刻消失，关闭 buffer 时清空。
- `@depends` 会诊断缺失、歧义、重复、自引用和已绑定目标变化。未保存的标题也参与诊断。Python 中变量类型为单个 `_NoteeQueryNote`，可用 `gd` 回到声明行。
- 现在 `notee lsp` 还会把 `@py` 块里的 Python 交给 basedpyright/pyright 做实时诊断，并代理补全、hover、跳转定义：整篇笔记的所有 `@py` 块（包括还没写 `@end` 的未闭合块）按原行号拼成一个虚拟 Python 文件，文件头注入 `__name__`/`__file__`、`__note__`（`_NoteeNote`，字段 `title`/`collection`/`tags`/`properties: dict[str, str]`/`path`）、`@input` 变量（`str`）和 `@query` 变量（`list[_NoteeQueryNote]`，字段 `title`/`text`/`collection`/`tags`/`properties: dict[str, str]`/`path`），行号、URI、补全编辑范围、诊断都映射回笔记；诊断与 NoteE 自己的合并发布（Python 诊断来源 `basedpyright`，只保留映射到 `@py` 代码行的诊断；文件头、注入变量误报和落到正文/`@end`/fence 的错误都会过滤，块外不转发）；对注入变量或 `_NoteeQueryNote` 字段跳定义会落到对应的 `@input`/`@query` 指令行。服务器使用 basedpyright `basic` 模式，并在后台启动（初始化超时 5 秒，不会卡住 NoteE 自己的诊断/hover/补全）；运行中意外退出会自动重启（最多 2 次，重新打开虚拟文档），多次重启仍失败或找不到/无法启动 server 时清掉旧 Python 诊断并只弹一次 `window/showMessage` 提示后降级，不影响 NoteE 功能；可在[全局配置](settings.md)里设 `lsp.python = false` 静默关闭 Python 代理，重启 LSP 生效。环境变量优先，可用 `NOTEE_PY_LSP` 指定命令，`NOTEE_PY_LSP=""` 禁用；需要改文件头（例如自动 import）的补全项会被丢弃，免得改坏笔记；只代理 hover/定义/补全，rename/references/signatureHelp 不会被转发。`:ck`/`:ce` 仍是离开编辑器时的整篇编译检查，断链由插件自己的高亮（`NoteeLinkBroken`）和 marksman 过滤负责，不重复报 LSP 诊断。
- `K` 在 `@` 指令上显示该指令的语法说明；在 `[[双链]]` 上显示目标笔记路径/标题/合集、标题锚点行号，或目标不存在/多义的原因；在 `@py` 代码上显示 Python 的 hover（注入的 `@input`/`@query` 变量也带类型）；`gd` 跳 Python 定义（注入变量会跳回对应的 `@input`/`@query` 行）。
- 在行首输入 `@` 会补全指令名；`@property`/`@query` 后补全 `collection`/`tag`（`@query` 还有 `sort`）以及库内出现过的自定义属性键；`=`/`!=`/`>`/`>=`/`<`/`<=` 之后补值（合集含空合集和显式清单，标签来自库内笔记，自定义属性值来自 `.notee-properties.json` 的 `orders` 与笔记观测值，`sort` 列出全部排序方式加自定义属性 `key`/`-key`）。触发字符是 `@`、`=`、`"`、`,`；在 `@property ` 之后补键名或空格后想手动弹菜单时按 `<C-Space>`（LazyVim 这类配置默认把空格排除在触发字符外）。fence 代码块里的 `@` 行不会触发指令补全或 hover；`@py` 块里的代码行由 Python 代理接管（`.`、`[`、`"`、`'` 是 Python 补全的触发字符，配 `<C-Space>` 手动弹出；补全菜单里需要改写文件头的自动 import 项会被过滤掉）。`[[...]]` 的候选补全仍由插件自己的 blink 来源负责。`notee.integration.complete()` 在 NoteE 指令行和 `@py` 代码行返回 `"lsp"`（fence 与普通正文为 `nil`；旧接口 `notee.complete.lsp_active()` / `lsp_active_at()` 保留）；若宿主配置在 markdown 里默认关掉 blink（例如只在 `[[` 上下文放行），还要把 `"lsp"` 上下文一并放行并把来源限制为 `{ "lsp" }`（见下面 blink 示例），这样 NoteE 指令补全和 `@py` 里的 Python 补全都会走 LSP 来源；否则 LSP 的补全能力还在，只是不会被 blink 弹出。
- 服务端是手写的最小 LSP 子集（无额外 crate 依赖），全量文档同步；workspace 索引沿用 `LinkIndex`，当前打开的多个未保存 buffer 都作为 overlay 参与双链解析。`setup({ lsp = false })` 可完全关闭自动启动（也会关闭 Python 代理）；客户端退出/`shutdown` 时会一并关闭 basedpyright 子进程，没有 `@py` 块的笔记不会启动 Python 服务器。

**双链**（`[[笔记名]]`、`[[笔记名|显示文本]]`、`[[笔记名#标题]]`、`[[#当前笔记标题]]`）：

- 解析规则：文件名（去 `.md`）优先，找不到再按标题（第一条正文行）匹配；大小写不敏感；多个候选会标歧义警告。
- `<CR>` / `gd`：跳转；`<C-o>` 返回跳转前位置。
- `n`（未解析链接上）：选择合集（已有合集 / 新建合集 / 不归类）后新建目标笔记并打开；选了合集会在标题前写 `@property collection="..."`。
- `<C-b>`：反向链接浮窗；`j/k` 选择一条引用，`<CR>` 跳到来源行。
  - 输入链接时的智能补全（配合 [blink.cmp](https://github.com/saghen/blink.cmp)，默认不接管插入模式键位/不自动弹菜单，需在 `setup()` 里设置 `complete_keymaps = true`、`complete_auto_show = true`）：
  - 在未闭合的 `[[` 后弹出文件名补全（只列 `.md` 文件名，不含当前笔记；重名时右侧标出所在目录），`Tab` 接受；若行尾还没有 `]]`，补全会自动补上并把光标留在 `]]` 前面，方便继续写 `#标题`。
  - 文件名后输入 `#` 弹出该笔记的 Markdown 标题（`#`/`##`... 的文本）补全，输入 `[[#` 则补全当前笔记的标题。
  - 补全打开时：`↑` / `↓`（以及 `<C-p>` / `<C-n>` / `<S-Tab>`）只移动菜单高亮，不把候选写进正文；`Tab` / `<C-y>` / 已选中时的 `<CR>` 接受，`<C-e>` 关闭；菜单未打开时这些键退回默认行为。`<C-space>` 可手动打开。插入模式键位由插件在 note buffer 内挂载，所以即使 blink 在 markdown 里默认关着也能用（需安装 blink.cmp；没有它插件不接管 Tab）。
  - 接受标题补全会把链接规范成 `[[文件名#标题]]`（顺手去掉 `#` 前后的空格）；如果装了 marksman LSP，插件默认会把它对已解析 NoteE 链接的 `Link to non-existent ...` 误报（例如带空格的链接或按标题回退的链接）过滤掉，跳转和校验以 NoteE 为准。这层兼容 shim 是 fail-open 的，可在 `setup({ marksman_filter = false })` 关闭，让插件完全不碰 LSP handler。
  - 需要在自己的 blink 配置里把 `notee` 加成 source 并放行 markdown 里的链接上下文：

    ```lua
    -- blink.cmp opts
    local function notee_context(buf, row, col)
      local ok, integration = pcall(require, "notee.integration")
      if not ok then return nil end
      local called, kind = pcall(integration.complete, buf, row, col)
      return called and kind or nil
    end

    enabled = function()
      if vim.bo.filetype:match("^markdown") then
        return notee_context() ~= nil
      end
      -- ...原有判断
    end,
    sources = {
      default = function()
        local kind = notee_context()
        if kind == "link" then
          return { "notee" }
        end
        if kind == "lsp" then
          return { "lsp" }
        end
        -- ...原有来源
      end,
      providers = {
        notee = { name = "NoteE", module = "notee.complete.blink" },
      },
    },
    ```

    `integration.complete()` 的 `"lsp"` 覆盖 `@` 指令行与 `@py` 代码行，来源用 `{ "lsp" }` 时 blink 会把代理返回的 Python 补全一起显示（触发字符 `.`/`[`/`"`/`'` 等由 `notee lsp` 提供）。
    另外为了 `↑`/`↓` 只选不写，`completion.list.selection.auto_insert` 需要在 `notee.integration.complete(...) ~= nil` 的上下文返回 `false`，`completion.ghost_text.enabled` 也返回 `false`（否则选中候选时会直接预览/写入）。
    另外如果你的配置里有 250ms 延迟弹出补全的定时器，在 `require("notee.integration").complete() == "link"` 时需要提前 `return`，否则刚接受完补全 250ms 后菜单会重新弹回来（`notee.complete` 自己会在链接内触发补全）。
- `:ce` 的必填 `@input` 解析走 `notee inspect --json`；链接索引、标题/合集提取、方案 A 解析、反向链接和链接统计统一由 `notee links --json` 从 Rust `Vault`/`LinkIndex` 构建，当前 buffer 的未保存内容通过 `--stdin-note` overlay 传入。nvim 侧只保留 5 秒内存缓存、当前 buffer overlay 和渲染/交互，不再维护第二套 Lua 索引或方案 A 解析器（写盘/改名/删除时失效并刷新已加载 buffer）。键位方面，插件在 `LspAttach` 的 scheduled 回调之后重新挂回自己的 buffer-local 映射，不再在每个 `CursorMoved` 轮询检查；`setup({ keymaps = false })` 可整体关闭插件键位。
