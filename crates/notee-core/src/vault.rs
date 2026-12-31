use std::cmp::Ordering;
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use serde::{Deserialize, Serialize};

use crate::ast::{Document, PropertyCondition, PropertyOp, QueryFilter, SortOrder, Trigger};
use crate::error::NoteeError;
use crate::language::{diagnostics, localized, Language};
use crate::parser::{note_title, parse_note_in, parse_note_lenient};
use crate::properties::{compare_property_values, load_property_config, PropertyOrders};

/// Derived, disposable cache of parsed Markdown metadata and text. Markdown is
/// still the single source of truth; every entry is validated against size,
/// mtime and (on Unix) ctime before reuse.
pub const INDEX_CACHE_FILE: &str = "vault-index.json";
const INDEX_CACHE_VERSION: u32 = 3;

/// The value injected into Python for each note matched by `@query`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct QueryResultNote {
    pub title: String,
    pub text: String,
    pub collection: Option<String>,
    pub tags: Vec<String>,
    pub properties: BTreeMap<String, String>,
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
    pub properties: BTreeMap<String, String>,
    pub mtime_ms: u128,
    pub triggers: Vec<Trigger>,
    pub required_inputs: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct Vault {
    pub root: PathBuf,
    notes: Vec<NoteRecord>,
    warnings: Vec<String>,
    property_orders: PropertyOrders,
    by_stem: HashMap<String, Vec<usize>>,
    by_title: HashMap<String, Vec<usize>>,
    by_path: HashMap<PathBuf, usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
struct FileStamp {
    size: u64,
    mtime_ns: u64,
    /// On Unix this changes on content writes and `utimes`, catching edits
    /// that keep the size and restore the mtime (rsync -t, backups, coarse
    /// mtime filesystems).
    ctime_ns: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
struct CachedNote {
    rel_path: String,
    size: u64,
    mtime_ns: u64,
    ctime_ns: u64,
    title: String,
    text: String,
    collection: Option<String>,
    tags: Vec<String>,
    properties: BTreeMap<String, String>,
    triggers: Vec<Trigger>,
    required_inputs: Vec<String>,
}

impl CachedNote {
    fn record(&self, abs_path: PathBuf) -> NoteRecord {
        NoteRecord {
            abs_path,
            rel_path: PathBuf::from(&self.rel_path),
            title: self.title.clone(),
            text: self.text.clone(),
            collection: self.collection.clone(),
            tags: self.tags.clone(),
            properties: self.properties.clone(),
            mtime_ms: u128::from(self.mtime_ns / 1_000_000),
            triggers: self.triggers.clone(),
            required_inputs: self.required_inputs.clone(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct IndexCache {
    version: u32,
    notes: Vec<CachedNote>,
}

fn record_from_doc(
    abs_path: PathBuf,
    rel_path: PathBuf,
    text: String,
    doc: Document,
    mtime_ms: u128,
) -> NoteRecord {
    let title = note_title(&doc, &abs_path);
    let required_inputs = doc
        .inputs
        .iter()
        .filter(|input| input.default.is_none())
        .map(|input| input.name.clone())
        .collect();
    NoteRecord {
        abs_path,
        rel_path,
        title,
        text,
        collection: doc.property.collection,
        tags: doc.property.tags,
        properties: doc.property.properties,
        mtime_ms,
        triggers: doc.triggers,
        required_inputs,
    }
}

impl Vault {
    /// Load every Markdown note under `root`, skipping hidden paths,
    /// `node_modules/` and `target/`. Unchanged files come from
    /// `.state/vault-index.json` (validated by size + mtime + ctime); the cache
    /// is disposable and write failures are ignored.
    pub fn load(root: &Path) -> Result<Self, NoteeError> {
        Self::load_inner(root, true)
    }

    /// Scan Markdown directly, ignoring the cache and never writing it.
    pub fn load_read_only(root: &Path) -> Result<Self, NoteeError> {
        Self::load_inner(root, false)
    }

    /// Missing caches are normal. Existing caches must decode at the current version.
    pub fn check_cache(root: &Path) -> Result<bool, String> {
        let path = index_cache_path(root);
        match fs::symlink_metadata(&path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
            Err(e) => return Err(e.to_string()),
            Ok(meta) if !meta.is_file() => {
                return Err(localized!(
                    diagnostics(Language::Chinese),
                    "不是普通文件",
                    "not a regular file"
                ))
            }
            _ => {}
        }
        let bytes = fs::read(path).map_err(|e| e.to_string())?;
        let cache: IndexCache = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
        if cache.version != INDEX_CACHE_VERSION {
            return Err(localized!(
                diagnostics(Language::Chinese),
                "版本 {}，预期 {INDEX_CACHE_VERSION}",
                "version {}, expected {INDEX_CACHE_VERSION}",
                cache.version
            ));
        }
        Ok(true)
    }

    fn load_inner(root: &Path, use_cache: bool) -> Result<Self, NoteeError> {
        let root_abs = fs::canonicalize(root)
            .map_err(|source| NoteeError::io(root.display().to_string(), source))?;
        let property_config = load_property_config(&root_abs)?;
        let mut files = Vec::new();
        collect_markdown_files(&root_abs, &root_abs, &mut files)?;
        files.sort_by(|a, b| a.rel_path.cmp(&b.rel_path));

        let old = if use_cache {
            load_index_cache(&root_abs)
        } else {
            None
        };
        let mut cache: HashMap<String, CachedNote> = old
            .as_ref()
            .map(|cache| {
                cache
                    .notes
                    .iter()
                    .cloned()
                    .map(|entry| (entry.rel_path.clone(), entry))
                    .collect()
            })
            .unwrap_or_default();
        let mut dirty = old.is_none();
        let mut notes = Vec::with_capacity(files.len());
        let mut fresh = Vec::new();
        let mut warnings = Vec::new();

        for file in files {
            let stamp = file_stamp(&file.abs_path);
            let key = file.rel_path.to_str().map(str::to_owned);
            let cached = match (&key, &stamp) {
                (Some(key), Some(stamp)) => cache.remove(key).filter(|entry| {
                    entry.size == stamp.size
                        && entry.mtime_ns == stamp.mtime_ns
                        && entry.ctime_ns == stamp.ctime_ns
                }),
                _ => None,
            };
            if let Some(entry) = cached {
                notes.push(entry.record(file.abs_path));
                fresh.push(entry);
                continue;
            }
            dirty = true;
            let text = match fs::read_to_string(&file.abs_path) {
                Ok(text) => text,
                Err(source) => {
                    warnings.push(localized!(
                        diagnostics(Language::Chinese),
                        "读取失败，已跳过 {}（{source}）",
                        "Could not read {}, skipped ({source})",
                        file.rel_path.display()
                    ));
                    continue;
                }
            };
            let doc = match parse_note_in(&text, diagnostics(Language::English)) {
                Ok(doc) => doc,
                Err(error) => {
                    warnings.push(localized!(
                        diagnostics(Language::Chinese),
                        "解析失败，已跳过 {}（第 {} 行：{}）",
                        "Could not parse {}, skipped (line {}: {})",
                        file.rel_path.display(),
                        error.line,
                        error.message
                    ));
                    continue;
                }
            };
            let mtime = stamp
                .as_ref()
                .map_or(0, |stamp| u128::from(stamp.mtime_ns / 1_000_000));
            let record = record_from_doc(file.abs_path.clone(), file.rel_path, text, doc, mtime);
            if let (true, Some(key), Some(stamp)) = (use_cache, key, stamp) {
                fresh.push(CachedNote {
                    rel_path: key,
                    size: stamp.size,
                    mtime_ns: stamp.mtime_ns,
                    ctime_ns: stamp.ctime_ns,
                    title: record.title.clone(),
                    text: record.text.clone(),
                    collection: record.collection.clone(),
                    tags: record.tags.clone(),
                    properties: record.properties.clone(),
                    triggers: record.triggers.clone(),
                    required_inputs: record.required_inputs.clone(),
                });
            }
            notes.push(record);
        }
        if !cache.is_empty() {
            dirty = true;
        }
        if use_cache && dirty {
            let cache = IndexCache {
                version: INDEX_CACHE_VERSION,
                notes: fresh,
            };
            let _ = save_index_cache(&root_abs, &cache);
        }
        Ok(Self::from_notes_with_warnings(
            root_abs,
            notes,
            warnings,
            property_config.orders,
        ))
    }

    fn from_notes_with_warnings(
        root: PathBuf,
        notes: Vec<NoteRecord>,
        warnings: Vec<String>,
        property_orders: PropertyOrders,
    ) -> Self {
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
            warnings,
            property_orders,
            by_stem,
            by_title,
            by_path,
        }
    }

    /// Replace (or add) one note from editor text without touching the on-disk
    /// cache. Used for live nvim buffers that contain unsaved changes.
    pub(crate) fn with_overlay(&self, abs_path: &Path, text: &str) -> Self {
        let doc = parse_note_lenient(text);
        let rel_path = abs_path
            .strip_prefix(&self.root)
            .map(Path::to_path_buf)
            .unwrap_or_else(|_| abs_path.to_path_buf());
        let mut notes = self.notes.clone();
        let mtime = self.note(abs_path).map_or(0, |note| note.mtime_ms);
        let record = record_from_doc(
            abs_path.to_path_buf(),
            rel_path,
            text.to_string(),
            doc,
            mtime,
        );
        match notes.iter_mut().find(|note| note.abs_path == abs_path) {
            Some(existing) => *existing = record,
            None => {
                notes.push(record);
                notes.sort_by(|a, b| a.rel_path.cmp(&b.rel_path));
            }
        }
        Self::from_notes_with_warnings(
            self.root.clone(),
            notes,
            self.warnings.clone(),
            self.property_orders.clone(),
        )
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn notes(&self) -> &[NoteRecord] {
        &self.notes
    }

    /// Files that could not be read or parsed during [`Vault::load`] (for
    /// example notes still using a removed directive). Callers should show
    /// these instead of silently dropping the notes.
    pub fn warnings(&self) -> &[String] {
        &self.warnings
    }

    pub fn note(&self, abs_path: &Path) -> Option<&NoteRecord> {
        self.by_path.get(abs_path).map(|&idx| &self.notes[idx])
    }

    pub(crate) fn stem_matches(&self, target: &str) -> Vec<&Path> {
        self.match_paths(&self.by_stem, target)
    }

    pub(crate) fn title_matches(&self, target: &str) -> Vec<&Path> {
        self.match_paths(&self.by_title, target)
    }

    fn match_paths<'a>(&'a self, map: &HashMap<String, Vec<usize>>, target: &str) -> Vec<&'a Path> {
        map.get(target)
            .map(|indices| {
                indices
                    .iter()
                    .map(|&idx| self.notes[idx].abs_path.as_path())
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Apply a `@query` filter. Conditions are ANDed across fields; multiple
    /// values inside one field are ORed. Notes missing a queried custom
    /// property never match that property condition (including `!=`).
    pub fn query(&self, filter: &QueryFilter, exclude: Option<&Path>) -> Vec<QueryResultNote> {
        let exclude =
            exclude.map(|path| fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf()));
        let mut matched: Vec<&NoteRecord> = self
            .notes
            .iter()
            .filter(|note| {
                exclude
                    .as_ref()
                    .is_none_or(|excluded| note.abs_path != *excluded)
                    && (filter.collections.is_empty()
                        || note
                            .collection
                            .as_ref()
                            .is_some_and(|c| filter.collections.contains(c)))
                    && (filter.tags.is_empty()
                        || filter.tags.iter().any(|tag| note.tags.contains(tag)))
                    && filter.properties.iter().all(|condition| {
                        note_matches_condition(note, condition, &self.property_orders)
                    })
            })
            .collect();
        matched.sort_by(|a, b| compare_notes(a, b, &filter.sort, &self.property_orders));
        matched
            .into_iter()
            .map(|note| QueryResultNote {
                title: note.title.clone(),
                text: note.text.clone(),
                collection: note.collection.clone(),
                tags: note.tags.clone(),
                properties: note.properties.clone(),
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
    let mut bytes = serde_json::to_vec(cache).map_err(|e| {
        NoteeError::Invalid(localized!(
            diagnostics(Language::English),
            "序列化笔记库索引失败：{e}",
            "failed to serialize vault index: {e}"
        ))
    })?;
    bytes.push(b'\n');
    crate::exec::atomic_write(&path, &bytes)
        .map_err(|source| NoteeError::io(path.display(), source))
}

fn file_stamp(path: &Path) -> Option<FileStamp> {
    let metadata = fs::metadata(path).ok()?;
    let mtime_ns = metadata
        .modified()
        .ok()
        .and_then(|modified| modified.duration_since(UNIX_EPOCH).ok())
        .and_then(|duration| u64::try_from(duration.as_nanos()).ok())
        .unwrap_or(0);
    #[cfg(unix)]
    let ctime_ns = {
        use std::os::unix::fs::MetadataExt;
        let secs = u128::try_from(metadata.ctime()).unwrap_or(0);
        let nsec = u128::try_from(metadata.ctime_nsec()).unwrap_or(0);
        u64::try_from(secs.saturating_mul(1_000_000_000).saturating_add(nsec)).unwrap_or(0)
    };
    #[cfg(not(unix))]
    let ctime_ns = 0;
    Some(FileStamp {
        size: metadata.len(),
        mtime_ns,
        ctime_ns,
    })
}

fn note_matches_condition(
    note: &NoteRecord,
    condition: &PropertyCondition,
    orders: &PropertyOrders,
) -> bool {
    let Some(actual) = note.properties.get(&condition.key) else {
        return false;
    };
    let order = orders.get(&condition.key).map(Vec::as_slice);
    condition.values.iter().any(|expected| match condition.op {
        PropertyOp::Eq => actual == expected,
        PropertyOp::Ne => actual != expected,
        PropertyOp::Gt => compare_property_values(actual, expected, order) == Ordering::Greater,
        PropertyOp::Ge => compare_property_values(actual, expected, order) != Ordering::Less,
        PropertyOp::Lt => compare_property_values(actual, expected, order) == Ordering::Less,
        PropertyOp::Le => compare_property_values(actual, expected, order) != Ordering::Greater,
    })
}

fn compare_notes(
    a: &NoteRecord,
    b: &NoteRecord,
    sort: &SortOrder,
    orders: &PropertyOrders,
) -> Ordering {
    let primary = match sort {
        SortOrder::MtimeDesc => b.mtime_ms.cmp(&a.mtime_ms),
        SortOrder::MtimeAsc => a.mtime_ms.cmp(&b.mtime_ms),
        SortOrder::TitleAsc => a.title.to_lowercase().cmp(&b.title.to_lowercase()),
        SortOrder::TitleDesc => b.title.to_lowercase().cmp(&a.title.to_lowercase()),
        SortOrder::PathAsc => a.rel_path.cmp(&b.rel_path),
        SortOrder::PathDesc => b.rel_path.cmp(&a.rel_path),
        SortOrder::PropertyAsc(key) | SortOrder::PropertyDesc(key) => {
            let desc = matches!(sort, SortOrder::PropertyDesc(_));
            let order = orders.get(key).map(Vec::as_slice);
            match (a.properties.get(key), b.properties.get(key)) {
                (Some(left), Some(right)) => {
                    let ordering = compare_property_values(left, right, order);
                    if desc {
                        ordering.reverse()
                    } else {
                        ordering
                    }
                }
                // Notes without the property always sort after notes that have
                // it, regardless of ascending/descending direction.
                (Some(_), None) => Ordering::Less,
                (None, Some(_)) => Ordering::Greater,
                (None, None) => Ordering::Equal,
            }
        }
    };
    primary.then_with(|| a.rel_path.cmp(&b.rel_path))
}

struct MarkdownFile {
    abs_path: PathBuf,
    rel_path: PathBuf,
}

fn collect_markdown_files(
    root: &Path,
    dir: &Path,
    out: &mut Vec<MarkdownFile>,
) -> Result<(), NoteeError> {
    let entries = fs::read_dir(dir).map_err(|source| NoteeError::io(dir.display(), source))?;
    for entry in entries {
        let entry = entry.map_err(|source| NoteeError::io(dir.display(), source))?;
        let file_type = entry
            .file_type()
            .map_err(|source| NoteeError::io(entry.path().display(), source))?;
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.starts_with('.') {
            continue;
        }
        let path = entry.path();
        if file_type.is_dir() {
            if name != "node_modules" && name != "target" {
                collect_markdown_files(root, &path, out)?;
            }
            continue;
        }
        let is_markdown = path
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("md"));
        if file_type.is_file() && is_markdown {
            let rel_path = path
                .strip_prefix(root)
                .map_or_else(|_| path.clone(), Path::to_path_buf);
            out.push(MarkdownFile {
                abs_path: path,
                rel_path,
            });
        }
    }
    Ok(())
}
