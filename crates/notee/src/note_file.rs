use std::fs;
use std::path::{Path, PathBuf};

use notee_core::NoteeError;

pub fn escape_property_value(value: &str) -> String {
    value
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', "\\n")
        .replace('\t', "\\t")
}

pub fn sanitize_stem(title: &str) -> String {
    let mut out = String::new();
    let mut dash = false;
    for ch in title.chars() {
        if ch.is_alphanumeric() || matches!(ch, '-' | '_' | '.') {
            out.push(ch);
            dash = false;
        } else if !dash && !out.is_empty() {
            out.push('-');
            dash = true;
        }
    }
    let trim = |text: &str| {
        text.trim_matches(|ch: char| matches!(ch, '-' | '.') || ch.is_whitespace())
            .to_string()
    };
    let mut stem = trim(&out);
    if stem.chars().count() > 60 {
        stem = trim(&stem.chars().take(60).collect::<String>());
    }
    if stem.is_empty() {
        "随手记".to_string()
    } else {
        stem
    }
}

pub fn unique_note_path(root: &Path, stem: &str) -> PathBuf {
    let first = root.join(format!("{stem}.md"));
    if !first.exists() {
        return first;
    }
    (2u32..)
        .map(|n| root.join(format!("{stem}-{n}.md")))
        .find(|path| !path.exists())
        .expect("an unused filename exists")
}

/// Create a new note from a title, optionally filing it into a collection.
/// Never overwrites an existing note.
pub fn create_note(
    lang: crate::language::Language,
    root: &Path,
    title: &str,
    collection: Option<&str>,
) -> Result<PathBuf, NoteeError> {
    let title = title.trim().trim_start_matches('#').trim();
    if title.is_empty() {
        return Err(NoteeError::Invalid(
            lang.text("笔记标题不能为空", "Enter a note title")
                .to_string(),
        ));
    }
    let path = unique_note_path(root, &sanitize_stem(title));
    let mut content = String::new();
    if let Some(collection) = collection.map(str::trim).filter(|value| !value.is_empty()) {
        content.push_str(&format!(
            "@property collection=\"{}\"\n\n",
            escape_property_value(collection)
        ));
    }
    content.push_str(&format!("# {title}\n"));
    fs::write(&path, content)
        .map_err(|source| NoteeError::io(path.display().to_string(), source))?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn creates_note_with_collection_and_unique_names() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let path = create_note(
            crate::language::Language::Chinese,
            root,
            "  # 会议 记录  ",
            Some("工作"),
        )
        .unwrap();
        assert_eq!(path, root.join("会议-记录.md"));
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "@property collection=\"工作\"\n\n# 会议 记录\n"
        );
        let again =
            create_note(crate::language::Language::Chinese, root, "会议 记录", None).unwrap();
        assert_eq!(again, root.join("会议-记录-2.md"));
        assert_eq!(fs::read_to_string(&again).unwrap(), "# 会议 记录\n");
        assert!(create_note(crate::language::Language::Chinese, root, "   ", None).is_err());
    }
}
