use std::collections::BTreeSet;

use serde_json::{json, Value};

use super::*;

#[test]
fn virtual_doc_flattens_blocks_and_injects_variables() {
    let source = "@property collection=\"学习\"\n# T\n\n@input greeting=\"hi\"\n@query todos = collection=\"学习\"\n\n@py\nprint(greeting)\n@end\n\nx\n";
    let doc = build_virtual(source);
    assert_eq!(doc.line_count, 11);
    assert_eq!(doc.code_lines, BTreeSet::from([7]));
    assert_eq!(doc.header_lines, 22);
    let lines: Vec<&str> = doc.text.split('\n').collect();
    assert_eq!(
        lines.len(),
        doc.header_lines as usize + doc.line_count as usize
    );
    assert_eq!(lines[17], "__name__: str = \"__main__\"");
    assert_eq!(lines[18], "__file__: str = \"\"");
    assert!(lines[19].starts_with("__note__: _NoteeNote = {"));
    assert_eq!(lines[20], "greeting: str = str()");
    assert_eq!(lines[21], "todos: list[_NoteeQueryNote] = []");
    assert!(doc.text.contains("class _NoteeNote(TypedDict):"));
    assert!(doc.text.contains("class _NoteeQueryNote(TypedDict):"));
    assert!(doc.text.contains("properties: dict[str, str]"));
    assert_eq!(lines[22 + 7], "print(greeting)");
    assert_eq!(lines[22 + 2], "");
    assert_eq!(lines[22 + 6], "");
    assert_eq!(lines[22 + 8], "");
}

#[test]
fn virtual_doc_ignores_fences_and_includes_unclosed_py_block() {
    let source = "@py\nprint(greeting)\n@end\n\n```md\n@py\nprint('fenced')\n```\n\n@input greeting\n@py\nunclosed = greeting\n";
    let doc = build_virtual(source);
    assert_eq!(doc.code_lines, BTreeSet::from([1, 11]));
    let lines: Vec<&str> = doc.text.split('\n').collect();
    let offset = doc.header_lines as usize;
    assert_eq!(lines[offset + 1], "print(greeting)");
    assert_eq!(lines[offset + 6], "");
    assert_eq!(lines[offset + 11], "unclosed = greeting");
    // _NoteeNote is always injected for __note__; _NoteeQueryNote needs @query.
    assert!(doc.text.contains("class _NoteeNote(TypedDict):"));
    assert!(doc.text.contains("__note__: _NoteeNote ="));
    assert!(!doc.text.contains("_NoteeQueryNote"));
    assert!(doc.text.contains("greeting: str = str()"));
}

#[test]
fn translations_map_positions_ranges_uris_and_diagnostics() {
    let source = "@py\nprint(greeting)\n@end\n";
    let virtual_doc = build_virtual(source);
    assert_eq!(virtual_doc.header_lines, 12);
    let map = DocMap::new("file:///v/doc.md", "file:///v/doc.md.py", &virtual_doc);
    assert_eq!(map.to_python_position(1, 5), Some((13, 5)));
    assert_eq!(map.to_python_position(0, 0), None);
    assert_eq!(map.to_python_position(2, 0), None);

    let hover = translate_hover(
        json!({
            "contents": {"kind": "markdown", "value": "str"},
            "range": {"start": {"line": 13, "character": 1}, "end": {"line": 13, "character": 4}}
        }),
        &map,
    );
    assert_eq!(
        hover["range"],
        json!({"start": {"line": 1, "character": 1}, "end": {"line": 1, "character": 4}})
    );
    // A range in the injected header is dropped.
    let header_hover = translate_hover(
        json!({
            "contents": {"kind": "markdown", "value": "str"},
            "range": {"start": {"line": 0, "character": 0}, "end": {"line": 0, "character": 3}}
        }),
        &map,
    );
    assert!(header_hover.get("range").is_none());

    let definition = translate_definition(
        json!([
            {"uri": "file:///v/doc.md.py", "range": {"start": {"line": 13, "character": 0}, "end": {"line": 13, "character": 2}}},
            {"uri": "file:///usr/lib/python3.14/builtins.pyi", "range": {"start": {"line": 9, "character": 0}, "end": {"line": 9, "character": 3}}}
        ]),
        &map,
    );
    assert_eq!(
        definition[0],
        json!({"uri": "file:///v/doc.md", "range": {"start": {"line": 1, "character": 0}, "end": {"line": 1, "character": 2}}})
    );
    assert_eq!(
        definition[1]["uri"],
        "file:///usr/lib/python3.14/builtins.pyi"
    );
    assert_eq!(definition[1]["range"]["start"]["line"], 9);

    let completion = translate_completion(
        json!({
            "isIncomplete": true,
            "items": [
                {"label": "upper", "textEdit": {"range": {"start": {"line": 13, "character": 6}, "end": {"line": 13, "character": 10}}, "newText": "upper"}},
                {"label": "imported", "textEdit": {"range": {"start": {"line": 13, "character": 6}, "end": {"line": 13, "character": 10}}, "newText": "imported"}, "additionalTextEdits": [{"range": {"start": {"line": 0, "character": 0}, "end": {"line": 0, "character": 0}}, "newText": "import x\n"}]}
            ]
        }),
        &map,
    );
    let items = completion["items"].as_array().unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0]["label"], "upper");
    assert_eq!(items[0]["textEdit"]["range"]["start"]["line"], 1);

    let resolved = translate_resolved_item(
        json!({
            "label": "imported",
            "additionalTextEdits": [{"range": {"start": {"line": 0, "character": 0}, "end": {"line": 0, "character": 0}}, "newText": "import x\n"}]
        }),
        &map,
    );
    assert!(resolved.get("additionalTextEdits").is_none());

    let diagnostics = translate_diagnostics(
        &[
            json!({"range": {"start": {"line": 0, "character": 0}, "end": {"line": 0, "character": 3}}, "message": "header", "severity": 1}),
            json!({"range": {"start": {"line": 13, "character": 0}, "end": {"line": 13, "character": 5}}, "message": "bad", "severity": 1, "source": "basedpyright", "code": "reportX"}),
        ],
        &map,
    );
    assert_eq!(diagnostics.len(), 1);
    assert_eq!(diagnostics[0]["message"], "bad");
    assert_eq!(diagnostics[0]["range"]["start"]["line"], 1);
    assert_eq!(diagnostics[0]["source"], "basedpyright");
}

#[test]
fn header_targets_map_to_directives_and_drop_unmapped_header() {
    let source = "@input greeting=\"hi\"\n@query todos = collection=\"学习\"\n@py\nprint(greeting, todos)\n@end\n";
    let doc = build_virtual(source);
    assert_eq!(doc.header_lines, 22);
    assert_eq!(doc.header_to_note.get(&2), None);
    assert_eq!(doc.header_to_note.get(&9), Some(&1));
    assert_eq!(doc.header_to_note.get(&10), Some(&1));
    assert_eq!(doc.header_to_note.get(&15), Some(&1));
    assert_eq!(doc.header_to_note.get(&20), Some(&0));
    assert_eq!(doc.header_to_note.get(&21), Some(&1));
    assert_eq!(doc.header_to_note.get(&0), None);
    let map = DocMap::new("file:///v/doc.md", "file:///v/doc.md.py", &doc);
    let definition = translate_definition(
        json!([
            {"uri": "file:///v/doc.md.py", "range": {"start": {"line": 20, "character": 0}, "end": {"line": 20, "character": 8}}},
            {"uri": "file:///v/doc.md.py", "range": {"start": {"line": 0, "character": 0}, "end": {"line": 0, "character": 5}}}
        ]),
        &map,
    );
    let locations = definition.as_array().unwrap();
    assert_eq!(locations.len(), 1);
    assert_eq!(locations[0]["uri"], "file:///v/doc.md");
    assert_eq!(locations[0]["range"]["start"]["line"], 0);
    assert_eq!(locations[0]["range"]["end"]["line"], 0);
    let dropped = translate_definition(
        json!({"uri": "file:///v/doc.md.py", "range": {"start": {"line": 0, "character": 0}, "end": {"line": 0, "character": 3}}}),
        &map,
    );
    assert_eq!(dropped, Value::Null);
}

#[test]
fn keyword_and_reserved_names_are_not_injected() {
    let source = "@input class\n@input __name__\n@input __note__\n@input _NoteeNote\n@input ok\n@py\nprint(ok)\n@end\n";
    let doc = build_virtual(source);
    assert_eq!(doc.header_lines, 13);
    assert!(!doc.text.contains("class: str"));
    assert!(!doc.text.contains("__note__: str"));
    assert!(!doc.text.contains("_NoteeNote: str"));
    assert!(doc.text.contains("ok: str = str()"));
}

#[test]
fn diagnostics_only_stay_on_code_lines() {
    let source = "@py\nx = (\n@end\n\nprose line\n";
    let doc = build_virtual(source);
    assert_eq!(doc.code_lines, BTreeSet::from([1]));
    let offset = doc.header_lines;
    assert_eq!(offset, 12);
    let map = DocMap::new("file:///v/doc.md", "file:///v/doc.md.py", &doc);
    let diagnostics = translate_diagnostics(
        &[
            json!({"range": {"start": {"line": offset + 4, "character": 0}, "end": {"line": offset + 4, "character": 5}}, "message": "prose", "severity": 1}),
            json!({"range": {"start": {"line": offset + 1, "character": 4}, "end": {"line": offset + 4, "character": 1}}, "message": "span", "severity": 1}),
            json!({"range": {"start": {"line": offset + 1, "character": 0}, "end": {"line": offset + 1, "character": 1}}, "message": "paren", "severity": 1, "source": "basedpyright"}),
        ],
        &map,
    );
    assert_eq!(diagnostics.len(), 2);
    for diagnostic in &diagnostics {
        assert_eq!(diagnostic["range"]["start"]["line"], 1);
        assert_eq!(diagnostic["range"]["end"]["line"], 1);
    }
    assert_eq!(diagnostics[1]["message"], "paren");
}

#[test]
fn virtual_doc_handles_bom_first_line() {
    let doc = build_virtual("\u{feff}@py\nx = 1\n@end\n");
    assert_eq!(doc.code_lines, BTreeSet::from([1]));
    assert!(doc.text.ends_with("\nx = 1\n"));
}

#[test]
fn completion_edits_round_trip_and_stay_inside_one_python_block() {
    let doc = build_virtual("# Intro\n@py\nx = 1\nprint(x)\n@end\nText\n@py\ny = 2\n@end\n");
    let map = DocMap::new("file:///doc.md", "file:///doc.md.py", &doc);
    let edit = |start, end| {
        json!({
            "range": {"start": {"line": start, "character": 0}, "end": {"line": end, "character": 1}},
            "newText": "x"
        })
    };
    let item = json!({"label": "x", "textEdit": edit(3, 3), "additionalTextEdits": [edit(2, 2)]});
    let request = completion_for_python(&item, &map).unwrap();
    assert_eq!(
        request["textEdit"]["range"]["start"]["line"],
        doc.header_lines + 3
    );
    assert_eq!(translate_resolved_item(request, &map), item);
    for (a, b) in [(5, 5), (2, 7), (2, 50)] {
        let bad = json!([{"label":"x", "additionalTextEdits":[edit(doc.header_lines+a, doc.header_lines+b)]}]);
        assert_eq!(translate_completion(bad, &map), json!([]));
    }
}

#[test]
fn dependency_is_one_typed_note_and_definitions_point_to_its_line() {
    let doc =
        build_virtual("# Report\n@depends baseline = [[Data]]\n@py\nprint(baseline['text'])\n@end");
    assert!(doc.text.contains("class _NoteeQueryNote(TypedDict):"));
    assert!(doc.text.contains("baseline: _NoteeQueryNote = {"));
    assert_eq!(doc.header_to_note.get(&9), Some(&1));
    assert_eq!(doc.header_to_note.get(&(doc.header_lines - 1)), Some(&1));
}
