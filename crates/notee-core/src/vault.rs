use std::cmp::Ordering;
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::io::{BufWriter, Write};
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

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NoteRecord {
    // Derived from the current vault root and file stamp on cache hits.
    #[serde(skip)]
    pub abs_path: PathBuf,
    pub rel_path: PathBuf,
    pub title: String,
    pub text: String,
    pub collection: Option<String>,
    pub tags: Vec<String>,
    pub properties: BTreeMap<String, String>,
    #[serde(skip)]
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

// Read owned records and serialize borrowed ones with the same v3 layout.
#[derive(Serialize, Deserialize)]
struct CachedNote<N> {
    #[serde(flatten)]
    stamp: FileStamp,
    #[serde(flatten)]
    note: N,
}

#[derive(Serialize, Deserialize)]
struct IndexCache<N = NoteRecord> {
    version: u32,
    notes: Vec<CachedNote<N>>,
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

impl From<&NoteRecord> for QueryResultNote {
    fn from(note: &NoteRecord) -> Self {
        QueryResultNote {
            title: note.title.clone(),
            text: note.text.clone(),
            collection: note.collection.clone(),
            tags: note.tags.clone(),
            properties: note.properties.clone(),
            path: note.abs_path.to_string_lossy().into_owned(),
        }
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
        let mut dirty = old.is_none();
        let mut cache: HashMap<_, _> = old
            .into_iter()
            .flat_map(|cache| cache.notes)
            .map(|entry| (entry.note.rel_path.clone(), entry))
            .collect();
        let mut notes = Vec::with_capacity(files.len());
        let mut stamps = Vec::new();
        let mut warnings = Vec::new();

        for file in files {
            let stamp = file_stamp(&file.abs_path);
            let mtime_ms = stamp
                .as_ref()
                .map_or(0, |stamp| u128::from(stamp.mtime_ns / 1_000_000));
            if let Some(entry) = cache.remove(&file.rel_path) {
                if Some(&entry.stamp) == stamp.as_ref() {
                    let mut note = entry.note;
                    note.abs_path = file.abs_path;
                    note.mtime_ms = mtime_ms;
                    stamps.push((notes.len(), entry.stamp));
                    notes.push(note);
                    continue;
                }
                // Even a failed parse must evict the obsolete record.
                dirty = true;
            }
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
            if use_cache && file.rel_path.to_str().is_some() {
                if let Some(stamp) = stamp {
                    stamps.push((notes.len(), stamp));
                }
            }
            dirty = true;
            notes.push(record_from_doc(
                file.abs_path,
                file.rel_path,
                text,
                doc,
                mtime_ms,
            ));
        }
        if use_cache && (dirty || !cache.is_empty()) {
            drop(cache);
            let fresh = IndexCache {
                version: INDEX_CACHE_VERSION,
                notes: stamps
                    .into_iter()
                    .map(|(index, stamp)| CachedNote {
                        stamp,
                        note: &notes[index],
                    })
                    .collect(),
            };
            let _ = save_index_cache(&root_abs, &fresh);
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

    /// Apply editor buffers in memory, rebuilding the lookup maps just once.
    pub(crate) fn with_overlays(mut self, overlays: Vec<(PathBuf, &str)>) -> Self {
        if overlays.is_empty() {
            return self;
        }
        let original_len = self.notes.len();
        for (path, text) in overlays {
            let rel_path = path
                .strip_prefix(&self.root)
                .expect("resolved overlay path")
                .to_owned();
            let index = self.by_path.get(&path).copied();
            let mtime = index.map_or(0, |i| self.notes[i].mtime_ms);
            let record = record_from_doc(
                path,
                rel_path,
                text.to_owned(),
                parse_note_lenient(text),
                mtime,
            );
            if let Some(i) = index {
                self.notes[i] = record;
            } else {
                self.by_path
                    .insert(record.abs_path.clone(), self.notes.len());
                self.notes.push(record);
            }
        }
        if self.notes.len() != original_len {
            self.notes.sort_by(|a, b| a.rel_path.cmp(&b.rel_path));
        }
        Self::from_notes_with_warnings(self.root, self.notes, self.warnings, self.property_orders)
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
        matched.into_iter().map(QueryResultNote::from).collect()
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

fn save_index_cache(root: &Path, cache: &IndexCache<&NoteRecord>) -> std::io::Result<()> {
    crate::exec::atomic_write_with(&index_cache_path(root), |file| {
        let mut writer = BufWriter::new(file);
        serde_json::to_writer(&mut writer, cache)?;
        writer.write_all(b"\n")?;
        writer.flush()
    })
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
