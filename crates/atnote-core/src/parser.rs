use crate::ast::*;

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
    opener_line: usize,
    start_line: usize,
    lines: Vec<String>,
}

/// Parse an atnote Markdown note.
///
/// Directives must start at column 0. Lines inside Markdown fenced code blocks
/// (``` or ~~~) are ignored by the directive parser. A line starting with `\@`
/// is treated as ordinary prose (the backslash escapes the directive).
pub fn parse_note(source: &str) -> Result<Document, ParseError> {
    let lines: Vec<&str> = source.lines().collect();
    let mut doc = Document::default();
    let mut title: Option<String> = None;
    let mut fence: Option<(char, usize)> = None;
    let mut code: Option<BlockBuilder> = None;

    for (idx, raw_line) in lines.iter().enumerate() {
        let line_no = idx + 1;
        let line = if idx == 0 {
            raw_line.strip_prefix('\u{feff}').unwrap_or(raw_line)
        } else {
            *raw_line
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

        if let Some((ch, len)) = fence {
            if is_fence_close(line, ch, len) {
                fence = None;
            }
            continue;
        }

        if let Some((ch, len)) = detect_fence_open(line) {
            fence = Some((ch, len));
            continue;
        }

        if let Some(directive_body) = line.strip_prefix('@') {
            let (keyword, rest) = split_directive(directive_body);
            match keyword {
                "py" => {
                    if !rest.trim().is_empty() {
                        return Err(ParseError::new(
                            line_no,
                            "`@py` takes no arguments in v0.1; write a bare `@py` line",
                        ));
                    }
                    code = Some(BlockBuilder {
                        lang: "py".to_string(),
                        opener_line: line_no,
                        start_line: line_no + 1,
                        lines: Vec::new(),
                    });
                }
                "end" => {
                    return Err(ParseError::new(
                        line_no,
                        "unexpected `@end` outside a code block",
                    ));
                }
                "input" => parse_input(&mut doc, rest, line_no)?,
                "query" => parse_query(&mut doc, rest, line_no)?,
                "property" => parse_property(&mut doc, rest, line_no)?,
                "trigger" => parse_trigger(&mut doc, rest, line_no)?,
                "output" => parse_output(&mut doc, rest, line_no)?,
                "" => {
                    return Err(ParseError::new(
                        line_no,
                        "stray `@` at start of line (escape it as `\\@`)",
                    ));
                }
                other => {
                    return Err(ParseError::new(
                        line_no,
                        format!(
                            "unknown directive `@{other}` (escape a literal line-start `@` as `\\@`)"
                        ),
                    ));
                }
            }
            continue;
        }

        if title.is_none() {
            title = title_from_line(line);
        }
    }

    if let Some(builder) = code {
        return Err(ParseError::new(
            builder.opener_line,
            format!("unclosed `@{}` code block (missing `@end`)", builder.lang),
        ));
    }

    doc.title = title;
    Ok(doc)
}

fn split_directive(body: &str) -> (&str, &str) {
    match body.find(char::is_whitespace) {
        Some(idx) => (&body[..idx], &body[idx..]),
        None => (body, ""),
    }
}

fn detect_fence_open(line: &str) -> Option<(char, usize)> {
    let trimmed = line.trim_start();
    let ch = trimmed.chars().next()?;
    if ch != '`' && ch != '~' {
        return None;
    }
    let count = trimmed.chars().take_while(|&c| c == ch).count();
    if count >= 3 {
        Some((ch, count))
    } else {
        None
    }
}

fn is_fence_close(line: &str, ch: char, len: usize) -> bool {
    let trimmed = line.trim_start();
    let count = trimmed.chars().take_while(|&c| c == ch).count();
    count >= len && trimmed[count..].trim().is_empty()
}

fn title_from_line(line: &str) -> Option<String> {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return None;
    }
    let unescaped = match trimmed.strip_prefix("\\@") {
        Some(rest) => format!("@{rest}"),
        None => trimmed.to_string(),
    };
    let text = unescaped.trim();
    let hashes = text.chars().take_while(|&c| c == '#').count();
    let candidate = if hashes > 0
        && hashes < text.len()
        && text
            .chars()
            .nth(hashes)
            .map(|c| c.is_whitespace())
            .unwrap_or(false)
    {
        text[hashes..].trim()
    } else {
        text
    };
    if candidate.is_empty() {
        None
    } else {
        Some(candidate.to_string())
    }
}

/// Split directive arguments on whitespace, keeping quoted strings (and any
/// whitespace inside them) as part of the current token. Quotes are preserved
/// in the raw tokens and removed later by `unquote`.
fn tokenize_args(input: &str, line: usize) -> Result<Vec<String>, ParseError> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut in_quotes = false;
    let mut has_content = false;
    let mut chars = input.chars();

    while let Some(c) = chars.next() {
        if c == '"' {
            in_quotes = !in_quotes;
            current.push(c);
            has_content = true;
        } else if c == '\\' && in_quotes {
            current.push(c);
            match chars.next() {
                Some(next) => current.push(next),
                None => {
                    return Err(ParseError::new(
                        line,
                        "trailing backslash inside quoted string",
                    ))
                }
            }
            has_content = true;
        } else if c.is_whitespace() && !in_quotes {
            if has_content || !current.is_empty() {
                tokens.push(std::mem::take(&mut current));
                has_content = false;
            }
        } else {
            current.push(c);
            has_content = true;
        }
    }

    if in_quotes {
        return Err(ParseError::new(line, "unterminated quoted string"));
    }
    if has_content || !current.is_empty() {
        tokens.push(current);
    }
    Ok(tokens)
}

/// Remove surrounding double quotes and process simple backslash escapes.
/// Bare values are returned as-is.
fn unquote(raw: &str, line: usize) -> Result<String, ParseError> {
    let s = raw.trim();
    if s.starts_with('"') {
        if s.len() < 2 || !s.ends_with('"') {
            return Err(ParseError::new(line, "unterminated quoted string"));
        }
        let inner = &s[1..s.len() - 1];
        let mut out = String::new();
        let mut chars = inner.chars();
        while let Some(c) = chars.next() {
            if c == '\\' {
                match chars.next() {
                    Some('"') => out.push('"'),
                    Some('\\') => out.push('\\'),
                    Some('n') => out.push('\n'),
                    Some('t') => out.push('\t'),
                    Some(other) => {
                        out.push('\\');
                        out.push(other);
                    }
                    None => {
                        return Err(ParseError::new(
                            line,
                            "trailing backslash inside quoted string",
                        ))
                    }
                }
            } else if c == '"' {
                return Err(ParseError::new(
                    line,
                    "unexpected `\"` inside quoted string (escape it as `\\\"`)",
                ));
            } else {
                out.push(c);
            }
        }
        Ok(out)
    } else if s.ends_with('"') {
        Err(ParseError::new(line, "stray `\"` at end of value"))
    } else {
        Ok(s.to_string())
    }
}

fn split_list(raw: &str, line: usize) -> Result<Vec<String>, ParseError> {
    let s = raw.trim();
    if s.is_empty() {
        return Err(ParseError::new(line, "empty value list"));
    }
    let mut parts = Vec::new();
    let mut current = String::new();
    let mut in_quotes = false;
    let mut chars = s.chars();

    while let Some(c) = chars.next() {
        match c {
            '"' => {
                in_quotes = !in_quotes;
                current.push(c);
            }
            '\\' if in_quotes => {
                current.push('\\');
                match chars.next() {
                    Some(next) => current.push(next),
                    None => {
                        return Err(ParseError::new(
                            line,
                            "trailing backslash inside quoted string",
                        ))
                    }
                }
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
    let (key, raw_value) = token.split_once('=').ok_or_else(|| {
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
    Ok((key, raw_value.trim()))
}

fn validate_ident(name: &str, line: usize, what: &str) -> Result<(), ParseError> {
    let mut chars = name.chars();
    let valid_first = matches!(chars.next(), Some(c) if c.is_ascii_alphabetic() || c == '_');
    if !valid_first || !chars.all(|c| c.is_ascii_alphanumeric() || c == '_') {
        return Err(ParseError::new(
            line,
            format!(
                "invalid {what} `{name}` (use an ASCII identifier: letter or _ first, then letters/digits/_)"
            ),
        ));
    }
    Ok(())
}

fn parse_input(doc: &mut Document, rest: &str, line: usize) -> Result<(), ParseError> {
    let tokens = tokenize_args(rest, line)?;
    if tokens.len() != 1 {
        return Err(ParseError::new(
            line,
            "`@input` expects one name, optionally `name=\"default\"`",
        ));
    }
    let raw = &tokens[0];
    let (name, default) = match raw.split_once('=') {
        Some((name, raw_default)) => (name.trim(), Some(unquote(raw_default, line)?)),
        None => (raw.trim(), None),
    };
    validate_ident(name, line, "input name")?;
    if doc.inputs.iter().any(|input| input.name == name) {
        return Err(ParseError::new(line, format!("duplicate `@input {name}`")));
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
            "`@property` expects at least one of `collection=...` or `tag=...`",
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
                return Err(ParseError::new(
                    line,
                    format!("unknown `@property` key `{other}` (supported: collection, tag)"),
                ));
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

    let tokens = tokenize_args(conditions.trim(), line)?;
    let mut filter = QueryFilter::default();
    let mut seen_collection = false;
    let mut seen_tag = false;
    let mut seen_sort = false;

    for token in tokens {
        let (key, raw) = parse_kv(&token, line, "@query")?;
        match key {
            "collection" => {
                if seen_collection {
                    return Err(ParseError::new(
                        line,
                        "duplicate `collection` condition in `@query`",
                    ));
                }
                seen_collection = true;
                filter.collections = split_list(raw, line)?;
            }
            "tag" => {
                if seen_tag {
                    return Err(ParseError::new(
                        line,
                        "duplicate `tag` condition in `@query`",
                    ));
                }
                seen_tag = true;
                filter.tags = split_list(raw, line)?;
            }
            "sort" => {
                if seen_sort {
                    return Err(ParseError::new(
                        line,
                        "duplicate `sort` condition in `@query`",
                    ));
                }
                seen_sort = true;
                let value = unquote(raw, line)?;
                filter.sort = parse_sort(&value, line)?;
            }
            other => {
                return Err(ParseError::new(
                    line,
                    format!("unknown `@query` key `{other}` (supported: collection, tag, sort)"),
                ));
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

fn parse_sort(value: &str, line: usize) -> Result<SortOrder, ParseError> {
    match value {
        "-mtime" => Ok(SortOrder::MtimeDesc),
        "mtime" => Ok(SortOrder::MtimeAsc),
        "title" => Ok(SortOrder::TitleAsc),
        "-title" => Ok(SortOrder::TitleDesc),
        "path" => Ok(SortOrder::PathAsc),
        "-path" => Ok(SortOrder::PathDesc),
        other => Err(ParseError::new(
            line,
            format!(
                "unknown sort `{other}` (supported: -mtime, mtime, title, -title, path, -path)"
            ),
        )),
    }
}

fn parse_output(doc: &mut Document, rest: &str, line: usize) -> Result<(), ParseError> {
    let tokens = tokenize_args(rest, line)?;
    if tokens.len() != 1 {
        return Err(ParseError::new(
            line,
            "`@output` expects one relative path (quote it if it contains spaces)",
        ));
    }
    let value = unquote(&tokens[0], line)?;
    if value.is_empty() {
        return Err(ParseError::new(line, "`@output` path cannot be empty"));
    }
    let path = std::path::Path::new(&value);
    if path.is_absolute()
        || path.components().any(|component| {
            matches!(
                component,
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
    if tokens.is_empty() {
        return Err(ParseError::new(
            line,
            "`@trigger` expects `at HH:MM`, `every day HH:MM`, or `cron=\"...\"`",
        ));
    }

    let trigger = if tokens[0] == "at" {
        if tokens.len() != 2 {
            return Err(ParseError::new(
                line,
                "`@trigger at` expects exactly one HH:MM time",
            ));
        }
        let time = unquote(&tokens[1], line)?;
        validate_time(&time, line)?;
        Trigger::At(time)
    } else if tokens[0] == "every" {
        if tokens.len() != 3 || tokens[1] != "day" {
            return Err(ParseError::new(
                line,
                "`@trigger every` expects `every day HH:MM`",
            ));
        }
        let time = unquote(&tokens[2], line)?;
        validate_time(&time, line)?;
        Trigger::EveryDay(time)
    } else if tokens.len() == 1 && tokens[0].starts_with("cron=") {
        let raw = &tokens[0]["cron=".len()..];
        let expr = unquote(raw, line)?;
        validate_cron(&expr, line)?;
        Trigger::Cron(expr)
    } else if tokens[0] == "cron" {
        if tokens.len() != 2 {
            return Err(ParseError::new(
                line,
                "`@trigger cron` expects one quoted cron expression",
            ));
        }
        let expr = unquote(&tokens[1], line)?;
        validate_cron(&expr, line)?;
        Trigger::Cron(expr)
    } else {
        return Err(ParseError::new(
            line,
            "unsupported `@trigger` form (use `at HH:MM`, `every day HH:MM`, or `cron=\"...\"`)",
        ));
    };

    doc.triggers.push(trigger);
    Ok(())
}

fn validate_time(time: &str, line: usize) -> Result<(), ParseError> {
    let (hour, minute) = time
        .split_once(':')
        .ok_or_else(|| ParseError::new(line, format!("invalid time `{time}` (expected HH:MM)")))?;
    if minute.contains(':') {
        return Err(ParseError::new(
            line,
            format!("invalid time `{time}` (expected HH:MM)"),
        ));
    }
    let hour: u32 = hour
        .parse()
        .map_err(|_| ParseError::new(line, format!("invalid hour in time `{time}`")))?;
    let minute: u32 = minute
        .parse()
        .map_err(|_| ParseError::new(line, format!("invalid minute in time `{time}`")))?;
    if hour > 23 || minute > 59 {
        return Err(ParseError::new(
            line,
            format!("time `{time}` is out of range (HH 0-23, MM 0-59)"),
        ));
    }
    Ok(())
}

fn validate_cron(expr: &str, line: usize) -> Result<(), ParseError> {
    let fields: Vec<&str> = expr.split_whitespace().collect();
    if fields.len() != 5 {
        return Err(ParseError::new(
            line,
            format!("invalid cron `{expr}` (expected 5 fields: minute hour day month weekday)"),
        ));
    }
    const RANGES: [(u32, u32); 5] = [(0, 59), (0, 23), (1, 31), (1, 12), (0, 7)];

    for (index, field) in fields.iter().enumerate() {
        let (min, max) = RANGES[index];
        for part in field.split(',') {
            if part.is_empty() {
                return Err(ParseError::new(
                    line,
                    format!("empty item in cron field `{field}`"),
                ));
            }
            let (base, step) = match part.split_once('/') {
                Some((base, step)) => (base, Some(step)),
                None => (part, None),
            };
            if let Some(step) = step {
                if step.is_empty() || !step.chars().all(|c| c.is_ascii_digit()) {
                    return Err(ParseError::new(
                        line,
                        format!("invalid cron step `{step}` in field `{field}`"),
                    ));
                }
                let step: u32 = step.parse().map_err(|_| {
                    ParseError::new(
                        line,
                        format!("invalid cron step `{step}` in field `{field}`"),
                    )
                })?;
                if step == 0 {
                    return Err(ParseError::new(
                        line,
                        format!("cron step must be > 0 in field `{field}`"),
                    ));
                }
            }
            if base == "*" {
                continue;
            }
            if let Some((start, end)) = base.split_once('-') {
                if !start.chars().all(|c| c.is_ascii_digit())
                    || start.is_empty()
                    || !end.chars().all(|c| c.is_ascii_digit())
                    || end.is_empty()
                {
                    return Err(ParseError::new(
                        line,
                        format!("invalid cron range `{base}` in field `{field}`"),
                    ));
                }
                let start: u32 = start.parse().map_err(|_| {
                    ParseError::new(
                        line,
                        format!("invalid cron range `{base}` in field `{field}`"),
                    )
                })?;
                let end: u32 = end.parse().map_err(|_| {
                    ParseError::new(
                        line,
                        format!("invalid cron range `{base}` in field `{field}`"),
                    )
                })?;
                if start < min || end > max || start > end {
                    return Err(ParseError::new(
                        line,
                        format!(
                            "cron range `{base}` out of bounds for field `{field}` ({min}-{max})"
                        ),
                    ));
                }
            } else {
                if base.is_empty() || !base.chars().all(|c| c.is_ascii_digit()) {
                    return Err(ParseError::new(
                        line,
                        format!("invalid cron value `{base}` in field `{field}`"),
                    ));
                }
                let value: u32 = base.parse().map_err(|_| {
                    ParseError::new(
                        line,
                        format!("invalid cron value `{base}` in field `{field}`"),
                    )
                })?;
                if value < min || value > max {
                    return Err(ParseError::new(
                        line,
                        format!(
                            "cron value `{base}` out of bounds for field `{field}` ({min}-{max})"
                        ),
                    ));
                }
            }
        }
    }
    Ok(())
}
