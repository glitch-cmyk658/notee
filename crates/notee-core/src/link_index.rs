//! Machine-readable vault link index used by editor integrations.
//!
//! Rust owns vault scanning, title/collection extraction, wikilink parsing,
//! scheme-A resolution, backlinks and statistics. Frontends consume this JSON
//! (see `notee links --json`) instead of reimplementing those rules in Lua.

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::error::NoteeError;
use crate::language::{diagnostics, localized, Language};
use crate::links::{headings, parse_links, ResolutionStatus};
use crate::vault::Vault;

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct LinkIndex {
    pub root: String,
    pub notes: Vec<IndexedNote>,
    pub lookup: LookupMaps,
    pub stats: LinkStats,
    /// Parse/read failures from loading the vault (skipped notes).
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct LookupMaps {
    /// Lowercase file stem -> note paths (in vault relative-path order).
    pub stems: BTreeMap<String, Vec<String>>,
    /// Lowercase note title -> note paths (in vault relative-path order).
    pub titles: BTreeMap<String, Vec<String>>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct IndexedNote {
    pub path: String,
    pub rel_path: String,
    pub stem: String,
    pub title: String,
    pub collection: Option<String>,
    /// Custom `@property` key/value pairs from the note.
    pub properties: BTreeMap<String, String>,
    /// Tags from `@property`; kept for editor completion only and not part of
    /// the pinned `links --json` contract.
    #[serde(skip)]
    pub tags: Vec<String>,
    pub headings: Vec<HeadingItem>,
    /// First two prose lines after the title (same text used by hover).
    pub preview: Vec<String>,
    pub links: Vec<IndexedLink>,
    pub backlinks: Vec<BacklinkItem>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct HeadingItem {
    /// 1-based line number.
    pub line: usize,
    pub text: String,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct IndexedLink {
    /// 1-based line number.
    pub line: usize,
    /// 0-based byte offset of the opening `[[`.
    pub start_col: usize,
    /// 0-based byte offset just past the closing `]]`.
    pub end_col: usize,
    pub raw: String,
    pub target: String,
    pub anchor: Option<String>,
    pub display: Option<String>,
    pub label: String,
    pub status: ResolutionStatus,
    /// Canonical target note path when resolved (also the source note for a
    /// local heading link).
    pub target_path: Option<String>,
    /// Candidate note paths when `status` is `ambiguous`.
    pub matches: Vec<String>,
    pub heading: Option<String>,
    pub heading_line: Option<usize>,
    pub heading_missing: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct BacklinkItem {
    pub source: String,
    /// 1-based line number in the source note.
    pub line: usize,
    pub text: String,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct LinkStats {
    pub root: String,
    pub notes: usize,
    pub links: usize,
    pub resolved: usize,
    pub broken: usize,
    pub ambiguous: usize,
    pub missing_heading: usize,
    pub orphans: usize,
    pub collections: Vec<CollectionStats>,
    pub broken_links: Vec<BrokenLink>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq, Default)]
pub struct CollectionStats {
    /// Empty string means "未收纳" (no `@property collection`).
    pub name: String,
    pub notes: usize,
    pub links: usize,
    pub broken: usize,
    pub ambiguous: usize,
    pub missing_heading: usize,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct BrokenLink {
    pub source: String,
    pub line: usize,
    pub label: String,
    pub target: String,
    pub anchor: Option<String>,
}

impl LinkIndex {
    pub fn build(root: &Path) -> Result<Self, NoteeError> {
        let vault = Vault::load(root)?;
        Ok(Self::from_vault(&vault))
    }

    /// Build the index with one note's text overridden by the editor buffer
    /// (unsaved changes). The override is in-memory only and never touches the
    /// on-disk vault cache.
    pub fn build_with_overlay(root: &Path, note: &Path, text: &str) -> Result<Self, NoteeError> {
        Self::build_with_buffers(root, [(note, text)])
    }

    /// Build the index with several notes' text overridden by editor buffers
    /// (unsaved changes). Used by the language server, which can have multiple
    /// notes with unsaved edits at once.
    pub fn build_with_overlays(
        root: &Path,
        notes: &[(PathBuf, String)],
    ) -> Result<Self, NoteeError> {
        Self::build_with_buffers(
            root,
            notes
                .iter()
                .map(|(path, text)| (path.as_path(), text.as_str())),
        )
    }

    /// Borrow open editor buffers while building a single in-memory index.
    pub fn build_with_buffers<'a>(
        root: &Path,
        buffers: impl IntoIterator<Item = (&'a Path, &'a str)>,
    ) -> Result<Self, NoteeError> {
        let vault = Vault::load(root)?;
        let overlays = buffers
            .into_iter()
            .map(|(note, text)| Ok((resolve_overlay_path(vault.root(), note)?, text)))
            .collect::<Result<Vec<_>, NoteeError>>()?;
        Ok(Self::from_vault(&vault.with_overlays(overlays)))
    }

    pub fn from_vault(vault: &Vault) -> Self {
        let root = vault.root().to_path_buf();
        let note_indices: HashMap<PathBuf, usize> = vault
            .notes()
            .iter()
            .enumerate()
            .map(|(idx, note)| (note.abs_path.clone(), idx))
            .collect();

        let mut lookup_stems: BTreeMap<String, Vec<String>> = BTreeMap::new();
        let mut lookup_titles: BTreeMap<String, Vec<String>> = BTreeMap::new();
        let mut notes = Vec::with_capacity(vault.notes().len());
        let mut stats = LinkStats {
            root: root.display().to_string(),
            notes: vault.notes().len(),
            links: 0,
            resolved: 0,
            broken: 0,
            ambiguous: 0,
            missing_heading: 0,
            orphans: 0,
            collections: Vec::new(),
            broken_links: Vec::new(),
        };
        let mut collections: BTreeMap<String, CollectionStats> = BTreeMap::new();
        let mut backlinks_by_target: Vec<Vec<BacklinkItem>> = vec![Vec::new(); vault.notes().len()];
        let mut inbound: HashMap<PathBuf, usize> = HashMap::new();
        let mut indexed_links_per_note: Vec<Vec<IndexedLink>> =
            Vec::with_capacity(vault.notes().len());

        for note in vault.notes() {
            let path_string = note.abs_path.display().to_string();
            let stem = note
                .abs_path
                .file_stem()
                .map(|stem| stem.to_string_lossy().into_owned())
                .unwrap_or_default();
            lookup_stems
                .entry(stem.to_lowercase())
                .or_default()
                .push(path_string.clone());
            lookup_titles
                .entry(note.title.to_lowercase())
                .or_default()
                .push(path_string.clone());

            let collection_name = note.collection.clone().unwrap_or_default();
            let cstats = collections
                .entry(collection_name.clone())
                .or_insert_with(|| CollectionStats {
                    name: collection_name,
                    ..CollectionStats::default()
                });
            cstats.notes += 1;

            let mut indexed_links = Vec::new();
            for occurrence in parse_links(&note.text) {
                let resolution = vault.resolve_link(&note.abs_path, &occurrence.link);
                let local_missing_heading = resolution.status == ResolutionStatus::Broken
                    && resolution.heading_missing
                    && occurrence.link.target.is_empty();
                let target_path = resolution
                    .target
                    .clone()
                    .or_else(|| local_missing_heading.then(|| note.abs_path.clone()));
                let status = resolution.status;

                stats.links += 1;
                cstats.links += 1;
                match status {
                    ResolutionStatus::Ok => {
                        stats.resolved += 1;
                        if resolution.heading_missing {
                            stats.missing_heading += 1;
                            cstats.missing_heading += 1;
                        }
                        if let Some(target) = &target_path {
                            if target != &note.abs_path {
                                *inbound.entry(target.clone()).or_insert(0) += 1;
                                if let Some(&target_idx) = note_indices.get(target) {
                                    backlinks_by_target[target_idx].push(BacklinkItem {
                                        source: path_string.clone(),
                                        line: occurrence.line + 1,
                                        text: note
                                            .text
                                            .lines()
                                            .nth(occurrence.line)
                                            .unwrap_or_default()
                                            .trim()
                                            .to_string(),
                                    });
                                }
                            }
                        }
                    }
                    ResolutionStatus::Ambiguous => {
                        stats.ambiguous += 1;
                        cstats.ambiguous += 1;
                    }
                    ResolutionStatus::Broken => {
                        stats.broken += 1;
                        cstats.broken += 1;
                        if resolution.heading_missing {
                            stats.missing_heading += 1;
                            cstats.missing_heading += 1;
                        }
                        stats.broken_links.push(BrokenLink {
                            source: path_string.clone(),
                            line: occurrence.line + 1,
                            label: occurrence.link.label(),
                            target: occurrence.link.target.clone(),
                            anchor: occurrence.link.anchor.clone(),
                        });
                    }
                }

                indexed_links.push(IndexedLink {
                    line: occurrence.line + 1,
                    start_col: occurrence.start,
                    end_col: occurrence.end,
                    raw: occurrence.link.raw.clone(),
                    target: occurrence.link.target.clone(),
                    anchor: occurrence.link.anchor.clone(),
                    display: occurrence.link.display.clone(),
                    label: occurrence.link.label(),
                    status,
                    target_path: target_path.map(|path| path.display().to_string()),
                    matches: resolution
                        .matches
                        .iter()
                        .map(|path| path.display().to_string())
                        .collect(),
                    heading: resolution.heading,
                    heading_line: resolution.heading_line,
                    heading_missing: resolution.heading_missing,
                });
            }
            indexed_links_per_note.push(indexed_links);
            notes.push(IndexedNote {
                path: path_string,
                rel_path: note.rel_path.to_string_lossy().into_owned(),
                stem,
                title: note.title.clone(),
                collection: note.collection.clone(),
                properties: note.properties.clone(),
                tags: note.tags.clone(),
                headings: headings(&note.text)
                    .into_iter()
                    .map(|(line, text)| HeadingItem { line, text })
                    .collect(),
                preview: preview_lines(&note.text, &note.title),
                links: Vec::new(),
                backlinks: Vec::new(),
            });
        }

        for (idx, note) in notes.iter_mut().enumerate() {
            note.links = std::mem::take(&mut indexed_links_per_note[idx]);
            note.backlinks = std::mem::take(&mut backlinks_by_target[idx]);
        }

        stats.orphans = vault
            .notes()
            .iter()
            .filter(|note| inbound.get(&note.abs_path).copied().unwrap_or(0) == 0)
            .count();
        stats.collections = collections.into_values().collect();
        stats.collections.sort_by(|a, b| {
            a.name
                .is_empty()
                .cmp(&b.name.is_empty())
                .then_with(|| a.name.cmp(&b.name))
        });
        stats
            .broken_links
            .sort_by(|a, b| a.source.cmp(&b.source).then_with(|| a.line.cmp(&b.line)));

        Self {
            root: stats.root.clone(),
            notes,
            lookup: LookupMaps {
                stems: lookup_stems,
                titles: lookup_titles,
            },
            stats,
            warnings: vault.warnings().to_vec(),
        }
    }
}

fn preview_lines(text: &str, title: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut skipped_title = false;
    for (_, line) in crate::markdown::content_lines(text) {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('@') {
            continue;
        }
        let clean = trimmed.trim_start_matches('#').trim();
        if !skipped_title && clean == title {
            skipped_title = true;
            continue;
        }
        let clean = if clean.chars().count() > 60 {
            let mut short: String = clean.chars().take(59).collect();
            short.push('…');
            short
        } else {
            clean.to_string()
        };
        out.push(clean);
        if out.len() >= 2 {
            break;
        }
    }
    out
}

fn resolve_overlay_path(root: &Path, note: &Path) -> Result<PathBuf, NoteeError> {
    let mut candidates = Vec::new();
    if note.is_absolute() {
        candidates.push(note.to_path_buf());
    } else {
        if let Ok(cwd) = std::env::current_dir() {
            candidates.push(cwd.join(note));
        }
        candidates.push(root.join(note));
    }
    let found = candidates.into_iter().find_map(|candidate| {
        let abs = fs::canonicalize(&candidate).ok().or_else(|| {
            let parent = fs::canonicalize(candidate.parent()?).ok()?;
            Some(parent.join(candidate.file_name()?))
        })?;
        abs.starts_with(root).then_some(abs)
    });
    found.ok_or_else(|| NoteeError::Note {
        path: note.display().to_string(),
        message: localized!(
            diagnostics(Language::English),
            "临时笔记位于笔记库根目录之外",
            "overlay note is outside vault root"
        ),
    })
}
