use notee_core::{
    is_reserved_property_key, is_valid_property_key, search_vault, SearchHit, SearchOptions, Vault,
};

pub(super) fn search(
    lang: crate::language::Language,
    vault: &Vault,
    query: &str,
) -> Result<Vec<SearchHit>, String> {
    search_vault(vault, &parse(lang, query)?).map_err(|error| error.to_string())
}

// Consume one bare word or a double-quoted value, leaving the separator intact.
fn word(lang: crate::language::Language, input: &mut &str) -> Result<String, String> {
    let Some(rest) = input.strip_prefix('"') else {
        let end = input.find(char::is_whitespace).unwrap_or(input.len());
        let (value, tail) = input.split_at(end);
        *input = tail;
        return Ok(value.into());
    };
    let mut value = String::new();
    let mut chars = rest.chars();
    while let Some(ch) = chars.next() {
        match ch {
            '"' => {
                *input = chars.as_str();
                if !input.is_empty() && !input.starts_with(char::is_whitespace) {
                    return Err(lang
                        .text("双引号后需要空格", "Add a space after the closing quote")
                        .into());
                }
                return Ok(value);
            }
            '\\' if chars.as_str().starts_with(['"', '\\']) => value.push(chars.next().unwrap()),
            _ => value.push(ch),
        }
    }
    Err(lang.text("缺少结束双引号", "Missing closing quote").into())
}

fn parse(lang: crate::language::Language, mut input: &str) -> Result<SearchOptions, String> {
    let mut options = SearchOptions::default();
    let mut terms = Vec::new();
    while !input.is_empty() {
        input = input.trim_start();
        if input.is_empty() {
            break;
        }
        let token = input.split_whitespace().next().unwrap();
        let filter = token.split_once(':').filter(|(key, value)| {
            is_valid_property_key(key) && !value.starts_with("//") && !value.starts_with(':')
        });
        let Some((key, _)) = filter else {
            let term = word(lang, &mut input)?;
            if term.trim().is_empty() {
                return Err(lang.text("搜索词不能为空", "Enter a search term").into());
            }
            terms.push(term);
            continue;
        };
        input = &input[key.len() + 1..];
        let quoted = input.starts_with('"');
        let value = word(lang, &mut input)?;
        if value.is_empty() && (!quoted || key == "tag") {
            return Err(localized!(
                lang,
                "{key} 缺少筛选值",
                "Missing value for {key}"
            ));
        }
        match key {
            "tag" => options.tags.push(value),
            "collection" => options.collections.push(value),
            _ if is_reserved_property_key(key) => {
                return Err(localized!(
                    lang,
                    "{key} 是保留字段",
                    "{key} is a reserved field"
                ))
            }
            _ => {
                if options.properties.insert(key.into(), value).is_some() {
                    return Err(localized!(
                        lang,
                        "属性 {key} 重复",
                        "Duplicate property {key}"
                    ));
                }
            }
        }
    }
    options.query = terms.join(" ");
    Ok(options)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mixed_terms_and_filters() {
        let opts = parse(
            crate::language::Language::English,
            r#"计划 tag:甲 tag:乙 collection:"team A" owner:"小 王" project:NoteE 复盘"#,
        )
        .unwrap();
        assert_eq!(opts.query, "计划 复盘");
        assert_eq!(opts.tags, ["甲", "乙"]);
        assert_eq!(opts.collections, ["team A"]);
        assert_eq!(opts.properties["owner"], "小 王");
        assert_eq!(opts.properties["project"], "NoteE");
    }

    #[test]
    fn literals_and_escapes() {
        let opts = parse(crate::language::Language::English, r#"12:30 https://example.org:90/a 说明:内容 "project:NoteE" std::fs owner:"a\"b\\c" collection:"""#).unwrap();
        assert_eq!(
            opts.query,
            "12:30 https://example.org:90/a 说明:内容 project:NoteE std::fs"
        );
        assert_eq!(opts.properties["owner"], "a\"b\\c");
        assert_eq!(opts.collections, [""]);
        assert_eq!(
            parse(crate::language::Language::English, r#"owner:"""#)
                .unwrap()
                .properties["owner"],
            ""
        );
    }

    #[test]
    fn malformed_filters() {
        for input in [
            "tag:",
            "tag: word",
            "sort:1",
            "project:a project:b",
            "owner:\"a",
            "\"a\"b",
            "collection:",
            "tag:\"\"",
        ] {
            assert!(
                parse(crate::language::Language::English, input).is_err(),
                "{input}"
            );
        }
    }
}
