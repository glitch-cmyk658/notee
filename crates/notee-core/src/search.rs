//! Full-text search over a vault.
//!
//! Works on the parsed [`Vault`] (which reuses the disposable
//! `.state/vault-index.json` cache). Literal queries split on whitespace and
//! require every word to match case-insensitively; `--regex` treats the whole
//! query as one case-insensitive multiline regular expression (`^`/`$` match
//! line boundaries). The searchable haystack
//! covers the file stem, title, collection, tags, custom property key/values
//! and the note's raw Markdown text.

use std::collections::BTreeMap;

use regex::RegexBuilder;
use serde::Serialize;

use crate::error::NoteeError;
use crate::language::{diagnostics, localized, Language};
use crate::properties::{is_reserved_property_key, is_valid_property_key};
use crate::vault::{NoteRecord, Vault};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SearchOptions {
    /// May be empty for a non-regex search with at least one metadata filter.
    pub query: String,
    /// Treat `query` as one regular expression instead of whitespace-split
    /// literal terms.
    pub regex: bool,
    /// Any of these collections matches (empty string means 未收纳).
    pub collections: Vec<String>,
    /// Any of these tags matches.
    pub tags: Vec<String>,
    /// Custom property equality conditions (ANDed).
    pub properties: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct SearchMatch {
    /// 1-based line number in the note.
    pub line: usize,
    pub text: String,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct SearchHit {
    pub path: String,
    pub rel_path: String,
    pub title: String,
    pub collection: Option<String>,
    pub tags: Vec<String>,
    pub properties: BTreeMap<String, String>,
    /// Matching lines in line order. Empty when only the file stem/title/
    /// metadata matched (for example searching for the file name).
    pub matches: Vec<SearchMatch>,
}

enum Matcher {
    Literal { terms: Vec<String> },
    Regex(regex::Regex),
}

impl Matcher {
    fn build(options: &SearchOptions) -> Result<Self, NoteeError> {
        let query = options.query.trim();
        if query.is_empty() {
            return Err(NoteeError::Invalid(localized!(
                diagnostics(Language::English),
                "搜索内容不能为空",
                "search query cannot be empty"
            )));
        }
        if options.regex {
            let regex = RegexBuilder::new(query)
                .case_insensitive(true)
                .multi_line(true)
                .build()
                .map_err(|error| {
                    NoteeError::Invalid(localized!(
                        diagnostics(Language::English),
                        "正则表达式 `{query}` 无效：{error}",
                        "invalid regex `{query}`: {error}"
                    ))
                })?;
            return Ok(Self::Regex(regex));
        }
        let terms: Vec<String> = query
            .split_whitespace()
            .map(|term| term.to_lowercase())
            .collect();
        if terms.is_empty() {
            return Err(NoteeError::Invalid(localized!(
                diagnostics(Language::English),
                "搜索内容不能为空",
                "search query cannot be empty"
            )));
        }
        Ok(Self::Literal { terms })
    }

    fn matches(&self, text: &str) -> bool {
        match self {
            Matcher::Literal { terms } => {
                let lower = text.to_lowercase();
                terms.iter().all(|term| lower.contains(term))
            }
            Matcher::Regex(regex) => regex.is_match(text),
        }
    }

    fn line_matches(&self, line: &str) -> bool {
        match self {
            Matcher::Literal { terms } => {
                let lower = line.to_lowercase();
                terms.iter().any(|term| lower.contains(term))
            }
            Matcher::Regex(regex) => regex.is_match(line),
        }
    }
}

fn validate_options(options: &SearchOptions) -> Result<(), NoteeError> {
    for key in options.properties.keys() {
        if !is_valid_property_key(key) || is_reserved_property_key(key) {
            return Err(NoteeError::Invalid(localized!(
                diagnostics(Language::English),
                "属性筛选键 `{key}` 无效",
                "invalid property filter key `{key}`"
            )));
        }
    }
    Ok(())
}

fn matches_filters(note: &NoteRecord, options: &SearchOptions) -> bool {
    if !options.collections.is_empty() {
        let collection = note.collection.as_deref().unwrap_or("");
        if !options
            .collections
            .iter()
            .any(|wanted| wanted == collection)
        {
            return false;
        }
    }
    if !options.tags.is_empty() && !options.tags.iter().any(|wanted| note.tags.contains(wanted)) {
        return false;
    }
    options
        .properties
        .iter()
        .all(|(key, value)| note.properties.get(key).map(String::as_str) == Some(value.as_str()))
}

fn haystack(note: &NoteRecord) -> String {
    let mut text = String::new();
    if let Some(stem) = note.rel_path.file_stem() {
        text.push_str(&stem.to_string_lossy());
        text.push('\n');
    }
    text.push_str(&note.title);
    text.push('\n');
    if let Some(collection) = &note.collection {
        text.push_str(collection);
        text.push('\n');
    }
    for tag in &note.tags {
        text.push_str(tag);
        text.push('\n');
    }
    for (key, value) in &note.properties {
        text.push_str(key);
        text.push('=');
        text.push_str(value);
        text.push('\n');
    }
    text.push_str(&note.text);
    text
}

/// Search one vault. Hits are sorted by matched line count (descending), then
/// relative path; callers apply any result limit after merging workspaces.
pub fn search_vault(vault: &Vault, options: &SearchOptions) -> Result<Vec<SearchHit>, NoteeError> {
    validate_options(options)?;
    let has_filters = !options.collections.is_empty()
        || !options.tags.is_empty()
        || !options.properties.is_empty();
    let matcher = if has_filters && !options.regex && options.query.trim().is_empty() {
        None
    } else {
        Some(Matcher::build(options)?)
    };
    let mut hits: Vec<SearchHit> = Vec::new();
    for note in vault.notes() {
        if !matches_filters(note, options) {
            continue;
        }
        let matches = if let Some(matcher) = &matcher {
            if !matcher.matches(&haystack(note)) {
                continue;
            }
            note.text
                .lines()
                .enumerate()
                .filter(|(_, line)| matcher.line_matches(line))
                .map(|(idx, line)| SearchMatch {
                    line: idx + 1,
                    text: line.trim().to_string(),
                })
                .collect()
        } else {
            Vec::new()
        };
        hits.push(SearchHit {
            path: note.abs_path.to_string_lossy().into_owned(),
            rel_path: note.rel_path.to_string_lossy().into_owned(),
            title: note.title.clone(),
            collection: note.collection.clone(),
            tags: note.tags.clone(),
            properties: note.properties.clone(),
            matches,
        });
    }
    hits.sort_by(|a, b| {
        b.matches
            .len()
            .cmp(&a.matches.len())
            .then_with(|| a.rel_path.cmp(&b.rel_path))
            .then_with(|| a.path.cmp(&b.path))
    });
    Ok(hits)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vault::Vault;
    use std::fs;
    use tempfile::tempdir;

    fn vault_with_notes() -> (tempfile::TempDir, Vault) {
        let dir = tempdir().unwrap();
        let root = dir.path();
        fs::write(root.join(".notee"), "").unwrap();
        fs::write(
            root.join("alpha.md"),
            "# Alpha\n@property collection=\"工作\" tag=\"期末\" status=\"doing\" priority=\"P1\"\n正文里写着项目计划\n",
        )
        .unwrap();
        fs::write(
            root.join("beta.md"),
            "# Beta\n@property collection=\"学习\" tag=\"复习\" status=\"todo\"\n这里也有项目两个字\n第二行提到计划\n",
        )
        .unwrap();
        fs::write(
            root.join("gamma.md"),
            "# Gamma\n@property collection=\"工作\" tag=\"期末\"\n只有别的词\n",
        )
        .unwrap();
        fs::write(root.join("onlyname.md"), "# Heading\n正文没有关键词\n").unwrap();
        let vault = Vault::load(root).unwrap();
        (dir, vault)
    }

    #[test]
    fn literal_terms_are_anded_case_insensitively() {
        let (_dir, vault) = vault_with_notes();
        let options = SearchOptions {
            query: "项目 计划".to_string(),
            ..Default::default()
        };
        let hits = search_vault(&vault, &options).unwrap();
        let titles: Vec<&str> = hits.iter().map(|hit| hit.title.as_str()).collect();
        assert_eq!(titles, vec!["Beta", "Alpha"]);
        let alpha = hits.iter().find(|hit| hit.title == "Alpha").unwrap();
        assert_eq!(alpha.matches.len(), 1);
        assert_eq!(alpha.matches[0].line, 3);
        assert_eq!(alpha.matches[0].text, "正文里写着项目计划");
        assert_eq!(
            alpha.properties.get("status").map(String::as_str),
            Some("doing")
        );
        let beta = hits.iter().find(|hit| hit.title == "Beta").unwrap();
        assert_eq!(beta.matches.len(), 2);
        assert_eq!(beta.matches[0].line, 3);
        assert_eq!(beta.matches[1].line, 4);
    }

    #[test]
    fn search_covers_filename_metadata_and_skips_unmatched_notes() {
        let (_dir, vault) = vault_with_notes();
        let hits = search_vault(
            &vault,
            &SearchOptions {
                query: "onlyname".to_string(),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].rel_path, "onlyname.md");
        assert!(hits[0].matches.is_empty());

        let hits = search_vault(
            &vault,
            &SearchOptions {
                query: "ALPHA".to_string(),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].rel_path, "alpha.md");
        // Case-insensitive matching finds the title line.
        assert_eq!(hits[0].matches.len(), 1);
        // Property values in the raw text are searchable as lines too.
        let hits = search_vault(
            &vault,
            &SearchOptions {
                query: "todo".to_string(),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].title, "Beta");
        assert_eq!(hits[0].matches.len(), 1);
        assert!(hits[0].matches[0].text.contains("status=\"todo\""));

        let hits = search_vault(
            &vault,
            &SearchOptions {
                query: "nothing-here".to_string(),
                ..Default::default()
            },
        )
        .unwrap();
        assert!(hits.is_empty());
    }

    #[test]
    fn filters_compose_and_property_filters_are_exact() {
        let (_dir, vault) = vault_with_notes();
        let options = SearchOptions {
            query: "项目".to_string(),
            tags: vec!["期末".to_string()],
            ..Default::default()
        };
        let hits = search_vault(&vault, &options).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].title, "Alpha");

        let mut properties = BTreeMap::new();
        properties.insert("status".to_string(), "todo".to_string());
        let hits = search_vault(
            &vault,
            &SearchOptions {
                query: "项目".to_string(),
                properties,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].title, "Beta");

        let hits = search_vault(
            &vault,
            &SearchOptions {
                query: "项目".to_string(),
                collections: vec!["学习".to_string()],
                tags: vec!["期末".to_string()],
                ..Default::default()
            },
        )
        .unwrap();
        assert!(hits.is_empty());
    }

    #[test]
    fn filters_alone_skip_line_matching_and_keep_path_order() {
        let (_dir, vault) = vault_with_notes();
        let mut options = SearchOptions {
            tags: vec!["复习".into(), "期末".into()],
            ..Default::default()
        };
        let hits = search_vault(&vault, &options).unwrap();
        assert_eq!(
            hits.iter()
                .map(|hit| hit.title.as_str())
                .collect::<Vec<_>>(),
            ["Alpha", "Beta", "Gamma"]
        );
        assert!(hits.iter().all(|hit| hit.matches.is_empty()));
        options.regex = true;
        assert!(search_vault(&vault, &options).is_err());
    }

    #[test]
    fn regex_mode_is_case_insensitive_and_reports_bad_patterns() {
        let (_dir, vault) = vault_with_notes();
        let hits = search_vault(
            &vault,
            &SearchOptions {
                query: "项目".to_string(),
                regex: true,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(hits.len(), 2);
        let hits = search_vault(
            &vault,
            &SearchOptions {
                query: "^alpha$".to_string(),
                regex: true,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].rel_path, "alpha.md");
        let error = search_vault(
            &vault,
            &SearchOptions {
                query: "(".to_string(),
                regex: true,
                ..Default::default()
            },
        )
        .unwrap_err();
        assert!(matches!(error, NoteeError::Invalid(message) if message.contains("invalid regex")));
        let error = search_vault(
            &vault,
            &SearchOptions {
                query: "   ".to_string(),
                ..Default::default()
            },
        )
        .unwrap_err();
        assert!(matches!(error, NoteeError::Invalid(message) if message.contains("empty")));
        let mut properties = BTreeMap::new();
        properties.insert("sort".to_string(), "x".to_string());
        let error = search_vault(
            &vault,
            &SearchOptions {
                query: "x".to_string(),
                properties,
                ..Default::default()
            },
        )
        .unwrap_err();
        assert!(
            matches!(error, NoteeError::Invalid(message) if message.contains("invalid property"))
        );
    }
}
