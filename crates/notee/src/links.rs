use std::io::Read;
use std::path::Path;

use notee_core::{LinkIndex, NoteeError};
use serde_json::json;

use crate::tui::resolve_vault_root;

pub fn run_links(
    root: Option<&Path>,
    stdin_note: Option<&Path>,
    json_mode: bool,
) -> Result<(), NoteeError> {
    let root = resolve_vault_root(root)?;
    let index = match stdin_note {
        Some(note) => {
            let mut text = String::new();
            std::io::stdin()
                .read_to_string(&mut text)
                .map_err(|source| NoteeError::io("<stdin>", source))?;
            LinkIndex::build_with_overlay(&root, note, &text)?
        }
        None => LinkIndex::build(&root)?,
    };
    if json_mode {
        let mut payload = serde_json::to_value(&index)
            .map_err(|e| NoteeError::Invalid(format!("failed to serialize links output: {e}")))?;
        if let Some(object) = payload.as_object_mut() {
            object.insert("ok".into(), json!(true));
            object.insert("command".into(), json!("links"));
        }
        println!(
            "{}",
            serde_json::to_string(&payload).unwrap_or_else(|_| "{}".into())
        );
        return Ok(());
    }
    let stats = &index.stats;
    println!(
        "笔记 {} · 链接 {} · 已解析 {} · 坏链 {} · 多义 {} · 缺标题 {} · 孤儿 {}",
        stats.notes,
        stats.links,
        stats.resolved,
        stats.broken,
        stats.ambiguous,
        stats.missing_heading,
        stats.orphans
    );
    for c in &stats.collections {
        let name = if c.name.is_empty() {
            "（未收纳）"
        } else {
            &c.name
        };
        println!(
            "  {}  {} 篇  {} 链接  坏链 {}  多义 {}  缺标题 {}",
            name, c.notes, c.links, c.broken, c.ambiguous, c.missing_heading
        );
    }
    for broken in &stats.broken_links {
        println!("  {}:{}  [[{}]]", broken.source, broken.line, broken.label);
    }
    Ok(())
}
