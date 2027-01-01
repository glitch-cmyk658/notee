use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use notee_core::NoteeError;

use crate::language::Language;

pub fn escape_property_value(value: &str) -> String {
    value
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', "\\n")
        .replace('\t', "\\t")
}

pub fn sanitize_stem(title: &str, lang: Language) -> String {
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
        lang.text("随手记", "Quick-note").to_string()
    } else {
        stem
    }
}

/// Publish the complete note without replacing a name won by another editor.
pub fn write_new_note(root: &Path, stem: &str, content: &str) -> Result<PathBuf, NoteeError> {
    let mut builder = tempfile::Builder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(fs::Permissions::from_mode(0o666));
    }
    let mut temp = builder
        .tempfile_in(root)
        .map_err(|source| NoteeError::io(root.display(), source))?;
    temp.write_all(content.as_bytes())
        .map_err(|source| NoteeError::io(root.display(), source))?;
    for n in 1u64.. {
        let name = if n == 1 {
            format!("{stem}.md")
        } else {
            format!("{stem}-{n}.md")
        };
        let path = root.join(name);
        match temp.persist_noclobber(&path) {
            Ok(_) => return Ok(path),
            Err(error) if error.error.kind() == io::ErrorKind::AlreadyExists => temp = error.file,
            Err(error) => return Err(NoteeError::io(path.display(), error.error)),
        }
    }
    unreachable!("exhausted all note filenames")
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
    let mut content = String::new();
    if let Some(collection) = collection.map(str::trim).filter(|value| !value.is_empty()) {
        content.push_str(&format!(
            "@property collection=\"{}\"\n\n",
            escape_property_value(collection)
        ));
    }
    content.push_str(&format!("# {title}\n"));
    write_new_note(root, &sanitize_stem(title, lang), &content)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn concurrent_writers_keep_each_note_and_skip_occupied_names() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::os::unix::fs::symlink("absent", root.join("same.md")).unwrap();
        let start = std::sync::Barrier::new(8);
        std::thread::scope(|scope| {
            let start = &start;
            let handles: Vec<_> = (0..8)
                .map(|i| {
                    scope.spawn(move || {
                        start.wait();
                        write_new_note(root, "same", &i.to_string()).unwrap()
                    })
                })
                .collect();
            let paths: Vec<_> = handles.into_iter().map(|h| h.join().unwrap()).collect();
            for (i, path) in paths.iter().enumerate() {
                assert_eq!(fs::read_to_string(path).unwrap(), i.to_string());
            }
        });
        assert!(!root.join("absent").exists());
        assert!(root.join("same-9.md").exists());
    }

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
        assert_eq!(sanitize_stem("???", Language::Chinese), "随手记");
        assert_eq!(sanitize_stem("???", Language::English), "Quick-note");
    }
}
