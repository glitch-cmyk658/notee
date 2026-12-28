pub(super) const KIND_PROPERTY: u32 = 10;
pub(super) const KIND_VALUE: u32 = 12;
pub(super) const KIND_KEYWORD: u32 = 14;

pub(super) struct DirectiveInfo {
    pub(super) name: &'static str,
    pub(super) summary: &'static str,
    pub(super) help: &'static str,
}

pub(super) const DIRECTIVES: &[DirectiveInfo] = &[
    DirectiveInfo {
        name: "py",
        summary: "开始 @py 代码块（用 @end 结束）",
        help: "`@py` 开始一段 Python 代码块，用独占一行的 `@end` 结束；`@py` 不接受参数。所有块一起编译，任一语法错误都不执行。",
    },
    DirectiveInfo {
        name: "end",
        summary: "结束最近的 @py 代码块",
        help: "`@end` 结束最近的 `@py` 代码块，必须独占一行（允许行尾空白）。代码块外的 `@end` 是错误。",
    },
    DirectiveInfo {
        name: "input",
        summary: "声明运行输入 @input name[=\"默认\"]",
        help: "`@input name` 声明运行输入（必填，CLI 用 `--input name=value` 提供）；`@input name=\"默认\"` 带默认值。被 `@trigger` 调度的笔记，所有 `@input` 都必须有默认值。",
    },
    DirectiveInfo {
        name: "query",
        summary: "查询笔记库 @query var = collection=... tag=... 属性条件 sort=...",
        help: "`@query 变量 = [collection=...] [tag=...] [属性条件...] [sort=...]` 查询库里其他可解析笔记，结果注入为 `list[dict]`（`title`/`text`/`collection`/`tags`/`properties`/`path`）。属性条件支持 `key=\"v\"`、`key!=\"v\"`、`key>\"v\"`、`key>=\"v\"`、`key<\"v\"`、`key<=\"v\"`（逗号多值为 OR；缺该属性的笔记不匹配；顺序可用库根 `.notee-properties.json` 的 `orders` 声明，否则数字优先、再按字符串）。`sort`：`-mtime`（默认）、`mtime`、`title`、`-title`、`path`、`-path`，或自定义属性 `priority` / `-priority`。",
    },
    DirectiveInfo {
        name: "property",
        summary: "笔记元数据 @property collection=... tag=... 自定义 key=value",
        help: "`@property collection=\"合集\" tag=\"标签1\",\"标签2\" status=\"doing\"` 设置当前笔记的合集、标签与任意自定义属性；`collection` 与自定义键重复出现时后者覆盖，`tag` 累积去重；自定义键名为 ASCII 标识符（字母或 `_` 开头，后接字母/数字/`_`/`-`），值一律字符串；`sort` 是保留键。属性值的比较顺序可在库根 `.notee-properties.json` 的 `orders` 里声明（从小到大）。",
    },
    DirectiveInfo {
        name: "trigger",
        summary: "定时触发 at / every day / cron",
        help: "`@trigger` 支持三种形式：`at HH:MM`（一次性）、`every day HH:MM`、`cron=\"分 时 日 月 周\"`。时间按本机本地时区解释；被调度的笔记要求所有 `@input` 有默认值。",
    },
    DirectiveInfo {
        name: "output",
        summary: "把运行输出写到相对路径文件",
        help: "`@output 相对路径` 把本次运行成功后的 stdout 写入笔记所在目录的相对路径；不允许绝对路径、`..` 或指向笔记自身。",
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
        return "行首的 `@` 需要转义：写成 `\\@` 才会作为普通正文。NoteE 指令：`@py`、`@end`、`@input`、`@query`、`@property`、`@trigger`、`@output`。".to_string();
    }
    match DIRECTIVES.iter().find(|directive| directive.name == name) {
        Some(directive) => format!("`@{name}`\n\n{}", directive.help),
        None => format!(
            "未知指令 `@{name}`。NoteE 支持的指令：`@py`、`@end`、`@input`、`@query`、`@property`、`@trigger`、`@output`。"
        ),
    }
}
