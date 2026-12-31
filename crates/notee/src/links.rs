use std::io::Read;
use std::path::{Path, PathBuf};

use notee_core::{LinkIndex, NoteeError};
use serde_json::{json, Value};

use crate::ui::shorten_home;
use crate::workspace;

fn build_index(root: &Path, stdin_note: Option<&Path>) -> Result<LinkIndex, NoteeError> {
    match stdin_note {
        Some(note) => {
            let mut text = String::new();
            std::io::stdin()
                .read_to_string(&mut text)
                .map_err(|source| NoteeError::io("<stdin>", source))?;
            LinkIndex::build_with_overlay(root, note, &text)
        }
        None => LinkIndex::build(root),
    }
}

fn print_index(index: &LinkIndex, header: Option<&str>) {
    if let Some(header) = header {
        println!("[{header}]");
    }
    let stats = &index.stats;
    println!(
        "{}",message!("笔记 {} · 链接 {} · 已解析 {} · 坏链 {} · 多义 {} · 缺标题 {} · 孤儿 {}","Notes {} · Links {} · Resolved {} · Broken {} · Ambiguous {} · Missing headings {} · Orphans {}",
        stats.notes,
        stats.links,
        stats.resolved,
        stats.broken,
        stats.ambiguous,
        stats.missing_heading,
        stats.orphans
    ));
    let inbox = crate::language::inbox_label(tr!("（未收纳）", "[Inbox]"), |label| {
        stats.collections.iter().any(|c| c.name == label)
    });
    for c in &stats.collections {
        let name = if c.name.is_empty() { &inbox } else { &c.name };
        println!(
            "{}",
            message!(
                "  {}  {} 篇  {} 链接  坏链 {}  多义 {}  缺标题 {}",
                "  {}  Notes {}  Links {}  Broken {}  Ambiguous {}  Missing headings {}",
                name,
                c.notes,
                c.links,
                c.broken,
                c.ambiguous,
                c.missing_heading
            )
        );
    }
    for broken in &stats.broken_links {
        println!("  {}:{}  [[{}]]", broken.source, broken.line, broken.label);
    }
}

pub fn run_links(
    root: Option<&Path>,
    stdin_note: Option<&Path>,
    json_mode: bool,
) -> Result<(), NoteeError> {
    let mut scope = workspace::resolve_scope(root)?;
    if let Some(note) = stdin_note {
        if scope.roots.len() != 1 {
            let note_abs = if note.is_absolute() {
                note.to_path_buf()
            } else {
                std::env::current_dir()
                    .map_err(|source| NoteeError::io(".", source))?
                    .join(note)
            };
            let ancestor = workspace::vault_ancestor(&note_abs).ok_or_else(|| {
                NoteeError::Invalid(message!(
                    "links --stdin-note 找不到笔记所在的 NoteE 库：{}",
                    "links --stdin-note could not find the vault for {}",
                    note.display()
                ))
            })?;
            scope.roots = vec![ancestor];
            scope.warnings.clear();
        }
    }

    if scope.roots.len() == 1 {
        let root = &scope.roots[0];
        let index = build_index(root, stdin_note)?;
        if json_mode {
            let mut payload = serde_json::to_value(&index).map_err(|e| {
                NoteeError::Invalid(message!(
                    "序列化链接信息失败：{e}",
                    "failed to serialize links output: {e}"
                ))
            })?;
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
        print_index(&index, None);
        for warning in &index.warnings {
            eprintln!(
                "{}",
                message!("notee: 警告: {warning}", "notee: warning: {warning}")
            );
        }
        return Ok(());
    }

    let mut warnings = scope.warnings.clone();
    let mut indexes: Vec<(PathBuf, LinkIndex)> = Vec::new();
    for workspace_root in &scope.roots {
        match build_index(workspace_root, None) {
            Ok(index) => indexes.push((workspace_root.clone(), index)),
            Err(error) => warnings.push(format!("{}: {error}", shorten_home(workspace_root))),
        }
    }
    for (workspace_root, index) in &indexes {
        for warning in &index.warnings {
            warnings.push(format!("{}: {warning}", shorten_home(workspace_root)));
        }
    }
    if json_mode {
        let workspaces: Vec<Value> = indexes
            .iter()
            .map(|(_, index)| serde_json::to_value(index).unwrap_or(Value::Null))
            .collect();
        println!(
            "{}",
            json!({
                "ok": true,
                "command": "links",
                "roots": scope.roots.iter().map(|r| r.display().to_string()).collect::<Vec<_>>(),
                "workspaces": workspaces,
                "warnings": warnings,
            })
        );
        return Ok(());
    }
    for (workspace_root, index) in &indexes {
        print_index(index, Some(&shorten_home(workspace_root)));
    }
    for warning in &warnings {
        eprintln!(
            "{}",
            message!("notee: 警告: {warning}", "notee: warning: {warning}")
        );
    }
    Ok(())
}
