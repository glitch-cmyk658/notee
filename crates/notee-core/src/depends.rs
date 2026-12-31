//! Whole-note input bindings. Only the downstream note runs Python.
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::language::{localized, Language};
use crate::{
    parse_note_lenient, preview, DependsDecl, Document, NoteeError, QueryResultNote, Vault,
};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Binding {
    pub target: String,
    pub path: String,
}

#[derive(Debug, Serialize)]
pub struct Dependency {
    pub line: usize,
    pub var: String,
    #[serde(flatten)]
    pub binding: Binding,
    pub previous: Option<Binding>,
    pub needs_confirmation: bool,
}

impl Dependency {
    pub fn description(&self, lang: Language) -> String {
        let mut text = format!(
            "L{} @depends {} = [[{}]] → {:?}",
            self.line, self.var, self.binding.target, self.binding.path
        );
        if self.needs_confirmation {
            if let Some(old) = &self.previous {
                text.push_str(&localized!(
                    lang,
                    "（原为 [[{}]] → {:?}）",
                    " (was [[{}]] → {:?})",
                    old.target,
                    old.path
                ));
            }
            text.push_str(lang.text(" · 待确认", " · confirm binding"));
        }
        text
    }
}

#[derive(Serialize)]
pub struct Consumer {
    pub source: String,
    pub line: usize,
    pub var: String,
    pub target: String,
}

// Refuse incomplete scans: a skipped file could make a unique link ambiguous.
pub(crate) fn scan(root: &Path, lang: Language) -> Result<Vault, NoteeError> {
    let vault = Vault::load_read_only(root)?;
    if let Some(warning) = vault.warnings().first() {
        return Err(NoteeError::Invalid(localized!(
            lang,
            "笔记库扫描不完整：{warning}",
            "Incomplete vault scan: {warning}"
        )));
    }
    Ok(vault)
}

fn relative(root: &Path, path: &Path, lang: Language) -> Result<String, NoteeError> {
    path.to_str()
        .and_then(|_| path.strip_prefix(root).ok()?.to_str())
        .map(String::from)
        .ok_or_else(|| {
            NoteeError::Dependency(
                lang.text(
                    "@depends 只支持库内 UTF-8 路径",
                    "@depends requires UTF-8 paths within the vault",
                )
                .into(),
            )
        })
}

fn resolve(
    vault: &Vault,
    note: &Path,
    decl: &DependsDecl,
    seen: &mut BTreeSet<String>,
    lang: Language,
) -> Result<Binding, NoteeError> {
    let result = vault.resolve_link(note, &decl.link);
    let target = &decl.link.target;
    let error = |reason: String| {
        NoteeError::Dependency(format!(
            "{}:{}: @depends {} = [[{target}]] · {reason}",
            note.display(),
            decl.line,
            decl.var
        ))
    };
    let Some(path) = result.target else {
        if result.matches.is_empty() {
            return Err(error(
                lang.text("找不到目标笔记", "Missing target note").into(),
            ));
        }
        let paths = result
            .matches
            .iter()
            .map(|p| relative(vault.root(), p, lang))
            .collect::<Result<Vec<_>, _>>()?;
        return Err(error(localized!(
            lang,
            "目标不唯一：{paths:?}",
            "Ambiguous target: {paths:?}"
        )));
    };
    if path == note {
        return Err(error(
            lang.text("不能依赖自身", "Cannot depend on the same note")
                .into(),
        ));
    }
    let path = relative(vault.root(), &path, lang)?;
    if !seen.insert(path.clone()) {
        return Err(error(localized!(
            lang,
            "重复依赖 {path:?}",
            "Duplicate dependency on {path:?}"
        )));
    }
    Ok(Binding {
        target: target.clone(),
        path,
    })
}

pub(crate) type Bindings = BTreeMap<String, Binding>;

fn rows(
    vault: &Vault,
    note: &Path,
    doc: &Document,
    old: &Bindings,
    lang: Language,
) -> Result<Vec<Dependency>, NoteeError> {
    relative(vault.root(), note, lang)?;
    let mut seen = BTreeSet::new();
    doc.depends
        .iter()
        .map(|decl| row(vault, note, decl, &mut seen, old, lang))
        .collect()
}

fn row(
    vault: &Vault,
    note: &Path,
    decl: &DependsDecl,
    seen: &mut BTreeSet<String>,
    old: &Bindings,
    lang: Language,
) -> Result<Dependency, NoteeError> {
    let binding = resolve(vault, note, decl, seen, lang)?;
    let previous = old.get(&decl.var);
    Ok(Dependency {
        var: decl.var.clone(),
        line: decl.line,
        needs_confirmation: previous != Some(&binding),
        previous: previous.cloned(),
        binding,
    })
}

/// Resolve editor buffers together, including unsaved titles. This view is
/// separate from the strict, disk-only scan used to prepare Python inputs.
pub fn editor_diagnostics(
    root: &Path,
    buffers: &[(PathBuf, &str)],
    lang: Language,
) -> Result<BTreeMap<PathBuf, Vec<crate::ParseError>>, NoteeError> {
    let vault = Vault::load_read_only(root)?;
    let overlays = buffers
        .iter()
        .filter(|(p, _)| p.starts_with(vault.root()))
        .cloned()
        .collect();
    let vault = vault.with_overlays(overlays);
    let mut diagnostics = BTreeMap::new();
    for (note, text) in buffers {
        if !text.contains("@depends") || !note.starts_with(vault.root()) {
            continue;
        }
        let doc = parse_note_lenient(text);
        if doc.depends.is_empty() {
            continue;
        }
        let old = preview::bindings(vault.root(), note, lang);
        let mut seen = BTreeSet::new();
        let mut errors = Vec::new();
        for decl in doc.depends {
            let message = match row(&vault, note, &decl, &mut seen, &old, lang) {
                Ok(item) if item.needs_confirmation && item.previous.is_some() => {
                    item.description(lang)
                }
                Ok(_) => continue,
                Err(e) => e.to_string(),
            };
            errors.push(crate::ParseError {
                line: decl.line,
                message,
            });
        }
        diagnostics.insert(note.clone(), errors);
    }
    Ok(diagnostics)
}

/// Inspect declarations without accepting any binding or running code.
pub fn inspect(
    root: &Path,
    note: &Path,
    doc: &Document,
    lang: Language,
) -> Result<Vec<Dependency>, NoteeError> {
    if doc.depends.is_empty() {
        return Ok(Vec::new());
    }
    rows(
        &scan(root, lang)?,
        note,
        doc,
        &preview::bindings(root, note, lang),
        lang,
    )
}

/// Direct users of this source only. Never follow output, query, or prose links.
pub fn consumers(root: &Path, note: &Path, lang: Language) -> Result<Vec<Consumer>, NoteeError> {
    let vault = scan(root, lang)?;
    let mut result = Vec::new();
    for source in vault.notes() {
        if source.abs_path == note || !source.text.contains("@depends") {
            continue;
        }
        for decl in parse_note_lenient(&source.text).depends {
            let link = vault.resolve_link(&source.abs_path, &decl.link);
            if link.target.as_deref() == Some(note) {
                result.push(Consumer {
                    source: relative(root, &source.abs_path, lang)?,
                    line: decl.line,
                    var: decl.var,
                    target: decl.link.target,
                });
            }
        }
    }
    result.sort_by(|a, b| (&a.source, a.line).cmp(&(&b.source, b.line)));
    Ok(result)
}

#[derive(Serialize)]
#[serde(transparent)]
pub(crate) struct Input {
    #[serde(skip)]
    pub binding: Binding,
    pub value: QueryResultNote,
}

pub(crate) fn prepare(
    vault: &Vault,
    note: &Path,
    doc: &Document,
    old: &Bindings,
    assertions: Option<&BTreeMap<String, String>>,
    lang: Language,
) -> Result<BTreeMap<String, Input>, NoteeError> {
    let mut inputs = BTreeMap::new();
    let mut pending = Vec::new();
    for dep in rows(vault, note, doc, old, lang)? {
        let path = &dep.binding.path;
        let var = &dep.var;
        if let Some(expected) = assertions.and_then(|a| a.get(var)) {
            if expected != path {
                return Err(NoteeError::Dependency(format!(
                    "{} · {}",
                    dep.description(lang),
                    localized!(
                        lang,
                        "--bind 预期路径为 {expected:?}",
                        "--bind expected {expected:?}"
                    )
                )));
            }
        } else if dep.needs_confirmation {
            // Quote shell metacharacters in the suggested CLI argument.
            if path.chars().any(char::is_control) {
                pending.push(format!("{} · --bind {var}=…", dep.description(lang)));
                continue;
            }
            let arg = format!("{var}={path}");
            let arg = if path
                .chars()
                .all(|c| c.is_alphanumeric() || "/._-".contains(c))
            {
                arg
            } else {
                format!("'{}'", arg.replace('\'', "'\\''"))
            };
            pending.push(format!("{} · --bind {arg}", dep.description(lang)));
            continue;
        }
        let source = vault
            .note(&vault.root().join(path))
            .expect("resolved from this vault");
        inputs.insert(
            dep.var,
            Input {
                binding: dep.binding,
                value: source.into(),
            },
        );
    }
    if pending.is_empty() {
        Ok(inputs)
    } else {
        Err(NoteeError::Dependency(pending.join("\n")))
    }
}
