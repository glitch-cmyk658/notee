pub(super) const KIND_PROPERTY: u32 = 10;
pub(super) const KIND_VALUE: u32 = 12;
pub(super) const KIND_KEYWORD: u32 = 14;

pub(super) struct DirectiveInfo {
    pub(super) name: &'static str,
    summary_zh: &'static str,
    summary_en: &'static str,
    help_zh: &'static str,
    help_en: &'static str,
}

impl DirectiveInfo {
    pub(super) fn summary(&self) -> &'static str {
        crate::language::current().text(self.summary_zh, self.summary_en)
    }

    pub(super) fn help(&self) -> &'static str {
        crate::language::current().text(self.help_zh, self.help_en)
    }
}

pub(super) const DIRECTIVES: &[DirectiveInfo] = &[
    DirectiveInfo {
        name: "py",
        summary_zh: "开始 @py 代码块（用 @end 结束）",
        summary_en: "Start a Python block with @py and close it with @end",
        help_zh: "`@py` 开始一段 Python 代码块，用独占一行的 `@end` 结束；`@py` 不接受参数。所有块一起编译，任一语法错误都不执行。",
        help_en: "Start a Python block with `@py` (no arguments). Put `@end` on its own line to close the block. NoteE compiles all blocks together. A syntax error in any block prevents all blocks from running.",
    },
    DirectiveInfo {
        name: "end",
        summary_zh: "结束最近的 @py 代码块",
        summary_en: "Close the most recent @py block",
        help_zh: "`@end` 结束最近的 `@py` 代码块，必须独占一行（允许行尾空白）。代码块外的 `@end` 是错误。",
        help_en: "Use `@end` on its own line to close the most recent `@py` block. Trailing whitespace is allowed. Using `@end` outside a block is an error.",
    },
    DirectiveInfo {
        name: "input",
        summary_zh: "声明运行输入 @input name[=\"默认\"]",
        summary_en: "Declare a runtime input with @input name[=\"default\"]",
        help_zh: "`@input name` 声明运行输入（必填，CLI 用 `--input name=value` 提供）；`@input name=\"默认\"` 带默认值。被 `@trigger` 调度的笔记，所有 `@input` 都必须有默认值。",
        help_en: "Declare a required input with `@input name` and supply it on the command line with `--input name=value`. Use `@input name=\"default\"` to set a default. Notes scheduled with `@trigger` need defaults for every input.",
    },
    DirectiveInfo {
        name: "query",
        summary_zh: "查询笔记库 @query var = collection=... tag=... 属性条件 sort=...",
        summary_en: "Query notes by collection, tag, or property and sort the results",
        help_zh: "`@query 变量 = [collection=...] [tag=...] [属性条件...] [sort=...]` 查询库里其他可解析笔记，结果注入为 `list[dict]`（`title`/`text`/`collection`/`tags`/`properties`/`path`）。属性条件支持 `key=\"v\"`、`key!=\"v\"`、`key>\"v\"`、`key>=\"v\"`、`key<\"v\"`、`key<=\"v\"`（逗号多值为 OR；缺该属性的笔记不匹配；顺序可用库根 `.notee-properties.json` 的 `orders` 声明，否则数字优先、再按字符串）。`sort`：`-mtime`（默认）、`mtime`、`title`、`-title`、`path`、`-path`，或自定义属性 `priority` / `-priority`。",
        help_en: "`@query var = [collection=...] [tag=...] [filters...] [sort=...]` searches other notes in the vault that NoteE can parse. Python receives a `list[dict]` with keys `title`, `text`, `collection`, `tags`, `properties`, and `path`.\n\nFilter properties with `key=\"v\"`, `key!=\"v\"`, `key>\"v\"`, `key>=\"v\"`, `key<\"v\"`, or `key<=\"v\"`. Comma-separated values use OR. Notes missing the property never match. Comparisons use `orders` from `.notee-properties.json` in the vault root when available, otherwise numeric comparison when possible and string comparison as a fallback.\n\nSort by `-mtime` (default), `mtime`, `title`, `-title`, `path`, `-path`, or a custom property such as `priority` or `-priority`.",
    },
    DirectiveInfo {
        name: "depends",
        summary_zh: "读取一篇笔记 @depends var = [[笔记]]",
        summary_en: "Read one note with @depends var = [[note]]",
        help_zh: "`@depends var = [[笔记]]` 把整篇上游笔记作为单个 Python 字典注入，字段同 @query 的一项。首次运行或目标变化时核对路径。只运行当前笔记，不执行上游代码。不可与 @trigger 同用。",
        help_en: "`@depends var = [[note]]` injects one Python dictionary with the fields of a single @query item. Confirm the path on first use or when it changes. Only the current note runs. Cannot be combined with @trigger.",
    },
    DirectiveInfo {
        name: "property",
        summary_zh: "笔记元数据 @property collection=... tag=... 自定义 key=value",
        summary_en: "Set the collection, tags, and custom properties of this note",
        help_zh: "`@property collection=\"合集\" tag=\"标签1\",\"标签2\" status=\"doing\"` 设置当前笔记的合集、标签与任意自定义属性；`collection` 与自定义键重复出现时后者覆盖，`tag` 累积去重；自定义键名为 ASCII 标识符（字母或 `_` 开头，后接字母/数字/`_`/`-`），值一律字符串；`sort` 是保留键。属性值的比较顺序可在库根 `.notee-properties.json` 的 `orders` 里声明（从小到大）。",
        help_en: "`@property collection=\"Work\" tag=\"one\",\"two\" status=\"doing\"` sets the collection, tags, and custom properties of this note. The last value wins for `collection` and custom keys. Tags accumulate without duplicates.\n\nCustom keys must start with an ASCII letter or `_` and may contain ASCII letters, digits, `_`, and `-`. Values are strings. The key `sort` is reserved. To define an ascending order for property values, set `orders` in `.notee-properties.json` in the vault root.",
    },
    DirectiveInfo {
        name: "trigger",
        summary_zh: "定时触发 at / every day / cron",
        summary_en: "Schedule a run with at, every day, or cron",
        help_zh: "`@trigger` 支持三种形式：`at HH:MM`（一次性）、`every day HH:MM`、`cron=\"分 时 日 月 周\"`。时间按本机本地时区解释；被调度的笔记要求所有 `@input` 有默认值。",
        help_en: "Use `@trigger at HH:MM` for a single run, `@trigger every day HH:MM` for daily runs, or `@trigger cron=\"minute hour day-of-month month day-of-week\"` for a custom schedule. Times are local. Every `@input` in a scheduled note needs a default.",
    },
    DirectiveInfo {
        name: "output",
        summary_zh: "把运行输出写到相对路径文件",
        summary_en: "Write output to a file using a relative path",
        help_zh: "`@output 相对路径` 把本次运行成功后的 stdout 写入笔记所在目录的相对路径；不允许绝对路径、`..` 或指向笔记自身。",
        help_en: "After a successful run, `@output relative/path` writes stdout to a file relative to the note's directory. Absolute paths, `..`, and paths pointing to the note itself are invalid.",
    },
];

pub(super) const PROPERTY_KEYS: &[&str] = &["collection", "tag"];
pub(super) const QUERY_KEYS: &[&str] = &["collection", "tag", "sort"];
pub(super) const SORTS: &[&str] = &["-mtime", "mtime", "title", "-title", "path", "-path"];

/// Split a line's leading `@keyword` token; returns `("", 1)` for a lone `@`.
pub(super) fn directive_keyword(line: &str) -> Option<(&str, usize)> {
    let body = line.strip_prefix('@')?;
    let len = body
        .bytes()
        .take_while(|b| b.is_ascii_alphanumeric() || *b == b'_')
        .count();
    Some((&body[..len], 1 + len))
}

pub(super) fn directive_help(name: &str) -> String {
    if name.is_empty() {
        return tr!("行首的 `@` 需要转义：写成 `\\@` 才会作为普通正文。NoteE 指令：`@py`、`@end`、`@input`、`@query`、`@depends`、`@property`、`@trigger`、`@output`。", "Escape a leading `@` as `\\@` to keep it as plain text. NoteE directives include `@py`, `@end`, `@input`, `@query`, `@depends`, `@property`, `@trigger`, and `@output`.").to_string();
    }
    match DIRECTIVES.iter().find(|directive| directive.name == name) {
        Some(directive) => format!("`@{name}`\n\n{}", directive.help()),
        None => message!(
            "未知指令 `@{name}`。NoteE 支持的指令：`@py`、`@end`、`@input`、`@query`、`@depends`、`@property`、`@trigger`、`@output`。",
            "Unknown directive `@{name}`. NoteE supports `@py`, `@end`, `@input`, `@query`, `@depends`, `@property`, `@trigger`, and `@output`."
        ),
    }
}
