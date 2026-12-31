use std::collections::BTreeSet;
use std::env;
use std::path::{Path, PathBuf};

use notee_core::NoteeError;
use serde_json::{json, Value};

use crate::ui::shorten_home;
use crate::workspace::{self, Scope};

pub(super) fn workspace_note(root: &Path, note: &str) -> String {
    let shown = shorten_home(root);
    format!("{}/{}", shown.trim_end_matches('/'), note)
}

pub(super) fn with_root(mut value: Value, root: &Path) -> Value {
    if let Some(object) = value.as_object_mut() {
        object.insert("root".to_string(), json!(root.display().to_string()));
    }
    value
}

pub(super) fn prefixed_warning(root: &Path, message: &str, multi: bool) -> String {
    if multi {
        format!("{}: {message}", shorten_home(root))
    } else {
        message.to_string()
    }
}

pub(super) fn fixed_root(root: Option<&Path>) -> Result<Option<PathBuf>, NoteeError> {
    if root.is_some() || env::var_os("NOTEE_ROOT").is_some() {
        workspace::resolve_vault_root(root).map(Some)
    } else {
        Ok(None)
    }
}

pub(super) fn scope_for_fixed(fixed: Option<&PathBuf>) -> Result<Scope, NoteeError> {
    match fixed {
        Some(root) => Ok(Scope {
            roots: vec![root.clone()],
            warnings: Vec::new(),
        }),
        None => workspace::registered_scope(),
    }
}

pub(super) fn emit_warning(json_mode: bool, message: &str, seen: &mut BTreeSet<String>) {
    if !seen.insert(message.to_string()) {
        return;
    }
    if json_mode {
        println!("{}", json!({"event": "warning", "message": message}));
    } else {
        eprintln!(
            "{}",
            message!(
                "notee daemon: 警告: {message}",
                "notee daemon: warning: {message}"
            )
        );
    }
}
