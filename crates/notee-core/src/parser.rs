use std::path::Path;

use crate::ast::*;
use crate::markdown::{content_lines, fence_close, fence_open};
use crate::properties::{is_reserved_property_key, is_valid_property_key};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseError {
    pub line: usize,
    pub message: String,
}

impl ParseError {
    fn new(line: usize, message: impl Into<String>) -> Self {
        Self {
            line,
            message: message.into(),
        }
    }
}

impl std::fmt::Display for ParseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "line {}: {}", self.line, self.message)
    }
}

impl std::error::Error for ParseError {}

struct BlockBuilder {
    lang: String,
    start_line: usize,
    lines: Vec<String>,
}

/// Parse an NoteE Markdown note. Directives start at column 0; lines inside
/// Markdown fences are ignored, and `\@` escapes a literal directive line.
pub fn parse_note(source: &str) -> Result<Document, ParseError> {
    let (doc, errors) = parse_note_with_errors(source);
    match errors.into_iter().next() {
        Some(error) => Err(error),
        None => Ok(doc),
    }
}

/// Best-effort parse for the editor link index: recoverable directive errors
/// are ignored so a half-edited note still has a title, collection and links.
pub fn parse_note_lenient(source: &str) -> Document {
    parse_note_with_errors(source).0
}

/// Every directive syntax error in the note, in source order. Used by the
/// language server for live diagnostics; [`parse_note`] still fails on the
/// first error and [`parse_note_lenient`] ignores them all.
pub fn parse_note_errors(source: &str) -> Vec<ParseError> {
    parse_note_with_errors(source).1
}

/// Per-line flags marking lines the parser treats as directives: 0-based line
/// index → whether it starts at column 0 with `@` outside Markdown fences and
/// outside `@py ... @end` bodies. Editor tooling (hover/completion) uses this
/// so code inside `@py` blocks or fences is never mistaken for directives.
pub fn directive_lines(source: &str) -> Vec<bool> {
    let mut flags = Vec::new();
    let mut fence: Option<crate::markdown::Fence> = None;
    let mut in_py = false;
    for (idx, raw_line) in source.lines().enumerate() {
        let line = if idx == 0 {
            raw_line.strip_prefix('\u{feff}').unwrap_or(raw_line)
        } else {
            raw_line
        };
        if in_py {
            if line.trim_end() == "@end" {
                in_py = false;
                flags.push(true);
            } else {
                flags.push(false);
            }
            continue;
        }
        if let Some(open) = fence {
            if fence_close(line, open) {
                fence = None;
            }
            flags.push(false);
            continue;
        }
        if let Some(open) = fence_open(line) {
            fence = Some(open);
            flags.push(false);
            continue;
        }
        let directive = line.starts_with('@');
        if directive && crate::markdown::is_py_open(line) {
            in_py = true;
        }
        flags.push(directive);
    }
    flags
}

fn parse_note_with_errors(source: &str) -> (Document, Vec<ParseError>) {
    let mut doc = Document::default();
    let mut fence: Option<crate::markdown::Fence> = None;
    let mut code: Option<BlockBuilder> = None;
    let mut errors = Vec::new();

    for (idx, raw_line) in source.lines().enumerate() {
        let line_no = idx + 1;
        let line = if idx == 0 {
            raw_line.strip_prefix('\u{feff}').unwrap_or(raw_line)
        } else {
            raw_line
        };

        if let Some(builder) = code.as_mut() {
            if line.trim_end() == "@end" {
                let builder = code.take().expect("code builder is present");
                doc.blocks.push(CodeBlock {
                    lang: builder.lang,
                    code: builder.lines.join("\n"),
                    start_line: builder.start_line,
                    end_line: line_no,
                });
            } else {
                builder.lines.push(line.to_string());
            }
            continue;
        }
        if let Some(open) = fence {
            if fence_close(line, open) {
                fence = None;
            }
            continue;
        }
        if let Some(open) = fence_open(line) {
            fence = Some(open);
            continue;
        }

        if let Some(body) = line.strip_prefix('@') {
            let (keyword, rest) = match body.find(char::is_whitespace) {
                Some(i) => (&body[..i], &body[i..]),
                None => (body, ""),
            };
            let result = match keyword {
                "py" if rest.trim().is_empty() => {
                    code = Some(BlockBuilder {
                        lang: "py".to_string(),
                        start_line: line_no + 1,
                        lines: Vec::new(),
                    });
                    Ok(())
                }
                "py" => Err(ParseError::new(
                    line_no,
                    "`@py` takes no arguments in v0.1; write a bare `@py` line",
                )),
                "end" => Err(ParseError::new(
                    line_no,
                    "unexpected `@end` outside a code block",
                )),
                "input" => parse_input(&mut doc, rest, line_no),
                "query" => parse_query(&mut doc, rest, line_no),
                "property" => parse_property(&mut doc, rest, line_no),
                "trigger" => parse_trigger(&mut doc, rest, line_no),
                "output" => parse_output(&mut doc, rest, line_no),
                "" => Err(ParseError::new(
                    line_no,
                    "stray `@` at start of line (escape it as `\\@`)",
                )),
                other => Err(ParseError::new(
                    line_no,
                    format!(
                        "unknown directive `@{other}` (escape a literal line-start `@` as `\\@`)"
                    ),
                )),
            };
            if let Err(error) = result {
                errors.push(error);
            }
            continue;
        }
    }

    if let Some(builder) = code {
        errors.push(ParseError::new(
            builder.start_line.saturating_sub(1),
            format!("unclosed `@{}` code block (missing `@end`)", builder.lang),
        ));
    }
    doc.title = document_title(source);
    (doc, errors)
}

/// First ordinary Markdown content line that can serve as the note title,
/// using the same code-block/`@py`/BOM rules as the link index.
fn document_title(source: &str) -> Option<String> {
    for (_, line) in content_lines(source) {
        if line.starts_with('@') {
            continue;
        }
        if let Some(title) = title_from_line(line) {
            return Some(title);
        }
    }
    None
}

/// Note title with the file stem as fallback (shared by index, execution, inspect).
pub fn note_title(doc: &Document, path: &Path) -> String {
    doc.title
        .clone()
        .filter(|title| !title.is_empty())
        .unwrap_or_else(|| {
            path.file_stem()
                .map(|stem| stem.to_string_lossy().into_owned())
                .unwrap_or_default()
        })
}

fn title_from_line(line: &str) -> Option<String> {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return None;
    }
    let unescaped = trimmed
        .strip_prefix("\\@")
        .map_or_else(|| trimmed.to_string(), |rest| format!("@{rest}"));
    let text = unescaped.trim();
    let hashes = text.chars().take_while(|&c| c == '#').count();
    let candidate = if hashes > 0
        && hashes < text.len()
        && text
            .chars()
            .nth(hashes)
            .map(char::is_whitespace)
            .unwrap_or(false)
    {
        text[hashes..].trim()
    } else {
        text
    };
    (!candidate.is_empty()).then(|| candidate.to_string())
}

/// Split directive arguments on whitespace, preserving quoted strings and
/// allowing natural spaces after list commas (`tag="a", "b"`).
fn tokenize_args(input: &str, line: usize) -> Result<Vec<String>, ParseError> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut in_quotes = false;
    let mut chars = input.chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => {
                in_quotes = !in_quotes;
                current.push(c);
            }
            '\\' if in_quotes => {
                current.push(c);
                let next = chars.next().ok_or_else(|| {
                    ParseError::new(line, "trailing backslash inside quoted string")
                })?;
                current.push(next);
            }
            c if c.is_whitespace() && !in_quotes => {
                if !current.ends_with(',') && !current.is_empty() {
                    tokens.push(std::mem::take(&mut current));
                }
            }
            c => current.push(c),
        }
    }
    if in_quotes {
        return Err(ParseError::new(line, "unterminated quoted string"));
    }
    if !current.is_empty() {
        tokens.push(current);
    }
    Ok(tokens)
}

fn unquote(raw: &str, line: usize) -> Result<String, ParseError> {
    let s = raw.trim();
    if !s.starts_with('"') {
        return if s.ends_with('"') {
            Err(ParseError::new(line, "stray `\"` at end of value"))
        } else {
            Ok(s.to_string())
        };
    }
    if s.len() < 2 || !s.ends_with('"') {
        return Err(ParseError::new(line, "unterminated quoted string"));
    }
    let mut out = String::new();
    let mut chars = s[1..s.len() - 1].chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => {
                let next = chars.next().ok_or_else(|| {
                    ParseError::new(line, "trailing backslash inside quoted string")
                })?;
                match next {
                    'n' => out.push('\n'),
                    't' => out.push('\t'),
                    '\\' => out.push('\\'),
                    '"' => out.push('"'),
                    other => {
                        out.push('\\');
                        out.push(other);
                    }
                }
            }
            '"' => {
                return Err(ParseError::new(
                    line,
                    "unexpected `\"` inside quoted string (escape it as `\\\"`)",
                ))
            }
            c => out.push(c),
        }
    }
    Ok(out)
}

fn split_list(raw: &str, line: usize) -> Result<Vec<String>, ParseError> {
    let mut parts = Vec::new();
    let mut current = String::new();
    let mut in_quotes = false;
    let mut chars = raw.trim().chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => {
                in_quotes = !in_quotes;
                current.push(c);
            }
            '\\' if in_quotes => {
                current.push(c);
                let next = chars.next().ok_or_else(|| {
                    ParseError::new(line, "trailing backslash inside quoted string")
                })?;
                current.push(next);
            }
            ',' if !in_quotes => {
                let piece = current.trim();
                if piece.is_empty() {
                    return Err(ParseError::new(line, "empty item in value list"));
                }
                parts.push(unquote(piece, line)?);
                current.clear();
            }
            _ => current.push(c),
        }
    }
    if in_quotes {
        return Err(ParseError::new(line, "unterminated quoted string"));
    }
    let piece = current.trim();
    if piece.is_empty() {
        return Err(ParseError::new(line, "empty item in value list"));
    }
    parts.push(unquote(piece, line)?);
    Ok(parts)
}

fn parse_kv<'a>(
    token: &'a str,
    line: usize,
    directive: &str,
) -> Result<(&'a str, &'a str), ParseError> {
    let (key, value) = token.split_once('=').ok_or_else(|| {
        ParseError::new(
            line,
            format!("`{directive}` expects key=value arguments, got `{token}`"),
        )
    })?;
    let key = key.trim();
    if key.is_empty() {
        return Err(ParseError::new(
            line,
            format!("`{directive}` has an empty key in `{token}`"),
        ));
    }
    Ok((key, value.trim()))
}

const PYTHON_KEYWORDS: &[&str] = &[
    "False", "None", "True", "and", "as", "assert", "async", "await", "break", "class", "continue",
    "def", "del", "elif", "else", "except", "finally", "for", "from", "global", "if", "import",
    "in", "is", "lambda", "nonlocal", "not", "or", "pass", "raise", "return", "try", "while",
    "with", "yield",
];

/// Whether `name` is a Python keyword and therefore unusable as an injected
/// `@input` / `@query` variable. Shared with the LSP virtual document so both
/// sides agree on what gets rejected.
pub fn is_python_keyword(name: &str) -> bool {
    PYTHON_KEYWORDS.contains(&name)
}

fn validate_ident(name: &str, line: usize, what: &str) -> Result<(), ParseError> {
    let mut chars = name.chars();
    let ok = matches!(chars.next(), Some(c) if c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_');
    if !ok {
        return Err(ParseError::new(
            line,
            format!(
                "invalid {what} `{name}` (use an ASCII identifier: letter or _ first, then letters/digits/_)"
            ),
        ));
    }
    if is_python_keyword(name) {
        return Err(ParseError::new(
            line,
            format!("invalid {what} `{name}` (`{name}` is a Python keyword)"),
        ));
    }
    if matches!(name, "__name__" | "__file__" | "__note__") {
        return Err(ParseError::new(
            line,
            format!("invalid {what} `{name}` (`{name}` is reserved by NoteE)"),
        ));
    }
    Ok(())
}

fn validate_property_key(key: &str, line: usize) -> Result<(), ParseError> {
    if is_valid_property_key(key) && !is_reserved_property_key(key) {
        Ok(())
    } else if is_reserved_property_key(key) {
        Err(ParseError::new(
            line,
            format!("`{key}` is reserved and cannot be used as a custom property key"),
        ))
    } else {
        Err(ParseError::new(
            line,
            format!(
                "invalid property key `{key}` (use an ASCII identifier: letter or _ first, then letters/digits/_/-)"
            ),
        ))
    }
}

/// Split a `@query` condition token into `(key, operator, raw_value)`.
/// Operators are matched outside quoted strings, longest first.
pub fn split_condition_token(token: &str) -> Option<(&str, &str, &str)> {
    let bytes = token.as_bytes();
    let mut in_quotes = false;
    let mut escaped = false;
    let mut i = 0;
    while i < token.len() {
        let byte = bytes[i];
        if in_quotes {
            if escaped {
                escaped = false;
            } else if byte == b'\\' {
                escaped = true;
            } else if byte == b'"' {
                in_quotes = false;
            }
            i += 1;
            continue;
        }
        if byte == b'"' {
            in_quotes = true;
            i += 1;
            continue;
        }
        if matches!(token.get(i..i + 2), Some(">=") | Some("<=") | Some("!=")) {
            let key = token[..i].trim();
            let op = &token[i..i + 2];
            let rest = token[i + 2..].trim();
            return (!key.is_empty()).then_some((key, op, rest));
        }
        if matches!(byte, b'=' | b'>' | b'<') {
            let key = token[..i].trim();
            let op = &token[i..i + 1];
            let rest = token[i + 1..].trim();
            return (!key.is_empty()).then_some((key, op, rest));
        }
        i += 1;
    }
    None
}

fn parse_input(doc: &mut Document, rest: &str, line: usize) -> Result<(), ParseError> {
    let tokens = tokenize_args(rest, line)?;
    let [raw] = tokens.as_slice() else {
        return Err(ParseError::new(
            line,
            "`@input` expects one name, optionally `name=\"default\"`",
        ));
    };
    let (name, default) = match raw.split_once('=') {
        Some((name, raw_default)) => (name.trim(), Some(unquote(raw_default, line)?)),
        None => (raw.trim(), None),
    };
    validate_ident(name, line, "input name")?;
    if doc.inputs.iter().any(|input| input.name == name) {
        return Err(ParseError::new(line, format!("duplicate `@input {name}`")));
    }
    if doc.queries.iter().any(|query| query.var == name) {
        return Err(ParseError::new(
            line,
            format!(
                "`@input {name}` conflicts with `@query {name}` (variable names must be unique across `@input` and `@query`)"
            ),
        ));
    }
    doc.inputs.push(InputDecl {
        name: name.to_string(),
        default,
        line,
    });
    Ok(())
}

fn parse_property(doc: &mut Document, rest: &str, line: usize) -> Result<(), ParseError> {
    let tokens = tokenize_args(rest, line)?;
    if tokens.is_empty() {
        return Err(ParseError::new(
            line,
            "`@property` expects at least one `key=value` argument (e.g. `collection=...`, `tag=...`, or a custom `key=\"value\"`)",
        ));
    }
    for token in tokens {
        let (key, raw) = parse_kv(&token, line, "@property")?;
        match key {
            "collection" => {
                let values = split_list(raw, line)?;
                if values.len() != 1 {
                    return Err(ParseError::new(
                        line,
                        "`@property collection=` expects exactly one value",
                    ));
                }
                doc.property.collection = Some(values[0].clone());
            }
            "tag" => {
                for tag in split_list(raw, line)? {
                    if !doc.property.tags.contains(&tag) {
                        doc.property.tags.push(tag);
                    }
                }
            }
            other => {
                validate_property_key(other, line)?;
                let value = unquote(raw, line)?;
                doc.property.properties.insert(other.to_string(), value);
            }
        }
    }
    Ok(())
}

fn parse_query(doc: &mut Document, rest: &str, line: usize) -> Result<(), ParseError> {
    let rest = rest.trim();
    let (var, conditions) = rest
        .split_once('=')
        .ok_or_else(|| ParseError::new(line, "`@query` expects `@query <name> = <conditions>`"))?;
    let var = var.trim();
    validate_ident(var, line, "query variable")?;
    if doc.queries.iter().any(|query| query.var == var) {
        return Err(ParseError::new(line, format!("duplicate `@query {var}`")));
    }
    if doc.inputs.iter().any(|input| input.name == var) {
        return Err(ParseError::new(
            line,
            format!(
                "`@query {var}` conflicts with `@input {var}` (variable names must be unique across `@input` and `@query`)"
            ),
        ));
    }
    let mut filter = QueryFilter::default();
    let (mut seen_col, mut seen_tag, mut seen_sort) = (false, false, false);
    let mut seen_properties = std::collections::BTreeSet::new();
    for token in tokenize_args(conditions.trim(), line)? {
        let (key, op, raw) = split_condition_token(&token).ok_or_else(|| {
            ParseError::new(
                line,
                format!(
                    "`@query` condition `{token}` expects `key=value` (operators: =, !=, >, >=, <, <=)"
                ),
            )
        })?;
        let duplicate = |seen: &mut bool, name: &str| -> Result<(), ParseError> {
            if std::mem::replace(seen, true) {
                Err(ParseError::new(
                    line,
                    format!("duplicate `{name}` condition in `@query`"),
                ))
            } else {
                Ok(())
            }
        };
        match key {
            "collection" => {
                if op != "=" {
                    return Err(ParseError::new(
                        line,
                        format!("`collection` only supports `=` in `@query`, got `{op}`"),
                    ));
                }
                duplicate(&mut seen_col, "collection")?;
                filter.collections = split_list(raw, line)?;
            }
            "tag" => {
                if op != "=" {
                    return Err(ParseError::new(
                        line,
                        format!("`tag` only supports `=` in `@query`, got `{op}`"),
                    ));
                }
                duplicate(&mut seen_tag, "tag")?;
                filter.tags = split_list(raw, line)?;
            }
            "sort" => {
                if op != "=" {
                    return Err(ParseError::new(
                        line,
                        format!("`sort` only supports `=` in `@query`, got `{op}`"),
                    ));
                }
                duplicate(&mut seen_sort, "sort")?;
                filter.sort = match unquote(raw, line)?.as_str() {
                    "-mtime" => SortOrder::MtimeDesc,
                    "mtime" => SortOrder::MtimeAsc,
                    "title" => SortOrder::TitleAsc,
                    "-title" => SortOrder::TitleDesc,
                    "path" => SortOrder::PathAsc,
                    "-path" => SortOrder::PathDesc,
                    other => {
                        let (desc, key) = match other.strip_prefix('-') {
                            Some(rest) => (true, rest),
                            None => (false, other),
                        };
                        if !is_valid_property_key(key) || is_reserved_property_key(key) {
                            return Err(ParseError::new(
                                line,
                                format!(
                                    "unknown sort `{other}` (supported: -mtime, mtime, title, -title, path, -path, or a custom property like priority / -priority)"
                                ),
                            ));
                        }
                        if desc {
                            SortOrder::PropertyDesc(key.to_string())
                        } else {
                            SortOrder::PropertyAsc(key.to_string())
                        }
                    }
                };
            }
            other => {
                validate_property_key(other, line)?;
                if !seen_properties.insert(other.to_string()) {
                    return Err(ParseError::new(
                        line,
                        format!("duplicate `{other}` condition in `@query`"),
                    ));
                }
                let op = match op {
                    "=" => PropertyOp::Eq,
                    "!=" => PropertyOp::Ne,
                    ">" => PropertyOp::Gt,
                    ">=" => PropertyOp::Ge,
                    "<" => PropertyOp::Lt,
                    "<=" => PropertyOp::Le,
                    other => {
                        return Err(ParseError::new(
                            line,
                            format!("unknown `@query` operator `{other}`"),
                        ))
                    }
                };
                filter.properties.push(PropertyCondition {
                    key: other.to_string(),
                    op,
                    values: split_list(raw, line)?,
                });
            }
        }
    }
    doc.queries.push(QueryDecl {
        var: var.to_string(),
        filter,
        line,
    });
    Ok(())
}

fn parse_output(doc: &mut Document, rest: &str, line: usize) -> Result<(), ParseError> {
    let tokens = tokenize_args(rest, line)?;
    let [token] = tokens.as_slice() else {
        return Err(ParseError::new(
            line,
            "`@output` expects one relative path (quote it if it contains spaces)",
        ));
    };
    let value = unquote(token, line)?;
    if value.is_empty() {
        return Err(ParseError::new(line, "`@output` path cannot be empty"));
    }
    let path = Path::new(&value);
    if path.is_absolute()
        || path.components().any(|c| {
            matches!(
                c,
                std::path::Component::ParentDir
                    | std::path::Component::RootDir
                    | std::path::Component::Prefix(_)
            )
        })
    {
        return Err(ParseError::new(
            line,
            "`@output` path must be relative to the note directory and must not contain `..`",
        ));
    }
    if doc.output.is_some() {
        return Err(ParseError::new(line, "duplicate `@output` directive"));
    }
    doc.output = Some(value);
    Ok(())
}

fn parse_trigger(doc: &mut Document, rest: &str, line: usize) -> Result<(), ParseError> {
    let tokens = tokenize_args(rest, line)?;
    let trigger = match tokens.as_slice() {
        [cmd, time] if cmd == "at" => {
            let time = unquote(time, line)?;
            validate_time(&time, line)?;
            Trigger::At(time)
        }
        [cmd, day, time] if cmd == "every" && day == "day" => {
            let time = unquote(time, line)?;
            validate_time(&time, line)?;
            Trigger::EveryDay(time)
        }
        [one] if one.starts_with("cron=") => {
            let expr = unquote(&one["cron=".len()..], line)?;
            validate_cron(&expr, line)?;
            Trigger::Cron(expr)
        }
        [cmd, expr] if cmd == "cron" => {
            let expr = unquote(expr, line)?;
            validate_cron(&expr, line)?;
            Trigger::Cron(expr)
        }
        [] => {
            return Err(ParseError::new(
                line,
                "`@trigger` expects `at HH:MM`, `every day HH:MM`, or `cron=\"...\"`",
            ))
        }
        _ => return Err(ParseError::new(
            line,
            "unsupported `@trigger` form (use `at HH:MM`, `every day HH:MM`, or `cron=\"...\"`)",
        )),
    };
    doc.triggers.push(trigger);
    Ok(())
}

fn validate_time(time: &str, line: usize) -> Result<(), ParseError> {
    let parsed = time.split_once(':').and_then(|(h, m)| {
        let hour: u32 = h.parse().ok()?;
        let minute: u32 = m.parse().ok()?;
        (hour <= 23 && minute <= 59 && !m.contains(':')).then_some(())
    });
    parsed.ok_or_else(|| ParseError::new(line, format!("invalid time `{time}` (expected HH:MM)")))
}

fn validate_cron(expr: &str, line: usize) -> Result<(), ParseError> {
    crate::schedule::Cron::parse(expr)
        .map(|_| ())
        .map_err(|message| ParseError::new(line, message))
}
