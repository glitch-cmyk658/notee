use super::render::{note_meta, preview_for, tab_line};
use super::session::write_cwd_file;
use super::*;

use std::fs;
use std::path::PathBuf;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use notee_core::vault::NoteRecord;

use crate::ui::{width, EditorFailure, TerminalAction};
use crate::workspace::{Registry, WorkspaceEntry};

fn temp_vault() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("vault");
    fs::create_dir_all(&root).unwrap();
    fs::write(root.join(".notee"), "").unwrap();
    fs::write(
        root.join("a.md"),
        "@property collection=\"概念\"\n\n# A\n\n正文长一点\n",
    )
    .unwrap();
    fs::write(root.join("b.md"), "@property collection=\"题型\"\n\n# B\n").unwrap();
    fs::write(root.join("c.md"), "# C\n").unwrap();
    (dir, root)
}

fn key(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}

fn make_app() -> (tempfile::TempDir, App) {
    let (dir, root) = temp_vault();
    let vault = Vault::load(&root).unwrap();
    (dir, App::new(Default::default(), root, vault))
}

#[test]
fn long_collection_tabs_keep_selected_visible() {
    let tabs: Vec<Tab> = [
        "未收纳",
        "很长很长的合集名字",
        "概念",
        "题型",
        "错题本",
        "工作",
        "另一个很长的合集",
    ]
    .iter()
    .map(|name| Tab {
        name: (*name).to_string(),
        collection: (*name != "未收纳").then(|| (*name).to_string()),
    })
    .collect();
    let show = |line: ratatui::text::Line| {
        line.spans
            .iter()
            .map(|span| span.content.as_ref())
            .collect::<String>()
    };

    // Wide terminals still show every collection once.
    let wide = show(tab_line(Default::default(), &tabs, 0, 200));
    assert!(wide.contains(" 未收纳 ") && wide.contains(" 另一个很长的合集 "));

    // Narrow rows keep the selected tab whole and mark hidden sides with `…`.
    let middle = show(tab_line(Default::default(), &tabs, 3, 28));
    assert!(width(&middle) <= 28, "{middle:?}");
    assert!(middle.contains(" 题型 "), "{middle:?}");
    assert!(
        middle.starts_with(" …") && middle.ends_with('…'),
        "{middle:?}"
    );

    let first = show(tab_line(Default::default(), &tabs, 0, 28));
    assert!(width(&first) <= 28, "{first:?}");
    assert!(first.contains(" 未收纳 "), "{first:?}");
    assert!(first.ends_with('…'), "{first:?}");

    let last = show(tab_line(Default::default(), &tabs, tabs.len() - 1, 28));
    assert!(width(&last) <= 28, "{last:?}");
    assert!(last.contains(" 另一个很长的合集 "), "{last:?}");
    assert!(last.starts_with(" …"), "{last:?}");

    // A single tab wider than the whole row is truncated with an ellipsis.
    let long = Tab {
        name: "很长很长很长很长的合集名字".to_string(),
        collection: Some("很长很长很长很长的合集名字".to_string()),
    };
    let truncated = show(tab_line(
        Default::default(),
        std::slice::from_ref(&long),
        0,
        12,
    ));
    assert!(width(&truncated) <= 12, "{truncated:?}");
    assert!(truncated.contains('…'), "{truncated:?}");
}

#[test]
fn collection_restore_and_counts() {
    let (_dir, mut app) = make_app();
    assert_eq!(app.current_collection_key(), "概念");
    app.restore_collection(Some("题型"));
    assert_eq!(app.current_collection_key(), "题型");
    app.restore_collection(Some(""));
    assert_eq!(app.current_collection_key(), "");
    app.restore_collection(Some("不存在"));
    assert_eq!(app.current_collection_key(), "");
    assert_eq!(app.notes_count(), 3);
    assert_eq!(app.collections_count(), 2);
}

#[test]
fn workspace_key_and_reader_scroll() {
    let (_dir, mut app) = make_app();
    assert!(matches!(
        app.handle_key(key(KeyCode::Char('w'))),
        Action::SwitchWorkspace
    ));
    app.handle_key(key(KeyCode::Enter));
    assert!(app.reader.is_some());
    app.body_height = 10;
    app.reader.as_mut().unwrap().ensure_layout(80);
    app.handle_key(key(KeyCode::Char('j')));
    assert!(app.status.contains("无需滚动"), "{}", app.status);
    app.body_height = 2;
    app.handle_key(key(KeyCode::Char('j')));
    assert!(app.reader.as_ref().unwrap().scroll > 0);
    app.handle_key(key(KeyCode::Char('G')));
    let bottom = app.reader.as_ref().unwrap().scroll;
    app.handle_key(key(KeyCode::Char('j')));
    assert_eq!(app.reader.as_ref().unwrap().scroll, bottom);
    assert!(app.status.contains("到底部"), "{}", app.status);
    app.handle_key(key(KeyCode::Char('g')));
    app.handle_key(key(KeyCode::Char('k')));
    assert_eq!(app.reader.as_ref().unwrap().scroll, 0);
    assert!(app.status.contains("顶部"), "{}", app.status);
    app.handle_key(key(KeyCode::Char('q')));
    assert!(app.reader.is_none());
}

#[test]
fn edit_key_returns_selected_and_reader_note_paths() {
    let (_dir, mut app) = make_app();
    let selected = app.selected_note().unwrap().abs_path.clone();
    match app.handle_key(key(KeyCode::Char('e'))) {
        Action::Edit(path) => assert_eq!(path, selected),
        _ => panic!("expected edit action"),
    }

    app.handle_key(key(KeyCode::Enter));
    assert!(app.reader.is_some());
    match app.handle_key(key(KeyCode::Char('e'))) {
        Action::Edit(path) => assert_eq!(path, selected),
        _ => panic!("expected edit action in reader"),
    }

    // Empty declared collections have nothing to edit.
    app.handle_key(key(KeyCode::Char('q')));
    notee_core::add_declared_collection(&app.root, "空合集").unwrap();
    app.rebuild_tabs();
    app.restore_collection(Some("空合集"));
    assert!(app.visible.is_empty());
    assert!(matches!(
        app.handle_key(key(KeyCode::Char('e'))),
        Action::None
    ));
}

#[test]
fn reload_after_edit_refreshes_note_and_keeps_reader_scroll() {
    let (_dir, mut app) = make_app();
    let note_path = app.root.join("a.md");
    app.handle_key(key(KeyCode::Enter));
    app.reader.as_mut().unwrap().scroll = 4;
    fs::write(
        &note_path,
        "@property collection=\"概念\"\n\n# A 改\n\n正文已更新\n\n第二段\n\n第三段\n",
    )
    .unwrap();
    app.reload_after_edit();
    let reader = app.reader.as_ref().unwrap();
    assert_eq!(reader.title, "A 改");
    assert!(reader.text.contains("正文已更新"));
    assert_eq!(reader.scroll, 4);
    assert!(app.status.contains("已重新加载"), "{}", app.status);
    assert_eq!(app.selected_note().unwrap().abs_path, note_path);

    // A note deleted by the user closes the reader and returns to the list.
    fs::remove_file(&note_path).unwrap();
    app.reload_after_edit();
    assert!(app.reader.is_none());
    assert!(app.status.contains("已被删除"), "{}", app.status);
}

#[test]
fn reload_after_edit_reports_parse_failure_for_invalid_note() {
    let (_dir, mut app) = make_app();
    let note_path = app.root.join("a.md");
    app.handle_key(key(KeyCode::Enter));
    fs::write(&note_path, "bad\n@unknown thing\n").unwrap();
    app.reload_after_edit();
    assert!(app.reader.is_none());
    assert!(app.status.contains("解析失败"), "{}", app.status);
    assert!(app.status.contains("a.md"), "{}", app.status);
    assert!(app.default_list_status().contains("a.md"));
}

#[test]
fn reload_after_edit_reports_list_parse_failure_and_deletion() {
    let (_dir, mut app) = make_app();
    let note_path = app.root.join("c.md");
    app.restore_collection(Some(""));
    assert_eq!(app.selected_note().unwrap().abs_path, note_path);
    assert!(app.reader.is_none());

    fs::write(&note_path, "bad\n@unknown thing\n").unwrap();
    app.reload_after_edit();
    assert!(app.status.contains("解析失败"), "{}", app.status);
    assert!(app.status.contains("c.md"), "{}", app.status);

    fs::write(&note_path, "# C 2\n").unwrap();
    app.reload_after_edit();
    assert!(app.status.contains("已重新加载"), "{}", app.status);
    assert_eq!(app.selected_note().unwrap().abs_path, note_path);

    fs::remove_file(&note_path).unwrap();
    app.reload_after_edit();
    assert!(app.status.contains("已被删除"), "{}", app.status);
    assert!(app.status.contains("列表"), "{}", app.status);
}

#[test]
fn edit_key_ignores_modified_keys() {
    let (_dir, mut app) = make_app();
    let ctrl_e = KeyEvent::new(KeyCode::Char('e'), KeyModifiers::CONTROL);
    assert!(matches!(app.handle_key(ctrl_e), Action::None));
    app.handle_key(key(KeyCode::Enter));
    assert!(app.reader.is_some());
    let ctrl_e = KeyEvent::new(KeyCode::Char('e'), KeyModifiers::CONTROL);
    assert!(matches!(app.handle_key(ctrl_e), Action::None));
    assert!(app.reader.is_some());
}

#[test]
fn session_after_edit_reloads_or_reports_editor_failure() {
    let (dir, root) = temp_vault();
    let config = dir.path().join("config/notee/config.json");
    let state = dir.path().join("state/notee/state.json");
    let mut registry = Registry::load_at(config, state).unwrap();
    registry.add_workspace(&root);
    let mut session = Session::new(Default::default(), registry, Some(root.clone())).unwrap();

    let selected = session
        .vault
        .as_ref()
        .unwrap()
        .selected_note()
        .unwrap()
        .abs_path
        .clone();
    match session.handle_key(key(KeyCode::Char('e'))) {
        TerminalAction::Edit(path) => assert_eq!(path, selected),
        _ => panic!("expected TerminalAction::Edit"),
    }

    session.after_edit(Err(EditorFailure::ExitCode(1)));
    let app = session.vault.as_ref().unwrap();
    assert!(app.status.contains("编辑器异常退出"), "{}", app.status);
    assert!(app.status.contains("1"), "{}", app.status);

    session.after_edit(Err(EditorFailure::Other("boom".to_string())));
    let app = session.vault.as_ref().unwrap();
    assert!(app.status.contains("编辑器失败"), "{}", app.status);

    fs::write(&selected, "@property collection=\"概念\"\n\n# 新的 A\n").unwrap();
    session.after_edit(Ok(()));
    let app = session.vault.as_ref().unwrap();
    assert_eq!(app.selected_note().unwrap().title, "新的 A");
    assert!(app.status.contains("已重新加载"), "{}", app.status);

    let english = crate::settings::Tui {
        language: crate::language::Language::English,
        ..Default::default()
    };
    let (dir, root) = temp_vault();
    let config = dir.path().join("config/notee/config.json");
    let state = dir.path().join("state/notee/state.json");
    let mut registry = Registry::load_at(config, state).unwrap();
    registry.add_workspace(&root);
    let mut session = Session::new(std::rc::Rc::new(english), registry, Some(root)).unwrap();
    session.after_edit(Err(EditorFailure::ExitCode(2)));
    let app = session.vault.as_ref().unwrap();
    assert_eq!(app.status, "Editor exited with code 2");
    session.after_edit(Err(EditorFailure::Other("boom".to_string())));
    let app = session.vault.as_ref().unwrap();
    assert_eq!(app.status, "Editor failed: boom");
}

#[test]
fn trigger_picker_lists_and_opens_notes() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("vault");
    fs::create_dir_all(&root).unwrap();
    fs::write(root.join(".notee"), "").unwrap();
    fs::write(
        root.join("a.md"),
        "# Note A\n@trigger every day 08:00\n@py\nprint(1)\n@end\n",
    )
    .unwrap();
    fs::write(
        root.join("b.md"),
        "# Note B\n@input who\n@trigger cron=\"* * * * *\"\n@py\nprint(who)\n@end\n",
    )
    .unwrap();
    let vault = Vault::load(&root).unwrap();
    let mut app = App::new(Default::default(), root.clone(), vault);
    app.handle_key(key(KeyCode::Char('t')));
    let entries = &app.trigger_picker.as_ref().unwrap().entries;
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0].note, "a.md");
    assert_eq!(entries[1].status, "disabled");
    let zh = run_frame(&mut app, 100);
    assert!(zh.contains("已启用") && zh.contains("已禁用"), "{zh}");
    std::rc::Rc::get_mut(&mut app.prefs).unwrap().language = crate::language::Language::English;
    let en = run_frame(&mut app, 100);
    assert!(en.contains("armed") && en.contains("disabled"), "{en}");
    app.handle_key(key(KeyCode::Char('G')));
    app.handle_key(key(KeyCode::Enter));
    assert!(app.trigger_picker.is_none());
    app.handle_key(key(KeyCode::Char('t')));
    app.handle_key(key(KeyCode::Char('q')));
    assert!(app.trigger_picker.is_none());
    assert!(app.reader.is_some());
}

fn picker_entry(path: &str, valid: bool) -> WorkspaceEntry {
    WorkspaceEntry {
        path: PathBuf::from(path),
        last_opened_ms: 0,
        notes: Some(1),
        collections: Some(1),
        last_collection: None,
        valid,
    }
}

#[test]
fn workspace_picker_navigation_and_quit_behavior() {
    let entries = vec![
        picker_entry("/home/u/notes", true),
        picker_entry("/home/u/notee-promo", true),
        picker_entry("/home/u/gone", false),
    ];
    let mut picker = PickerState::new(Default::default(), entries.clone(), false);
    picker.handle_key(key(KeyCode::Char('j')));
    assert_eq!(picker.selected, 1);
    match picker.handle_key(key(KeyCode::Enter)) {
        PickerAction::Open(index) => assert_eq!(index, 1),
        _ => panic!("expected Open"),
    }
    picker.handle_key(key(KeyCode::Char('g')));
    assert_eq!(picker.selected, 0);
    let mut top = PickerState::new(Default::default(), entries.clone(), false);
    assert!(matches!(
        top.handle_key(key(KeyCode::Char('q'))),
        PickerAction::Quit
    ));
    let mut back = PickerState::new(Default::default(), entries, true);
    assert!(matches!(
        back.handle_key(key(KeyCode::Char('q'))),
        PickerAction::Back
    ));
    assert!(matches!(
        back.handle_key(key(KeyCode::Esc)),
        PickerAction::Back
    ));
}

#[test]
fn workspace_picker_add_input_validates_and_cancels() {
    let mut picker = PickerState::new(Default::default(), Vec::new(), false);
    assert!(matches!(
        picker.handle_key(key(KeyCode::Char('a'))),
        PickerAction::None
    ));
    assert!(matches!(
        picker.handle_key(key(KeyCode::Enter)),
        PickerAction::None
    ));
    assert!(picker.adding.as_ref().unwrap().message.contains("不能为空"));
    assert!(matches!(
        picker.handle_key(key(KeyCode::Char('/'))),
        PickerAction::None
    ));
    assert!(matches!(
        picker.handle_key(key(KeyCode::Char('t'))),
        PickerAction::None
    ));
    assert!(matches!(
        picker.handle_key(key(KeyCode::Enter)),
        PickerAction::AddWorkspace(path) if path == "/t"
    ));

    let mut cancelled = PickerState::new(Default::default(), Vec::new(), false);
    cancelled.handle_key(key(KeyCode::Char('a')));
    cancelled.handle_key(key(KeyCode::Esc));
    assert!(cancelled.adding.is_none());
}

#[test]
fn note_input_creates_notes_in_current_collection() {
    let (_dir, mut app) = make_app();
    app.handle_key(key(KeyCode::Char('n')));
    assert!(app.note_input.is_some());
    for ch in "新笔记".chars() {
        app.handle_key(key(KeyCode::Char(ch)));
    }
    app.handle_key(key(KeyCode::Enter));
    assert!(app.note_input.is_none());
    let path = app.root.join("新笔记.md");
    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        "@property collection=\"概念\"\n\n# 新笔记\n"
    );
    assert!(app.status.contains("已创建笔记"), "{}", app.status);
    assert_eq!(app.notes_count(), 4);
    assert_eq!(
        app.selected_note().map(|note| note.title.as_str()),
        Some("新笔记")
    );

    app.handle_key(key(KeyCode::Char('n')));
    app.handle_key(key(KeyCode::Enter));
    assert!(app
        .note_input
        .as_ref()
        .unwrap()
        .message
        .contains("不能为空"));
    app.handle_key(key(KeyCode::Esc));
    assert!(app.note_input.is_none());

    let inbox = app
        .tabs
        .iter()
        .position(|tab| tab.collection.is_none())
        .unwrap();
    app.select_tab(inbox);
    app.handle_key(key(KeyCode::Char('n')));
    app.handle_key(key(KeyCode::Char('散')));
    app.handle_key(key(KeyCode::Char('记')));
    app.handle_key(key(KeyCode::Enter));
    assert_eq!(
        fs::read_to_string(app.root.join("散记.md")).unwrap(),
        "# 散记\n"
    );
}

#[test]
fn collection_input_creates_persistent_empty_collection() {
    let (_dir, mut app) = make_app();
    app.handle_key(key(KeyCode::Char('c')));
    assert!(app.collection_input.is_some());
    for ch in "新合集".chars() {
        app.handle_key(key(KeyCode::Char(ch)));
    }
    app.handle_key(key(KeyCode::Enter));
    assert!(app.collection_input.is_none());
    assert_eq!(app.current_collection_key(), "新合集");
    assert!(app.visible.is_empty());
    assert!(app.status.contains("已创建合集"), "{}", app.status);
    assert_eq!(app.collections_count(), 3);
    assert_eq!(
        notee_core::load_declared_collections(&app.root).unwrap(),
        vec!["新合集".to_string()]
    );

    // An empty declared collection survives a fresh TUI session.
    let root = app.root.clone();
    let vault = Vault::load(&root).unwrap();
    let mut reopened = App::new(Default::default(), root.clone(), vault);
    let index = reopened
        .tabs
        .iter()
        .position(|tab| tab.collection.as_deref() == Some("新合集"))
        .expect("declared empty collection tab");
    reopened.select_tab(index);
    assert!(reopened.visible.is_empty());

    // Creating a note inside the empty collection files it there.
    reopened.handle_key(key(KeyCode::Char('n')));
    for ch in "第一篇".chars() {
        reopened.handle_key(key(KeyCode::Char(ch)));
    }
    reopened.handle_key(key(KeyCode::Enter));
    assert_eq!(
        fs::read_to_string(root.join("第一篇.md")).unwrap(),
        "@property collection=\"新合集\"\n\n# 第一篇\n"
    );
    assert_eq!(reopened.visible.len(), 1);

    // Re-entering an existing collection just switches to it.
    app.handle_key(key(KeyCode::Char('c')));
    for ch in "概念".chars() {
        app.handle_key(key(KeyCode::Char(ch)));
    }
    app.handle_key(key(KeyCode::Enter));
    assert!(app.collection_input.is_none());
    assert_eq!(app.current_collection_key(), "概念");
    assert!(app.status.contains("已存在"), "{}", app.status);
    // Switching to an existing note-derived collection must not add it to
    // the explicit list.
    assert_eq!(
        notee_core::load_declared_collections(&app.root).unwrap(),
        vec!["新合集".to_string()]
    );

    // Collections added externally show up after the tabs are rebuilt.
    notee_core::add_declared_collection(&root, "外部合集").unwrap();
    reopened.rebuild_tabs();
    assert!(reopened
        .tabs
        .iter()
        .any(|tab| tab.collection.as_deref() == Some("外部合集")));
}

#[test]
fn collection_input_validates_names_and_reports_corrupt_list() {
    let (_dir, mut app) = make_app();
    app.handle_key(key(KeyCode::Char('c')));
    app.handle_key(key(KeyCode::Enter));
    assert!(app
        .collection_input
        .as_ref()
        .unwrap()
        .message
        .contains("不能为空"));
    for ch in "未收纳".chars() {
        app.handle_key(key(KeyCode::Char(ch)));
    }
    app.handle_key(key(KeyCode::Enter));
    assert!(app
        .collection_input
        .as_ref()
        .unwrap()
        .message
        .contains("保留"));
    app.handle_key(key(KeyCode::Esc));
    assert!(app.collection_input.is_none());

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("vault");
    fs::create_dir_all(&root).unwrap();
    fs::write(root.join(".notee"), "").unwrap();
    fs::write(root.join("a.md"), "# A\n").unwrap();
    fs::write(
        root.join("b.md"),
        "@property collection=\"已有合集\"\n\n# B\n",
    )
    .unwrap();
    fs::write(root.join(".notee-collections.json"), "{broken").unwrap();
    let vault = Vault::load(&root).unwrap();
    let mut app = App::new(Default::default(), root, vault);
    assert!(
        app.default_list_status().contains("合集清单读取失败"),
        "{}",
        app.default_list_status()
    );
    app.handle_key(key(KeyCode::Char('c')));
    for ch in "已有合集".chars() {
        app.handle_key(key(KeyCode::Char(ch)));
    }
    app.handle_key(key(KeyCode::Enter));
    assert!(app.collection_input.is_none());
    assert_eq!(app.current_collection_key(), "已有合集");
    assert!(app.collection_warning.is_some());

    app.handle_key(key(KeyCode::Char('c')));
    for ch in "学习".chars() {
        app.handle_key(key(KeyCode::Char(ch)));
    }
    app.handle_key(key(KeyCode::Enter));
    assert!(app.collection_input.is_some());
    let message = &app.collection_input.as_ref().unwrap().message;
    assert!(
        message.contains("损坏") && message.contains(".notee-collections.json"),
        "{message}"
    );
}

#[test]
fn collection_input_switches_existing_long_name_but_rejects_new_overlong() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("vault");
    fs::create_dir_all(&root).unwrap();
    fs::write(root.join(".notee"), "").unwrap();
    let long = "长".repeat(61);
    fs::write(
        root.join("long.md"),
        format!("@property collection=\"{long}\"\n\n# 长\n"),
    )
    .unwrap();
    let vault = Vault::load(&root).unwrap();
    let mut app = App::new(Default::default(), root, vault);
    assert_eq!(app.current_collection_key(), long);
    app.handle_key(key(KeyCode::Char('c')));
    for ch in long.chars() {
        app.handle_key(key(KeyCode::Char(ch)));
    }
    app.handle_key(key(KeyCode::Enter));
    assert!(
        app.collection_input.is_none(),
        "existing long collection should switch: {:?}",
        app.collection_input.as_ref().map(|input| &input.message)
    );
    assert_eq!(app.current_collection_key(), long);
    assert!(!notee_core::collections_path(&app.root).exists());

    app.handle_key(key(KeyCode::Char('c')));
    for ch in "另".repeat(61).chars() {
        app.handle_key(key(KeyCode::Char(ch)));
    }
    app.handle_key(key(KeyCode::Enter));
    assert!(app
        .collection_input
        .as_ref()
        .unwrap()
        .message
        .contains("太长"));
    assert!(!notee_core::collections_path(&app.root).exists());
}

#[test]
fn session_persists_empty_collection_tab() {
    let (dir, root) = temp_vault();
    let config = dir.path().join("config/notee/config.json");
    let state = dir.path().join("state/notee/state.json");
    let mut registry = Registry::load_at(config.clone(), state.clone()).unwrap();
    registry.add_workspace(&root);
    registry.save().unwrap();

    let mut session = Session::new(
        Default::default(),
        Registry::load_at(config.clone(), state.clone()).unwrap(),
        Some(root.clone()),
    )
    .unwrap();
    {
        let app = session.vault.as_mut().unwrap();
        app.handle_key(key(KeyCode::Char('c')));
        for ch in "空合集".chars() {
            app.handle_key(key(KeyCode::Char(ch)));
        }
        app.handle_key(key(KeyCode::Enter));
        assert_eq!(app.current_collection_key(), "空合集");
        assert!(app.visible.is_empty());
    }
    session.finish();
    session.registry.save().unwrap();
    let saved = Registry::load_at(config, state).unwrap();
    assert_eq!(saved.last_collection(&root).as_deref(), Some("空合集"));
    assert_eq!(
        saved
            .entries()
            .iter()
            .find(|e| e.path == root)
            .unwrap()
            .collections,
        Some(3)
    );

    let reopened = Session::new(Default::default(), saved, Some(root)).unwrap();
    let app = reopened.vault.as_ref().unwrap();
    assert_eq!(app.current_collection_key(), "空合集");
    assert!(app.visible.is_empty());
}

#[test]
fn collection_names_with_quotes_roundtrip_into_notes() {
    let (_dir, mut app) = make_app();
    let name = "学习 \"数学\" \\ 合集";
    app.handle_key(key(KeyCode::Char('c')));
    for ch in name.chars() {
        app.handle_key(key(KeyCode::Char(ch)));
    }
    app.handle_key(key(KeyCode::Enter));
    assert!(app.collection_input.is_none());
    assert_eq!(app.current_collection_key(), name);
    app.handle_key(key(KeyCode::Char('n')));
    for ch in "引号笔记".chars() {
        app.handle_key(key(KeyCode::Char(ch)));
    }
    app.handle_key(key(KeyCode::Enter));
    assert_eq!(
        fs::read_to_string(app.root.join("引号笔记.md")).unwrap(),
        "@property collection=\"学习 \\\"数学\\\" \\\\ 合集\"\n\n# 引号笔记\n"
    );

    let vault = Vault::load(&app.root).unwrap();
    let mut reopened = App::new(Default::default(), app.root.clone(), vault);
    let names: Vec<String> = reopened
        .tabs
        .iter()
        .filter_map(|tab| tab.collection.clone())
        .collect();
    assert!(names.contains(&name.to_string()), "{names:?}");
    assert!(
        !names.iter().any(|entry| entry.contains("\\\"")),
        "{names:?}"
    );
    reopened.restore_collection(Some(name));
    assert_eq!(reopened.visible.len(), 1);
}

#[test]
fn workspace_picker_creates_and_registers_workspace() {
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("config/notee/config.json");
    let state = dir.path().join("state/notee/state.json");
    let registry = Registry::load_at(config.clone(), state.clone()).unwrap();
    let mut session = Session::new(Default::default(), registry, None).unwrap();
    assert!(matches!(session.active, Active::Picker));

    assert!(matches!(
        session.handle_key(key(KeyCode::Char('a'))),
        TerminalAction::Continue
    ));
    assert!(session.picker.as_ref().unwrap().adding.is_some());
    assert!(matches!(
        session.handle_key(key(KeyCode::Esc)),
        TerminalAction::Continue
    ));
    assert!(session.picker.as_ref().unwrap().adding.is_none());

    let target = dir.path().join("fresh/notes");
    assert!(matches!(
        session.handle_key(key(KeyCode::Char('a'))),
        TerminalAction::Continue
    ));
    for ch in target.to_string_lossy().chars() {
        assert!(matches!(
            session.handle_key(key(KeyCode::Char(ch))),
            TerminalAction::Continue
        ));
    }
    assert!(matches!(
        session.handle_key(key(KeyCode::Enter)),
        TerminalAction::Continue
    ));
    assert!(matches!(session.active, Active::Vault));
    let root = fs::canonicalize(&target).unwrap();
    let app = session.vault.as_ref().unwrap();
    assert_eq!(app.root, root);
    assert!(root.join(".notee").exists());
    assert!(app.status.contains("已创建工作区"), "{}", app.status);
    session.finish();
    session.registry.save().unwrap();
    let saved = Registry::load_at(config, state).unwrap();
    assert_eq!(saved.entries().len(), 1);
    assert_eq!(saved.entries()[0].path, root);

    let file = dir.path().join("afile");
    fs::write(&file, "").unwrap();
    assert!(matches!(
        session.handle_key(key(KeyCode::Char('w'))),
        TerminalAction::Continue
    ));
    assert!(matches!(session.active, Active::Picker));
    assert!(matches!(
        session.handle_key(key(KeyCode::Char('a'))),
        TerminalAction::Continue
    ));
    for ch in file.to_string_lossy().chars() {
        assert!(matches!(
            session.handle_key(key(KeyCode::Char(ch))),
            TerminalAction::Continue
        ));
    }
    assert!(matches!(
        session.handle_key(key(KeyCode::Enter)),
        TerminalAction::Continue
    ));
    assert!(matches!(session.active, Active::Picker));
    let picker = session.picker.as_ref().unwrap();
    assert!(picker.adding.as_ref().unwrap().message.contains("不是目录"));
}

#[test]
fn session_persists_collection_and_switches_workspaces() {
    let (dir, root) = temp_vault();
    let config = dir.path().join("config/notee/config.json");
    let state = dir.path().join("state/notee/state.json");
    let mut registry = Registry::load_at(config.clone(), state.clone()).unwrap();
    registry.add_workspace(&root);
    registry.save().unwrap();
    let registry = Registry::load_at(config.clone(), state.clone()).unwrap();
    let mut session = Session::new(Default::default(), registry, None).unwrap();
    assert!(matches!(session.active, Active::Picker));
    session.picker_open(0).unwrap();
    let app = session.vault.as_mut().unwrap();
    assert_eq!(app.root, root);
    let index = app
        .tabs
        .iter()
        .position(|t| t.collection.as_deref() == Some("题型"))
        .unwrap();
    app.select_tab(index);
    session.open_picker_from_vault();
    assert!(matches!(session.active, Active::Picker));
    session.picker_back();
    session.finish();
    session.registry.save().unwrap();
    let saved = Registry::load_at(config, state).unwrap();
    assert_eq!(saved.last_collection(&root).as_deref(), Some("题型"));
}

#[test]
fn cwd_file_records_workspace_root() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("notee-cwd");
    let root = dir.path().join("vault");
    write_cwd_file(&file, &root).unwrap();
    assert_eq!(
        fs::read_to_string(&file).unwrap(),
        format!("{}\n", root.display())
    );
}

#[test]
fn app_surfaces_parse_warnings_in_status_bar() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("vault");
    fs::create_dir_all(&root).unwrap();
    fs::write(root.join(".notee"), "").unwrap();
    fs::write(root.join("good.md"), "# Good\n").unwrap();
    fs::write(
        root.join("legacy.md"),
        "# Old reminder\n@notify 提醒\n@trigger cron=\"* * * * *\"\n",
    )
    .unwrap();

    let vault = Vault::load(&root).unwrap();
    let mut app = App::new(Default::default(), root, vault);
    assert!(app.status.contains("解析警告"), "{}", app.status);
    assert!(app.status.contains("legacy.md"), "{}", app.status);
    assert!(app.default_list_status().contains("解析警告"));

    app.handle_key(key(KeyCode::Char('j')));
    assert!(app.status.is_empty());
    assert!(app.default_list_status().contains("legacy.md"));

    app.handle_key(key(KeyCode::Char('t')));
    assert!(app.status.contains("触发器警告"), "{}", app.status);
    assert!(app.status.contains("legacy.md"), "{}", app.status);
}

#[test]
fn session_exit_merges_external_workspace_changes() {
    let dir = tempfile::tempdir().unwrap();
    let base = fs::canonicalize(dir.path()).unwrap();
    let (_dir_a, a) = temp_vault();
    let (_dir_c, c) = temp_vault();
    let config = base.join("config/notee/config.json");
    let state = base.join("state/notee/state.json");

    let mut seed = Registry::load_at(config.clone(), state.clone()).unwrap();
    seed.add_workspace(&a);
    seed.save().unwrap();

    let registry = Registry::load_at(config.clone(), state.clone()).unwrap();
    let mut session = Session::new(Default::default(), registry, Some(a.clone())).unwrap();

    // External `notee workspace add C` + state update while the TUI is open.
    let mut external = Registry::load_at(config.clone(), state.clone()).unwrap();
    external.add_workspace(&c);
    external.touch_open(&c, 3, 2, "外部合集");
    external.save().unwrap();

    session.finish();
    session.registry.save().unwrap();

    let saved = Registry::load_at(config, state).unwrap();
    let entries = saved.entries();
    assert_eq!(entries.len(), 2, "entries: {entries:?}");
    assert!(entries.iter().any(|entry| entry.path == a));
    assert!(entries.iter().any(|entry| entry.path == c));
    assert_eq!(saved.last_collection(&c).as_deref(), Some("外部合集"));
    assert_eq!(
        saved.entries().iter().find(|e| e.path == c).unwrap().notes,
        Some(3)
    );
}

#[test]
fn session_exit_does_not_resurrect_externally_removed_workspace() {
    let dir = tempfile::tempdir().unwrap();
    let base = fs::canonicalize(dir.path()).unwrap();
    let (_dir_a, a) = temp_vault();
    let config = base.join("config/notee/config.json");
    let state = base.join("state/notee/state.json");

    let registry = Registry::load_at(config.clone(), state.clone()).unwrap();
    let mut session = Session::new(Default::default(), registry, Some(a.clone())).unwrap();

    // External `notee workspace remove A` while the TUI is open.
    let mut external = Registry::load_at(config.clone(), state.clone()).unwrap();
    assert!(external.remove_workspace(&a));
    external.save().unwrap();

    // TUI exit records progress for the open vault and saves a second time.
    session.finish();
    session.registry.save().unwrap();

    let saved = Registry::load_at(config, state).unwrap();
    assert!(saved.entries().is_empty(), "entries: {:?}", saved.entries());
    assert!(
        saved
            .state
            .vaults
            .iter()
            .all(|vault| vault.path != a.to_string_lossy()),
        "state: {:?}",
        saved.state.vaults
    );
}

#[test]
fn preview_for_uses_shared_code_block_scanner() {
    let text = "    ```md\n    # Not Preview\n# Title\n````\n# Still code\n````\n@py\nprint(\"x\")\n@end\n\n正文一\n正文二\n正文三\n";
    assert_eq!(
        preview_for(crate::language::Language::Chinese, text, "Title"),
        "正文一 · 正文二"
    );
}

#[test]
fn note_meta_shows_tags_and_custom_properties() {
    let mut properties = std::collections::BTreeMap::new();
    properties.insert("priority".to_string(), "P1".to_string());
    properties.insert("status".to_string(), "doing".to_string());
    let note = NoteRecord {
        abs_path: PathBuf::from("/v/a.md"),
        rel_path: PathBuf::from("a.md"),
        title: "A".to_string(),
        text: "# A\n".to_string(),
        collection: None,
        tags: vec!["期末".to_string()],
        properties,
        mtime_ms: 0,
        triggers: Vec::new(),
        required_inputs: Vec::new(),
    };
    assert_eq!(
        note_meta(crate::language::Language::Chinese, &note, 3_600_000),
        "#期末 · priority=P1 status=doing · 1h"
    );
}

fn type_chars(app: &mut App, text: &str) {
    for ch in text.chars() {
        app.handle_key(key(KeyCode::Char(ch)));
    }
}

#[test]
fn search_input_runs_vault_search_and_esc_returns_to_list() {
    let (_dir, mut app) = make_app();
    app.handle_key(key(KeyCode::Char('/')));
    assert!(app.search_input.is_some());
    type_chars(&mut app, "正文");
    app.handle_key(key(KeyCode::Enter));
    assert!(app.search_input.is_none());
    let search = app.search.as_ref().unwrap();
    assert_eq!(search.query, "正文");
    assert_eq!(search.hits.len(), 1);
    assert_eq!(search.hits[0].title, "A");
    assert_eq!(search.hits[0].matches[0].line, 5);

    // Enter opens the reader and remembers the first matched line.
    app.handle_key(key(KeyCode::Enter));
    assert_eq!(app.reader.as_ref().unwrap().pending_line, Some(5));
    // Esc from the reader returns to the search results.
    app.handle_key(key(KeyCode::Esc));
    assert!(app.reader.is_none());
    assert!(app.search.is_some());
    // Esc again closes the results and returns to the original list.
    app.handle_key(key(KeyCode::Esc));
    assert!(app.search.is_none());
    assert!(app.status.is_empty());
}

#[test]
fn search_input_rejects_empty_query_and_empty_results_stay_browsable() {
    let (_dir, mut app) = make_app();
    app.handle_key(key(KeyCode::Char('/')));
    type_chars(&mut app, "   ");
    app.handle_key(key(KeyCode::Enter));
    assert!(app.search.is_none());
    assert!(app
        .search_input
        .as_ref()
        .unwrap()
        .message
        .contains("不能为空"));
    app.handle_key(key(KeyCode::Esc));
    assert!(app.search_input.is_none());

    app.handle_key(key(KeyCode::Char('/')));
    type_chars(&mut app, "不存在的词");
    app.handle_key(key(KeyCode::Enter));
    let search = app.search.as_ref().unwrap();
    assert!(search.hits.is_empty());
    // Navigation and Enter on an empty result list are no-ops.
    app.handle_key(key(KeyCode::Char('j')));
    app.handle_key(key(KeyCode::Enter));
    assert!(app.reader.is_none());
    assert!(app.search.is_some());
}

#[test]
fn search_results_navigate_edit_and_reopen_query() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("vault");
    fs::create_dir_all(&root).unwrap();
    fs::write(root.join(".notee"), "").unwrap();
    fs::write(root.join("x.md"), "# X\n关键词 一\n").unwrap();
    fs::write(root.join("y.md"), "# Y\n关键词 二\n").unwrap();
    let vault = Vault::load(&root).unwrap();
    let mut app = App::new(Default::default(), root.clone(), vault);

    app.handle_key(key(KeyCode::Char('/')));
    type_chars(&mut app, "关键词");
    app.handle_key(key(KeyCode::Enter));
    let search = app.search.as_ref().unwrap();
    assert_eq!(search.hits.len(), 2);
    assert_eq!(search.hits[0].rel_path, "x.md");
    app.handle_key(key(KeyCode::Char('j')));
    assert_eq!(app.search.as_ref().unwrap().selected, 1);
    match app.handle_key(key(KeyCode::Char('e'))) {
        Action::Edit(path) => assert_eq!(path, root.join("y.md")),
        other => panic!("expected Edit, got {}", matches!(other, Action::None)),
    }

    // `/` reopens the input prefilled with the previous query.
    app.handle_key(key(KeyCode::Char('/')));
    assert_eq!(app.search_input.as_ref().unwrap().query, "关键词");
    assert!(app.search.is_none());
    app.handle_key(key(KeyCode::Esc));
    assert!(app.search_input.is_none());
    assert!(app.search.is_none());
}

#[test]
fn reader_scrolls_to_pending_hit_line() {
    let text = (1..=20)
        .map(|line| format!("第 {line} 行"))
        .collect::<Vec<_>>()
        .join("\n");
    let mut reader =
        ReaderState::new(PathBuf::from("/v/a.md"), "A".to_string(), text).at_line(Some(15));
    reader.ensure_layout(40);
    reader.apply_pending_line();
    assert_eq!(reader.pending_line, None);
    assert!(reader.scroll > 0);
    let layout = reader.layout.as_ref().unwrap();
    let first_visible = &layout.rows[reader.scroll];
    assert!(first_visible.line <= 15);
    assert!(first_visible.line >= 14);
}

#[test]
fn remapped_actions_follow_views_but_leave_text_alone() {
    let (_dir, mut app) = make_app();
    app.prefs = std::rc::Rc::new(
        toml::from_str("[keys]\nedit='o'\nsearch='s'\nquit='x'\nnew_note='b'").unwrap(),
    );
    let press = |app: &mut App, c| app.handle_key(key(KeyCode::Char(c)));
    assert!(matches!(press(&mut app, 'e'), Action::None));
    assert!(matches!(press(&mut app, 'o'), Action::Edit(_)));
    press(&mut app, 'b');
    for c in "osxb".chars() {
        press(&mut app, c);
    }
    assert_eq!(app.note_input.as_ref().unwrap().title, "osxb");
    app.handle_key(key(KeyCode::Esc));
    press(&mut app, 's');
    press(&mut app, 'A');
    app.handle_key(key(KeyCode::Enter));
    assert!(app.search.is_some());
    assert!(matches!(press(&mut app, 'o'), Action::Edit(_)));
    app.handle_key(key(KeyCode::Enter));
    assert!(app.reader.is_some());
    assert!(matches!(press(&mut app, 'o'), Action::Edit(_)));
    press(&mut app, 'x');
    assert!(app.reader.is_none());
    press(&mut app, 'x');
    assert!(app.search.is_none());
    assert!(matches!(press(&mut app, 'q'), Action::None));
    assert!(matches!(press(&mut app, 'x'), Action::Quit));
}

#[test]
fn customized_picker_renders_help_and_theme_and_accepts_swapped_keys() {
    use ratatui::{backend::TestBackend, style::Color, Terminal};
    let prefs = toml::from_str(
        "[keys]\nquit='a'\nadd_workspace='q'\n[theme]\naccent='#123AbC'\npopup_bg='#112233'",
    )
    .unwrap();
    let mut picker = PickerState::new(std::rc::Rc::new(prefs), vec![], false);
    let mut term = Terminal::new(TestBackend::new(100, 20)).unwrap();
    term.draw(|f| picker.render(f)).unwrap();
    let buf = term.backend().buffer();
    let text = screen_text(buf);
    assert!(text.contains("q 新建/添加工作区") && text.contains("a 退出"));
    assert!(buf
        .content()
        .iter()
        .any(|c| c.fg == Color::Rgb(0x12, 0x3a, 0xbc)));
    picker.handle_key(key(KeyCode::Char('q')));
    picker.handle_key(key(KeyCode::Char('a')));
    assert_eq!(picker.adding.as_ref().unwrap().path, "a");
    term.draw(|f| picker.render(f)).unwrap();
    assert!(term
        .backend()
        .buffer()
        .content()
        .iter()
        .any(|c| c.bg == Color::Rgb(17, 34, 51)));
    picker.handle_key(key(KeyCode::Esc));
    assert!(matches!(
        picker.handle_key(key(KeyCode::Char('a'))),
        PickerAction::Quit
    ));
}

#[test]
fn reject_invalid_key_and_theme_overrides() {
    for bad in [
        "keys.edit='j'",
        "keys.edit='ab'",
        "keys.edit=' '",
        "keys.edit='\u{200b}'",
        "keys.typo='z'",
        "theme.accent='#１２'",
        "theme.accent='#+12345'",
        "theme.bogus='#000000'",
    ] {
        assert!(
            toml::from_str::<crate::settings::Tui>(bad).is_err(),
            "{bad}"
        );
    }
}

#[test]
fn structured_search_retries_and_reapplies_filters_after_edit() {
    let (_dir, mut app) = make_app();
    let path = app.root.join("a.md");
    let note =
        "@property collection=\"概念\" tag=\"工作\" project=\"NoteE\" owner=\"小 王\"\n# A\n正文\n";
    fs::write(&path, note).unwrap();
    app.reload_after_edit();
    let query = r#"collection:概念 tag:工作 project:NoteE owner:"小 王""#;
    type_chars(&mut app, "/");
    type_chars(&mut app, query.trim_end_matches('"'));
    app.handle_key(key(KeyCode::Enter));
    assert!(app
        .search_input
        .as_ref()
        .unwrap()
        .message
        .contains("双引号"));
    type_chars(&mut app, "\"");
    app.handle_key(key(KeyCode::Enter));
    let state = app.search.as_ref().unwrap();
    assert_eq!(state.hits.len(), 1);
    assert_eq!(state.hits[0].title, "A");
    app.handle_key(key(KeyCode::Enter));
    assert_eq!(app.reader.as_ref().unwrap().pending_line, None);
    assert_eq!(app.reader.as_ref().unwrap().scroll, 0);
    app.handle_key(key(KeyCode::Esc));
    type_chars(&mut app, "/ 正文");
    app.handle_key(key(KeyCode::Enter));
    assert_eq!(app.search.as_ref().unwrap().hits[0].matches[0].line, 3);
    fs::write(&path, note.replace("NoteE", "Other")).unwrap();
    app.reload_after_edit();
    let state = app.search.as_ref().unwrap();
    assert_eq!(state.query, format!("{query} 正文"));
    assert!(state.hits.is_empty());
}

#[test]
fn search_empty_property_is_distinct_from_missing_property() {
    let (_dir, mut app) = make_app();
    fs::write(app.root.join("a.md"), "@property owner=\"\"\n# A\n").unwrap();
    app.reload_after_edit();
    type_chars(&mut app, r#"/owner:"""#);
    app.handle_key(key(KeyCode::Enter));
    let hits = &app.search.as_ref().unwrap().hits;
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].rel_path, "a.md");
}

fn reader_app(text: &str) -> (tempfile::TempDir, App) {
    let (dir, mut app) = make_app();
    let path = app.root.join("c.md");
    fs::write(&path, text).unwrap();
    app.reader = Some(ReaderState::new(path, "C".into(), text.into()));
    (dir, app)
}

fn run_frame(app: &mut App, cols: u16) -> String {
    use ratatui::{backend::TestBackend, Terminal};
    let mut term = Terminal::new(TestBackend::new(cols, 16)).unwrap();
    term.draw(|f| app.render(f)).unwrap();
    screen_text(term.backend().buffer())
}

fn screen_text(buf: &ratatui::buffer::Buffer) -> String {
    let mut text = String::new();
    for row in buf.content().chunks(buf.area.width as usize) {
        let mut x = 0;
        while x < row.len() {
            let symbol = row[x].symbol();
            text.push_str(symbol);
            x += width(symbol).max(1);
        }
    }
    text
}

fn wait_result(app: &mut App) -> String {
    for _ in 0..200 {
        let frame = run_frame(app, 95);
        if frame.contains(app.prefs.language.text("运行结果", "Run result")) {
            return frame;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    panic!("missing result");
}

#[test]
fn reader_run_requires_visible_confirmation_and_checks_source() {
    let (_dir, mut app) = reader_app("@py\nprint(1)\n@end\n");
    let press = |app: &mut App, c| app.handle_key(key(KeyCode::Char(c)));
    press(&mut app, 'R');
    run_frame(&mut app, 16);
    press(&mut app, 'y');
    assert!(run_frame(&mut app, 95).contains("y 确认运行"));
    app.handle_key(key(KeyCode::Esc));
    assert!(app.reader.as_ref().unwrap().run.is_none());
    press(&mut app, 'R');
    run_frame(&mut app, 95);
    fs::write(app.root.join("c.md"), "@py\nprint(2)\n@end\n").unwrap();
    press(&mut app, 'y');
    assert!(wait_result(&mut app).contains("笔记已变化"));
    assert!(!app.root.join(".state/history.jsonl").exists());
    app.handle_key(key(KeyCode::Esc));
    assert!(app.reader.unwrap().text.contains("print(2)"));
}

#[test]
fn reader_run_inputs_output_and_single_execution() {
    let (_dir, mut app) = reader_app("@input name\n@input suffix=\"ok\"\n@output result.md\n@py\nprint(name, suffix)\nfor i in range(40): print(i)\n@end\n");
    std::rc::Rc::get_mut(&mut app.prefs).unwrap().timeout = Some(2.);
    app.handle_key(key(KeyCode::Char('R')));
    app.handle_key(key(KeyCode::Enter));
    assert!(run_frame(&mut app, 95).contains("必填"));
    for c in "qy王".chars() {
        app.handle_key(key(KeyCode::Char(c)));
    }
    app.handle_key(key(KeyCode::Enter));
    app.handle_key(key(KeyCode::Char('!')));
    app.handle_key(key(KeyCode::Enter));
    assert!(run_frame(&mut app, 95).contains("写入或覆盖"));
    for c in "yyRq".chars() {
        app.handle_key(key(KeyCode::Char(c)));
    }
    assert!(wait_result(&mut app).contains("qy王 ok!"));
    app.handle_key(key(KeyCode::Char('G')));
    assert!(run_frame(&mut app, 95).contains("39"));
    assert!(fs::read_to_string(app.root.join("result.md"))
        .unwrap()
        .starts_with("qy王 ok!"));
    assert_eq!(
        fs::read_to_string(app.root.join(".state/history.jsonl"))
            .unwrap()
            .lines()
            .count(),
        1
    );
}

#[test]
fn reader_run_key_preserves_existing_bindings() {
    let (_dir, mut app) = reader_app("@py\npass\n@end\n");
    app.prefs = std::rc::Rc::new(toml::from_str("[keys]\nedit='R'").unwrap());
    assert!(app.prefs.keys.run_key().is_none());
    assert!(matches!(
        app.handle_key(key(KeyCode::Char('R'))),
        Action::Edit(_)
    ));
    app.prefs = std::rc::Rc::new(toml::from_str("[keys]\nedit='R'\nrun='o'").unwrap());
    app.handle_key(key(KeyCode::Char('o')));
    assert!(run_frame(&mut app, 95).contains("确认运行"));
}

#[test]
fn reader_paste_never_targets_confirmation() {
    let (_dir, mut app) = reader_app("@input who\n@py\nprint(who)\n@end\n");
    assert!(app.paste_target().is_none());
    app.handle_key(key(KeyCode::Char('R')));
    app.paste_target().unwrap().push_str("abc yes");
    assert!(!app.awaiting_run_prompt());
    app.handle_key(key(KeyCode::Enter));
    assert!(app.awaiting_run_prompt());
    assert!(app.paste_target().is_none());
    run_frame(&mut app, 95);
    assert!(!app.awaiting_run_prompt());
    assert!(app.paste_target().is_none());
}

#[test]
fn paste_clears_stale_validation_errors() {
    for action in ['/', 'c', 'n'] {
        let (_dir, mut app) = make_app();
        app.handle_key(key(KeyCode::Char(action)));
        app.handle_key(key(KeyCode::Enter));
        let message = |app: &App| match action {
            '/' => app.search_input.as_ref().unwrap().message.clone(),
            'c' => app.collection_input.as_ref().unwrap().message.clone(),
            _ => app.note_input.as_ref().unwrap().message.clone(),
        };
        assert!(!message(&app).is_empty());
        app.paste_target().unwrap().push_str("Alpha");
        assert!(message(&app).is_empty());
    }
}

#[test]
fn agenda_filters_across_collections_and_rolls_over_at_midnight() {
    let (_dir, mut app) = make_app();
    for (title, props) in [
        ("old", "status=todo due=2024-02-28"),
        ("now", "status=doing due=2024-02-29 collection=work"),
        ("next", "status=todo due=2024-03-01"),
        ("invalid", "status=todo due=1900-02-29"),
        ("missing", "status=todo"),
        ("done", "status=done due=2024-02-28"),
        ("other", "status=draft due=2024-02-28"),
        ("plain", "due=2024-02-28"),
    ] {
        fs::write(
            app.root.join(format!("{title}.md")),
            format!("@property {props}\n# {title}\n"),
        )
        .unwrap();
    }
    app.reload_after_edit();
    app.handle_key(key(KeyCode::Char('A')));
    let titles = |a: &App| {
        a.visible
            .iter()
            .map(|&i| a.vault.notes()[i].title.clone())
            .collect::<Vec<_>>()
    };
    app.update_agenda_date("2024-02-29".into());
    assert_eq!(titles(&app), ["old", "now"]);
    app.handle_key(key(KeyCode::Down));
    app.update_agenda_date("2024-03-01".into());
    assert_eq!(titles(&app), ["old", "now", "next"]);
    assert_eq!(app.selected_note().unwrap().title, "now");
    app.handle_key(key(KeyCode::Right));
    assert_eq!(titles(&app), ["old", "now", "next", "invalid", "missing"]);
    let screen = run_frame(&mut app, 74);
    assert!(screen.contains("全部待办"));
    app.handle_key(key(KeyCode::Char('G')));
    assert!(run_frame(&mut app, 74).contains("无日期"));
    app.handle_key(key(KeyCode::Up));
    assert!(run_frame(&mut app, 74).contains("日期无效"));
}

#[test]
fn agenda_reader_edit_and_back_keep_original_collection() {
    let (_dir, mut app) = make_app();
    let path = app.root.join("task.md");
    fs::write(
        &path,
        "@property collection=work status=todo due=2000-01-01\n# Task",
    )
    .unwrap();
    app.reload_after_edit();
    app.restore_collection(Some("概念"));
    let original = app.selected_note().unwrap().abs_path.clone();
    app.handle_key(key(KeyCode::Char('A')));
    assert!(run_frame(&mut app, 66).contains("逾期"));
    app.handle_key(key(KeyCode::Enter));
    assert_eq!(app.reader.as_ref().unwrap().path, path);
    assert!(matches!(app.handle_key(key(KeyCode::Char('e'))),Action::Edit(p) if p==path));
    fs::write(
        &path,
        "@property collection=work status=done due=2000-01-01\n# Task",
    )
    .unwrap();
    app.reload_after_edit();
    app.handle_key(key(KeyCode::Esc));
    assert!(app.visible.is_empty());
    assert!(run_frame(&mut app, 66).contains("没有逾期"));
    app.handle_key(key(KeyCode::Char('n')));
    assert!(app.note_input.is_none());
    app.handle_key(key(KeyCode::Esc));
    assert_eq!(app.selected_note().unwrap().abs_path, original);
}

#[test]
fn agenda_key_preserves_legacy_binding() {
    let (_dir, mut app) = make_app();
    app.prefs = std::rc::Rc::new(toml::from_str("[keys]\nedit='A'").unwrap());
    assert!(!run_frame(&mut app, 100).contains("A 今日"));
    assert!(matches!(
        app.handle_key(key(KeyCode::Char('A'))),
        Action::Edit(_)
    ));
    app.prefs = std::rc::Rc::new(toml::from_str("[keys]\nedit='A'\nagenda='x'").unwrap());
    assert!(run_frame(&mut app, 100).contains("x 今日"));
    app.handle_key(key(KeyCode::Char('x')));
    assert!(app.agenda.is_some());
}

#[test]
fn english_ui_preserves_collection_keys_and_note_content() {
    use crate::language::Language::English;
    let (_dir, root) = temp_vault();
    fs::write(
        root.join("inbox.md"),
        "@property collection=Inbox status=todo due=2000-01-01\n# 原标题\n",
    )
    .unwrap();
    let prefs = crate::settings::Tui {
        language: English,
        ..Default::default()
    };
    let mut app = App::new(prefs.into(), root.clone(), Vault::load(&root).unwrap());
    app.restore_collection(Some("Inbox"));
    let list = run_frame(&mut app, 80);
    for label in ["Inbox", "[Inbox]", "原标题", "Agenda", "Quit"] {
        assert!(list.contains(label), "{list}");
    }
    assert_eq!(app.current_collection_key(), "Inbox");
    type_chars(&mut app, "A");
    let today = run_frame(&mut app, 80);
    assert!(
        today.contains("[Today]") && today.contains("Overdue"),
        "{today}"
    );
    app.handle_key(key(KeyCode::Esc));
    type_chars(&mut app, "/project:");
    app.handle_key(key(KeyCode::Enter));
    assert!(run_frame(&mut app, 80).contains("Missing value for project"));
    app.handle_key(key(KeyCode::Esc));
    app.handle_key(key(KeyCode::Enter));
    assert!(run_frame(&mut app, 80).contains("原标题"));
    type_chars(&mut app, "R");
    assert!(run_frame(&mut app, 80).contains("no @py block"));
}

#[test]
fn english_run_confirmation_keeps_safety_details() {
    let (_dir, mut app) = reader_app("@py\nprint(1)\n@end\n");
    std::rc::Rc::get_mut(&mut app.prefs).unwrap().language = crate::language::Language::English;
    type_chars(&mut app, "R");
    assert!(run_frame(&mut app, 22).contains("Enlarge terminal"));
    type_chars(&mut app, "y");
    let confirm = run_frame(&mut app, 100);
    assert!(
        confirm.contains("without a sandbox") && confirm.contains("y Run"),
        "{confirm}"
    );
}

#[test]
fn english_inbox_avoids_user_collection_names() {
    let (_dir, root) = temp_vault();
    for name in ["[Inbox]", "[[Inbox]]"] {
        notee_core::add_declared_collection(&root, name).unwrap();
    }
    let prefs = crate::settings::Tui {
        language: crate::language::Language::English,
        ..Default::default()
    };
    let mut app = App::new(prefs.into(), root.clone(), Vault::load(&root).unwrap());
    app.restore_collection(Some(""));
    assert_eq!(app.current_collection_key(), "");
    assert!(app.default_list_status().contains("[[[Inbox]]]"));
    app.restore_collection(Some("[Inbox]"));
    assert_eq!(app.current_collection_key(), "[Inbox]");
    assert!(app.visible.is_empty());
}

#[test]
fn english_input_warning_fits_small_terminals() {
    let (_dir, mut app) = reader_app("@input name\n@py\nprint(name)\n@end\n");
    std::rc::Rc::get_mut(&mut app.prefs).unwrap().language = crate::language::Language::English;
    type_chars(&mut app, "R");
    let prompt = run_frame(&mut app, 40);
    assert!(
        prompt.contains("No passwords. Inputs are saved in"),
        "{prompt}"
    );
    assert!(prompt.contains(".state."), "{prompt}");
}

#[test]
fn english_narrow_footers_keep_core_actions() {
    let (_dir, mut app) = make_app();
    std::rc::Rc::get_mut(&mut app.prefs).unwrap().language = crate::language::Language::English;
    let list = run_frame(&mut app, 40);
    for action in ["Search", "Edit", "New", "Quit"] {
        assert!(
            list.contains(action),
            "missing {action} in list footer: {list}"
        );
    }

    let (_reader_dir, mut reader) = reader_app("@py\nprint(1)\n@end\n");
    std::rc::Rc::get_mut(&mut reader.prefs).unwrap().language = crate::language::Language::English;
    let reading = run_frame(&mut reader, 40);
    for action in ["Scroll", "Edit", "Run", "List"] {
        assert!(
            reading.contains(action),
            "missing {action} in reader footer: {reading}"
        );
    }

    type_chars(&mut app, "/A");
    app.handle_key(key(KeyCode::Enter));
    let search = run_frame(&mut app, 40);
    for action in ["Select", "Read", "Edit", "Back"] {
        assert!(
            search.contains(action),
            "missing {action} in search footer: {search}"
        );
    }
}

#[test]
fn trigger_picker_uses_compact_title_on_narrow_terminals() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("vault");
    fs::create_dir_all(&root).unwrap();
    fs::write(root.join(".notee"), "").unwrap();
    fs::write(
        root.join("a.md"),
        "# Note A\n@trigger every day 08:00\n@py\nprint(1)\n@end\n",
    )
    .unwrap();
    fs::write(
        root.join("b.md"),
        "# Note B\n@input who\n@trigger cron=\"* * * * *\"\n@py\nprint(who)\n@end\n",
    )
    .unwrap();
    let vault = Vault::load(&root).unwrap();
    let mut app = App::new(Default::default(), root, vault);
    std::rc::Rc::get_mut(&mut app.prefs).unwrap().language = crate::language::Language::English;
    app.handle_key(key(KeyCode::Char('t')));
    let screen = run_frame(&mut app, 60);
    assert!(
        screen.contains("Triggers · j/k Select · Enter Open · Esc Close"),
        "{screen}"
    );
    assert!(screen.contains("Enter Open") && screen.contains("Esc Close"));
}

#[test]
fn reader_run_uses_ui_language_for_parse_errors() {
    use crate::language::Language;
    for (language, prefix) in [
        (Language::English, "L2: invalid time"),
        (Language::Chinese, "L2: 无效时间"),
    ] {
        let (_dir, mut app) = reader_app("# 🙂\r\n@trigger at 25:99\r\n@unknown\r\n");
        std::rc::Rc::get_mut(&mut app.prefs).unwrap().language = language;
        app.handle_key(key(KeyCode::Char('R')));
        assert!(app.status.starts_with(prefix), "{}", app.status);
        assert!(app.reader.unwrap().run.is_none());
    }
}

#[test]
fn english_reader_rechecks_source_before_running() {
    for (replacement, expected) in [
        (
            "@py\nprint(2)\n@end\n",
            "Note changed. Review it again before running.",
        ),
        ("@trigger at 25:99\n", "invalid time `25:99`"),
    ] {
        let (_dir, mut app) = reader_app("@py\nprint(1)\n@end\n");
        std::rc::Rc::get_mut(&mut app.prefs).unwrap().language = crate::language::Language::English;
        app.handle_key(key(KeyCode::Char('R')));
        run_frame(&mut app, 95);
        fs::write(app.root.join("c.md"), replacement).unwrap();
        app.handle_key(key(KeyCode::Char('y')));
        let result = wait_result(&mut app);
        assert!(result.contains(expected), "{result}");
        assert!(!app.root.join(".state/history.jsonl").exists());
    }
}

#[test]
fn preview_is_plain_text_and_belongs_only_to_the_current_reader() {
    let source = format!(
        "# C\n{}@py\nprint('[[not a link]]', 6 * 7)\n@end\n",
        "line\n".repeat(25)
    );
    let (_dir, mut app) = reader_app(&source);
    let path = app.root.join("c.md");
    notee_core::run_note(
        &path,
        &notee_core::RunOptions {
            root: app.root.clone(),
            python: "python3".into(),
            timeout: std::time::Duration::from_secs(3),
            inputs: Default::default(),
            trigger: None,
        },
    )
    .unwrap();
    assert!(run_frame(&mut app, 100).contains("Enter 查看预览"));
    app.handle_key(key(KeyCode::Enter));
    let wait_for = |app: &mut App, expected: &str| {
        for _ in 0..200 {
            let screen = run_frame(app, 100);
            if screen.contains(expected) {
                assert!(screen.contains("[[not a link]] 42"));
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        panic!("missing {expected}");
    };
    wait_for(&mut app, "已记录的输入未变");
    let reader = app.reader.as_ref().unwrap();
    let rows = &reader.layout.as_ref().unwrap().rows;
    assert!(rows.last().unwrap().pieces.iter().all(|p| p.link.is_none()));
    fs::write(&path, source.replace("line", "changed")).unwrap();
    app.handle_key(key(KeyCode::Char('r')));
    wait_for(&mut app, "阅读内容与磁盘不一致");
    app.reader = Some(ReaderState::new(
        app.root.join("b.md"),
        "B".into(),
        "# B".into(),
    ));
    assert!(!run_frame(&mut app, 100).contains("结果预览"));
    assert_eq!(
        fs::read_to_string(app.root.join(".state/history.jsonl"))
            .unwrap()
            .lines()
            .count(),
        1
    );
}

#[test]
fn reader_confirms_dependency_paths_and_rechecks_them_before_running() {
    let (_dir, mut app) =
        reader_app("@depends data = [[Stock]]\n@py\nprint(data['title'])\n@end\n");
    fs::write(app.root.join("a.md"), "# Stock").unwrap();
    let press = |app: &mut App, c| app.handle_key(key(KeyCode::Char(c)));
    press(&mut app, 'R');
    let frame = run_frame(&mut app, 95);
    assert!(
        frame.contains("@depends data = [[Stock]]")
            && frame.contains("a.md")
            && frame.contains("待确认"),
        "{frame}"
    );
    fs::write(app.root.join("Stock.md"), "# New item").unwrap();
    press(&mut app, 'y');
    let error = wait_result(&mut app);
    assert!(
        error.contains("Stock.md") && error.contains("a.md"),
        "{error}"
    );
    assert!(!app.root.join(".state/history.jsonl").exists());
    app.handle_key(key(KeyCode::Esc));
    press(&mut app, 'R');
    assert!(run_frame(&mut app, 95).contains("Stock.md"));
    press(&mut app, 'y');
    assert!(wait_result(&mut app).contains("New item"));
    app.handle_key(key(KeyCode::Esc));
    press(&mut app, 'R');
    assert!(!run_frame(&mut app, 95).contains("待确认"));
}

#[test]
fn long_dependency_review_requires_every_page_before_confirming() {
    let mut source = String::new();
    for i in 0..22 {
        source.push_str(&format!("@depends item{i} = [[item{i}]]\n"));
    }
    source.push_str("@py\nprint('done')\n@end\n");
    let (_dir, mut app) = reader_app(&source);
    for i in 0..22 {
        fs::write(app.root.join(format!("item{i}.md")), "data").unwrap();
    }
    app.handle_key(key(KeyCode::Char('R')));
    let first = run_frame(&mut app, 95);
    assert!(
        first.contains("Enter 继续") && first.contains("item0.md"),
        "{first}"
    );
    app.handle_key(key(KeyCode::Char('y')));
    assert!(run_frame(&mut app, 95).contains("Enter 继续"));
    app.handle_key(key(KeyCode::Enter));
    app.handle_key(key(KeyCode::Char('y')));
    assert!(!app.root.join(".state/history.jsonl").exists());
    let last = run_frame(&mut app, 95);
    assert!(
        last.contains("y 确认运行") && last.contains("item21.md"),
        "{last}"
    );
    app.handle_key(key(KeyCode::Char('y')));
    assert!(wait_result(&mut app).contains("done"));
}

fn reports_frame(app: &mut App, cols: u16) -> String {
    for _ in 0..300 {
        let frame = run_frame(app, cols);
        if !app.reports.as_ref().unwrap().pending() {
            return frame;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    panic!("report check timed out");
}

#[test]
fn reports_check_saved_dependencies_and_queries_without_running() {
    let (_dir, mut app) = make_app();
    let root = app.root.clone();
    let opts = notee_core::RunOptions {
        root: root.clone(),
        python: "python3".into(),
        timeout: std::time::Duration::from_secs(3),
        inputs: Default::default(),
        trigger: None,
    };
    let original = fs::read_to_string(root.join("a.md")).unwrap();
    let report = root.join("余额.md");
    fs::write(
        &report,
        "@depends budget = [[a]]\n@py\nopen('ran','w').close()\n@end\n",
    )
    .unwrap();
    notee_core::exec::run_bound_note_in(
        &report,
        &opts,
        &[("budget".into(), "a.md".into())].into(),
        None,
        app.prefs.language,
    )
    .unwrap();
    fs::remove_file(root.join("ran")).unwrap();
    let query = root.join("query.md");
    fs::write(
        &query,
        "@query items = collection=\"概念\"\n@py\nprint(len(items))\n@end\n",
    )
    .unwrap();
    notee_core::run_note(&query, &opts).unwrap();
    let history = root.join(".state/history.jsonl");
    let before = fs::read(&history).unwrap();
    let selected = app.selected_note().unwrap().abs_path.clone();
    type_chars(&mut app, "P");
    assert!(reports_frame(&mut app, 80).contains("没有需要处理的报告"));
    fs::write(root.join("a.md"), format!("{original}\n120")).unwrap();
    type_chars(&mut app, "r");
    let frame = reports_frame(&mut app, 100);
    for label in [
        "已过期 2",
        "余额.md",
        "@depends budget",
        "@query items",
        "a.md",
    ] {
        assert!(frame.contains(label), "{frame}");
    }
    type_chars(&mut app, "G");
    app.handle_key(key(KeyCode::Enter));
    assert_eq!(app.reader.as_ref().unwrap().path, report);
    app.handle_key(key(KeyCode::Esc));
    assert!(run_frame(&mut app, 40).contains("› 余额.md"));
    fs::remove_file(root.join("a.md")).unwrap();
    type_chars(&mut app, "r");
    let frame = reports_frame(&mut app, 90);
    assert!(
        frame.contains("依赖不可用") && frame.contains("已过期 1"),
        "{frame}"
    );
    fs::write(root.join("a.md"), original).unwrap();
    type_chars(&mut app, "r");
    assert!(reports_frame(&mut app, 80).contains("没有需要处理的报告"));
    app.handle_key(key(KeyCode::Esc));
    assert!(app.reports.is_none());
    assert_eq!(app.selected_note().unwrap().abs_path, selected);
    assert!(!root.join("ran").exists());
    assert_eq!(fs::read(history).unwrap(), before);
}

#[test]
fn reports_separate_failures_and_missing_inputs_and_reject_incomplete_scans() {
    let (_dir, mut app) = make_app();
    std::rc::Rc::get_mut(&mut app.prefs).unwrap().language = crate::language::Language::English;
    let mut opts = notee_core::RunOptions {
        root: app.root.clone(),
        python: "python3".into(),
        timeout: std::time::Duration::from_secs(3),
        inputs: Default::default(),
        trigger: None,
    };
    let failed = app.root.join("failed.md");
    fs::write(&failed, "@py\nraise ValueError()\n@end\n").unwrap();
    notee_core::run_note(&failed, &opts).unwrap();
    let input = app.root.join("input.md");
    fs::write(&input, "@input amount\n@py\nprint(amount)\n@end\n").unwrap();
    opts.inputs.insert("amount".into(), "12".into());
    notee_core::run_note(&input, &opts).unwrap();
    type_chars(&mut app, "PqP");
    let frame = reports_frame(&mut app, 40);
    for label in [
        "Stale 0",
        "Review 2",
        "Last run failed",
        "Not verified",
        "Esc Back",
    ] {
        assert!(frame.contains(label), "{frame}");
    }
    fs::remove_file(failed).unwrap();
    app.handle_key(key(KeyCode::Enter));
    assert!(run_frame(&mut app, 80).contains("Cannot open report"));
    fs::write(app.root.join("broken.md"), "@py\n").unwrap();
    type_chars(&mut app, "r");
    let frame = reports_frame(&mut app, 90);
    assert!(
        frame.contains("Incomplete vault scan") && !frame.contains("Stale 0"),
        "{frame}"
    );
}

#[test]
fn reports_key_respects_existing_bindings() {
    let (_dir, mut app) = make_app();
    app.prefs = std::rc::Rc::new(toml::from_str("[keys]\nedit='P'").unwrap());
    assert!(!run_frame(&mut app, 100).contains("P 报告"));
    assert!(matches!(
        app.handle_key(key(KeyCode::Char('P'))),
        Action::Edit(_)
    ));
    app.prefs =
        std::rc::Rc::new(toml::from_str("[keys]\nedit='P'\nreports='x'\nrefresh='z'").unwrap());
    assert!(run_frame(&mut app, 80).contains("x 报告"));
    type_chars(&mut app, "x");
    assert!(reports_frame(&mut app, 40).contains("z 刷新"));
}
