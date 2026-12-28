use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use notee_core::{
    is_reserved_property_key, is_valid_property_key, search_vault, NoteeError, SearchHit,
    SearchOptions, Vault,
};
use serde_json::{json, Value};

use crate::ui::shorten_home;
use crate::workspace;

pub struct SearchArgs {
    pub query: Vec<String>,
    pub regex: bool,
    pub collection: Vec<String>,
    pub tag: Vec<String>,
    pub property: Vec<String>,
    pub limit: usize,
}

fn parse_property_filters(raw: &[String]) -> Result<BTreeMap<String, String>, NoteeError> {
    let mut filters = BTreeMap::new();
    for item in raw {
        let (key, value) = item.split_once('=').ok_or_else(|| {
            NoteeError::Invalid(format!("--property expects KEY=VALUE, got `{item}`"))
        })?;
        let key = key.trim();
        if !is_valid_property_key(key) || is_reserved_property_key(key) {
            return Err(NoteeError::Invalid(format!(
                "invalid --property key `{key}` (use a custom property name)"
            )));
        }
        if filters.insert(key.to_string(), value.to_string()).is_some() {
            return Err(NoteeError::Invalid(format!(
                "duplicate --property key `{key}`"
            )));
        }
    }
    Ok(filters)
}

fn hit_with_root(hit: &SearchHit, root: &Path) -> Value {
    let mut value = serde_json::to_value(hit).unwrap_or(Value::Null);
    if let Some(object) = value.as_object_mut() {
        object.insert("root".to_string(), json!(root.display().to_string()));
    }
    value
}

pub fn run_search(
    root: Option<&Path>,
    args: SearchArgs,
    json_mode: bool,
) -> Result<(), NoteeError> {
    let query = args.query.join(" ").trim().to_string();
    if query.is_empty() {
        return Err(NoteeError::Invalid(
            "search query cannot be empty".to_string(),
        ));
    }
    if args.limit == 0 {
        return Err(NoteeError::Invalid(
            "--limit must be at least 1".to_string(),
        ));
    }
    let properties = parse_property_filters(&args.property)?;
    let options = SearchOptions {
        query,
        regex: args.regex,
        collections: args.collection,
        tags: args.tag,
        properties,
    };
    let scope = workspace::resolve_scope(root)?;
    let single = scope.roots.len() == 1;
    let mut warnings = scope.warnings.clone();
    let mut hits: Vec<(PathBuf, SearchHit)> = Vec::new();
    for workspace_root in &scope.roots {
        let vault = match Vault::load(workspace_root) {
            Ok(vault) => vault,
            Err(error) => {
                if single {
                    return Err(error);
                }
                warnings.push(format!("{}: {error}", shorten_home(workspace_root)));
                continue;
            }
        };
        for warning in vault.warnings() {
            if single {
                warnings.push(warning.clone());
            } else {
                warnings.push(format!("{}: {warning}", shorten_home(workspace_root)));
            }
        }
        match search_vault(&vault, &options) {
            Ok(found) => hits.extend(found.into_iter().map(|hit| (workspace_root.clone(), hit))),
            Err(error) => {
                if single {
                    return Err(error);
                }
                warnings.push(format!("{}: {error}", shorten_home(workspace_root)));
            }
        }
    }
    hits.sort_by(|(_, a), (_, b)| {
        b.matches
            .len()
            .cmp(&a.matches.len())
            .then_with(|| a.rel_path.cmp(&b.rel_path))
            .then_with(|| a.path.cmp(&b.path))
    });
    let total = hits.len();
    hits.truncate(args.limit);

    if json_mode {
        if single {
            let results: Vec<Value> = hits
                .iter()
                .map(|(_, hit)| hit_with_root(hit, Path::new("")))
                .collect();
            let results: Vec<Value> = results
                .into_iter()
                .map(|mut value| {
                    if let Some(object) = value.as_object_mut() {
                        object.remove("root");
                    }
                    value
                })
                .collect();
            println!(
                "{}",
                json!({
                    "ok": true,
                    "command": "search",
                    "root": scope.roots[0].display().to_string(),
                    "query": options.query,
                    "regex": options.regex,
                    "results": results,
                    "warnings": warnings,
                })
            );
        } else {
            let results: Vec<Value> = hits
                .iter()
                .map(|(workspace_root, hit)| hit_with_root(hit, workspace_root))
                .collect();
            let roots: Vec<String> = scope
                .roots
                .iter()
                .map(|path| path.display().to_string())
                .collect();
            println!(
                "{}",
                json!({
                    "ok": true,
                    "command": "search",
                    "roots": roots,
                    "query": options.query,
                    "regex": options.regex,
                    "results": results,
                    "warnings": warnings,
                })
            );
        }
        return Ok(());
    }

    if hits.is_empty() {
        println!("（没有匹配的笔记）");
    } else {
        for (_, hit) in &hits {
            if hit.matches.is_empty() {
                println!("{}: (匹配标题/文件名)", hit.path);
            } else {
                for matched in &hit.matches {
                    println!("{}:{}: {}", hit.path, matched.line, matched.text);
                }
            }
        }
        if total > hits.len() {
            println!(
                "（共 {total} 篇匹配，显示前 {} 篇；用 --limit 调整）",
                hits.len()
            );
        }
    }
    for warning in &warnings {
        eprintln!("notee: 警告: {warning}");
    }
    Ok(())
}
