use std::cmp::Ordering;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use serde::Serialize;

use crate::ast::{QueryFilter, SortOrder, Trigger};
use crate::error::NoteeError;
use crate::parser::parse_note;

/// The value injected into Python for each note matched by `@query`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct QueryResultNote {
    pub title: String,
    pub text: String,
    pub collection: Option<String>,
    pub tags: Vec<String>,
    pub path: String,
}

#[derive(Debug, Clone)]
pub struct NoteRecord {
    pub abs_path: PathBuf,
    pub rel_path: PathBuf,
    pub title: String,
    pub text: String,
    pub collection: Option<String>,
    pub tags: Vec<String>,
    pub mtime_ms: u128,
    pub triggers: Vec<Trigger>,
    /// `@input` names that have no default and therefore cannot be filled by
    /// the scheduler.
    pub required_inputs: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct Vault {
    pub root: PathBuf,
    notes: Vec<NoteRecord>,
}

impl Vault {
    /// Load every Markdown note under `root`.
    ///
    /// Hidden directories/files (those starting with `.`, including `.state/`
    /// and `.notee`), `node_modules/` and `target/` are skipped. Files that
    /// are not valid UTF-8 or fail to parse are skipped during indexing.
    pub fn load(root: &Path) -> Result<Self, NoteeError> {
        let root_abs = fs::canonicalize(root).map_err(|source| NoteeError::Io {
            path: root.display().to_string(),
            source,
        })?;
        let mut notes = Vec::new();
        walk(&root_abs, &root_abs, &mut notes)?;
        notes.sort_by(|a, b| a.rel_path.cmp(&b.rel_path));
        Ok(Self {
            root: root_abs,
            notes,
        })
    }

    pub fn notes(&self) -> &[NoteRecord] {
        &self.notes
    }

    /// Apply a `@query` filter. Conditions are ANDed across fields; multiple
    /// values inside one field are ORed.
    pub fn query(&self, filter: &QueryFilter, exclude: Option<&Path>) -> Vec<QueryResultNote> {
        let exclude_abs =
            exclude.map(|path| fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf()));
        let mut matched: Vec<&NoteRecord> = self
            .notes
            .iter()
            .filter(|note| {
                if let Some(exclude) = &exclude_abs {
                    if note.abs_path == *exclude {
                        return false;
                    }
                }
                if !filter.collections.is_empty() {
                    let collection_matches = note
                        .collection
                        .as_ref()
                        .map(|collection| {
                            filter.collections.iter().any(|wanted| wanted == collection)
                        })
                        .unwrap_or(false);
                    if !collection_matches {
                        return false;
                    }
                }
                if !filter.tags.is_empty() {
                    let tag_matches = filter
                        .tags
                        .iter()
                        .any(|wanted| note.tags.iter().any(|tag| tag == wanted));
                    if !tag_matches {
                        return false;
                    }
                }
                true
            })
            .collect();

        matched.sort_by(|a, b| compare_notes(a, b, filter.sort));

        matched
            .into_iter()
            .map(|note| QueryResultNote {
                title: note.title.clone(),
                text: note.text.clone(),
                collection: note.collection.clone(),
                tags: note.tags.clone(),
                path: note.abs_path.to_string_lossy().into_owned(),
            })
            .collect()
    }
}

fn compare_notes(a: &NoteRecord, b: &NoteRecord, sort: SortOrder) -> Ordering {
    let primary = match sort {
        SortOrder::MtimeDesc => b.mtime_ms.cmp(&a.mtime_ms),
        SortOrder::MtimeAsc => a.mtime_ms.cmp(&b.mtime_ms),
        SortOrder::TitleAsc => a.title.to_lowercase().cmp(&b.title.to_lowercase()),
        SortOrder::TitleDesc => b.title.to_lowercase().cmp(&a.title.to_lowercase()),
        SortOrder::PathAsc => a.rel_path.cmp(&b.rel_path),
        SortOrder::PathDesc => b.rel_path.cmp(&a.rel_path),
    };
    primary.then_with(|| a.rel_path.cmp(&b.rel_path))
}

fn walk(root: &Path, dir: &Path, out: &mut Vec<NoteRecord>) -> Result<(), NoteeError> {
    let entries = fs::read_dir(dir).map_err(|source| NoteeError::Io {
        path: dir.display().to_string(),
        source,
    })?;
    for entry in entries {
        let entry = entry.map_err(|source| NoteeError::Io {
            path: dir.display().to_string(),
            source,
        })?;
        let path = entry.path();
        let file_type = entry.file_type().map_err(|source| NoteeError::Io {
            path: path.display().to_string(),
            source,
        })?;
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.starts_with('.') {
            continue;
        }
        if file_type.is_dir() {
            if name == "node_modules" || name == "target" {
                continue;
            }
            walk(root, &path, out)?;
            continue;
        }
        if !file_type.is_file() {
            continue;
        }
        let is_markdown = path
            .extension()
            .and_then(|extension| extension.to_str())
            .map(|extension| extension.eq_ignore_ascii_case("md"))
            .unwrap_or(false);
        if !is_markdown {
            continue;
        }
        let Ok(text) = fs::read_to_string(&path) else {
            continue;
        };
        let Ok(doc) = parse_note(&text) else {
            continue;
        };
        let mtime_ms = entry
            .metadata()
            .ok()
            .and_then(|metadata| metadata.modified().ok())
            .and_then(|modified| modified.duration_since(UNIX_EPOCH).ok())
            .map(|duration| duration.as_millis())
            .unwrap_or(0);
        let title = doc
            .title
            .clone()
            .filter(|title| !title.is_empty())
            .unwrap_or_else(|| {
                path.file_stem()
                    .map(|stem| stem.to_string_lossy().into_owned())
                    .unwrap_or_default()
            });
        let rel_path = path
            .strip_prefix(root)
            .map(Path::to_path_buf)
            .unwrap_or_else(|_| path.clone());
        let triggers = doc.triggers.clone();
        let required_inputs = doc
            .inputs
            .iter()
            .filter(|input| input.default.is_none())
            .map(|input| input.name.clone())
            .collect();
        out.push(NoteRecord {
            abs_path: path,
            rel_path,
            title,
            text,
            collection: doc.property.collection.clone(),
            tags: doc.property.tags.clone(),
            mtime_ms,
            triggers,
            required_inputs,
        });
    }
    Ok(())
}
