use std::cmp::Ordering;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use serde::{Deserialize, Serialize};

use crate::ast::{QueryFilter, SortOrder, Trigger};
use crate::error::NoteeError;
use crate::parser::{note_title, parse_note, parse_note_lenient};

/// Derived, disposable cache of parsed Markdown metadata and text. Markdown is
/// still the single source of truth; every entry is validated against the
/// file's size and mtime before reuse.
pub const INDEX_CACHE_FILE: &str = "vault-index.json";
const INDEX_CACHE_VERSION: u32 = 1;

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
    by_stem: HashMap<String, Vec<usize>>,
    by_title: HashMap<String, Vec<usize>>,
    by_path: HashMap<PathBuf, usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
struct FileStamp {
    size: u64,
    mtime_ns: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
struct CachedNote {
    rel_path: String,
    size: u64,
    mtime_ns: u64,
    title: String,
    text: String,
    collection: Option<String>,
    tags: Vec<String>,
    triggers: Vec<Trigger>,
    required_inputs: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
struct IndexCache {
    version: u32,
    notes: Vec<CachedNote>,
}

struct MarkdownFile {
    abs_path: PathBuf,
    rel_path: PathBuf,
}

impl Vault {
    /// Load every Markdown note under `root`.
    ///
    /// Hidden directories/files (those starting with `.`, including `.state/`
    /// and `.notee`), `node_modules/` and `target/` are skipped. Files that
    /// are not valid UTF-8 or fail to parse are skipped during indexing.
    ///
    /// Unchanged files are served from `.state/vault-index.json` (validated by
    /// size + mtime); deleting that file or corrupting it only forces a
    /// re-parse. Cache write failures are ignored so read-only vaults still
    /// work.
    pub fn load(root: &Path) -> Result<Self, NoteeError> {
        let root_abs = fs::canonicalize(root).map_err(|source| NoteeError::Io {
            path: root.display().to_string(),
            source,
        })?;
        let mut files = Vec::new();
        collect_markdown_files(&root_abs, &root_abs, &mut files)?;
        files.sort_by(|a, b| a.rel_path.cmp(&b.rel_path));

        let old_cache = load_index_cache(&root_abs);
        let mut cache_dirty = old_cache.is_none();
        let mut cached: HashMap<String, CachedNote> = old_cache
            .unwrap_or(IndexCache {
                version: INDEX_CACHE_VERSION,
                notes: Vec::new(),
            })
            .notes
            .into_iter()
            .map(|entry| (entry.rel_path.clone(), entry))
            .collect();

        let mut notes = Vec::with_capacity(files.len());
        let mut new_entries = Vec::with_capacity(files.len());
        for file in files {
            let stamp = file_stamp(&file.abs_path);
            let cache_key = file.rel_path.to_str().map(str::to_owned);
            if let (Some(key), Some(stamp)) = (cache_key.as_deref(), stamp.as_ref()) {
                if let Some(entry) = cached.remove(key) {
                    if entry.size == stamp.size && entry.mtime_ns == stamp.mtime_ns {
                        let record = NoteRecord {
                            abs_path: file.abs_path,
                            rel_path: file.rel_path,
                            title: entry.title.clone(),
                            text: entry.text.clone(),
                            collection: entry.collection.clone(),
                            tags: entry.tags.clone(),
                            mtime_ms: u128::from(stamp.mtime_ns / 1_000_000),
                            triggers: entry.triggers.clone(),
                            required_inputs: entry.required_inputs.clone(),
                        };
                        new_entries.push(CachedNote {
                            rel_path: key.to_owned(),
                            size: stamp.size,
                            mtime_ns: stamp.mtime_ns,
                            title: entry.title,
                            text: entry.text,
                            collection: entry.collection,
                            tags: entry.tags,
                            triggers: entry.triggers,
                            required_inputs: entry.required_inputs,
                        });
                        notes.push(record);
                        continue;
                    }
                }
            }

            cache_dirty = true;
            let Ok(text) = fs::read_to_string(&file.abs_path) else {
                continue;
            };
            let Ok(doc) = parse_note(&text) else {
                continue;
            };
            let title = note_title(&doc, &file.abs_path);
            let required_inputs = doc
                .inputs
                .iter()
                .filter(|input| input.default.is_none())
                .map(|input| input.name.clone())
                .collect::<Vec<_>>();
            let record = NoteRecord {
                abs_path: file.abs_path,
                rel_path: file.rel_path,
                title,
                text,
                collection: doc.property.collection,
                tags: doc.property.tags,
                mtime_ms: stamp
                    .as_ref()
                    .map(|stamp| u128::from(stamp.mtime_ns / 1_000_000))
                    .unwrap_or(0),
                triggers: doc.triggers,
                required_inputs,
            };
            if let (Some(key), Some(stamp)) = (cache_key, stamp) {
                new_entries.push(CachedNote {
                    rel_path: key,
                    size: stamp.size,
                    mtime_ns: stamp.mtime_ns,
                    title: record.title.clone(),
                    text: record.text.clone(),
                    collection: record.collection.clone(),
                    tags: record.tags.clone(),
                    triggers: record.triggers.clone(),
                    required_inputs: record.required_inputs.clone(),
                });
            }
            notes.push(record);
        }
        if !cached.is_empty() {
            cache_dirty = true;
        }
        if cache_dirty {
            let cache = IndexCache {
                version: INDEX_CACHE_VERSION,
                notes: new_entries,
            };
            // The cache is an optimization only; never fail a vault load over it.
            let _ = save_index_cache(&root_abs, &cache);
        }
        Ok(Self::from_notes(root_abs, notes))
    }

    fn from_notes(root: PathBuf, notes: Vec<NoteRecord>) -> Self {
        let mut by_stem: HashMap<String, Vec<usize>> = HashMap::new();
        let mut by_title: HashMap<String, Vec<usize>> = HashMap::new();
        let mut by_path = HashMap::new();
        for (idx, note) in notes.iter().enumerate() {
            let stem = note
                .abs_path
                .file_stem()
                .map(|stem| stem.to_string_lossy().to_lowercase())
                .unwrap_or_default();
            by_stem.entry(stem).or_default().push(idx);
            by_title
                .entry(note.title.to_lowercase())
                .or_default()
                .push(idx);
            by_path.insert(note.abs_path.clone(), idx);
        }
        Self {
            root,
            notes,
            by_stem,
            by_title,
            by_path,
        }
    }

    /// Replace (or add) one note from editor text without touching the on-disk
    /// cache. Used for live nvim buffers that contain unsaved changes.
    pub(crate) fn with_overlay(&self, abs_path: &Path, text: &str) -> Self {
        let doc = parse_note_lenient(text);
        let required_inputs = doc
            .inputs
            .iter()
            .filter(|input| input.default.is_none())
            .map(|input| input.name.clone())
            .collect::<Vec<_>>();
        let rel_path = abs_path
            .strip_prefix(&self.root)
            .map(Path::to_path_buf)
            .unwrap_or_else(|_| abs_path.to_path_buf());
        let record = NoteRecord {
            abs_path: abs_path.to_path_buf(),
            rel_path,
            title: note_title(&doc, abs_path),
            text: text.to_string(),
            collection: doc.property.collection,
            tags: doc.property.tags,
            mtime_ms: self.note(abs_path).map(|note| note.mtime_ms).unwrap_or(0),
            triggers: doc.triggers,
            required_inputs,
        };
        let mut notes = self.notes.clone();
        if let Some(existing) = notes.iter_mut().find(|note| note.abs_path == abs_path) {
            *existing = record;
        } else {
            notes.push(record);
            notes.sort_by(|a, b| a.rel_path.cmp(&b.rel_path));
        }
        Self::from_notes(self.root.clone(), notes)
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn notes(&self) -> &[NoteRecord] {
        &self.notes
    }

    pub fn note(&self, abs_path: &Path) -> Option<&NoteRecord> {
        self.by_path.get(abs_path).map(|&idx| &self.notes[idx])
    }

    pub(crate) fn stem_matches(&self, target: &str) -> Vec<&Path> {
        self.by_stem
            .get(target)
            .map(|indices| {
                indices
                    .iter()
                    .map(|&idx| self.notes[idx].abs_path.as_path())
                    .collect()
            })
            .unwrap_or_default()
    }

    pub(crate) fn title_matches(&self, target: &str) -> Vec<&Path> {
        self.by_title
            .get(target)
            .map(|indices| {
                indices
                    .iter()
                    .map(|&idx| self.notes[idx].abs_path.as_path())
                    .collect()
            })
            .unwrap_or_default()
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

fn index_cache_path(root: &Path) -> PathBuf {
    root.join(".state").join(INDEX_CACHE_FILE)
}

fn load_index_cache(root: &Path) -> Option<IndexCache> {
    let bytes = fs::read(index_cache_path(root)).ok()?;
    let cache: IndexCache = serde_json::from_slice(&bytes).ok()?;
    (cache.version == INDEX_CACHE_VERSION).then_some(cache)
}

fn save_index_cache(root: &Path, cache: &IndexCache) -> Result<(), NoteeError> {
    let path = index_cache_path(root);
    let mut bytes = serde_json::to_vec(cache).map_err(|error| {
        NoteeError::Invalid(format!("failed to serialize vault index cache: {error}"))
    })?;
    bytes.push(b'\n');
    crate::exec::atomic_write(&path, &bytes).map_err(|source| NoteeError::Io {
        path: path.display().to_string(),
        source,
    })
}

fn file_stamp(path: &Path) -> Option<FileStamp> {
    let metadata = fs::metadata(path).ok()?;
    let mtime_ns = metadata
        .modified()
        .ok()
        .and_then(|modified| modified.duration_since(UNIX_EPOCH).ok())
        .map(|duration| u64::try_from(duration.as_nanos()).unwrap_or(u64::MAX))
        .unwrap_or(0);
    Some(FileStamp {
        size: metadata.len(),
        mtime_ns,
    })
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

fn collect_markdown_files(
    root: &Path,
    dir: &Path,
    out: &mut Vec<MarkdownFile>,
) -> Result<(), NoteeError> {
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
            collect_markdown_files(root, &path, out)?;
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
        let rel_path = path
            .strip_prefix(root)
            .map(Path::to_path_buf)
            .unwrap_or_else(|_| path.clone());
        out.push(MarkdownFile {
            abs_path: path,
            rel_path,
        });
    }
    Ok(())
}
