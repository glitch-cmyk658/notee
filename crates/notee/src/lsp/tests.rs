use std::collections::BTreeMap;
use std::io::BufReader;
use std::path::{Path, PathBuf};

use serde_json::json;

use super::completion::{completions, completions_with, PropertyVocabulary, Suggestion};
use super::directives::directive_help;
use super::text::{byte_to_utf16, diagnostics_for, path_to_uri, position_to_byte, uri_to_path};
use crate::lsp_rpc::{read_message, write_message, Frame};

fn labels(suggestions: &[Suggestion]) -> Vec<&str> {
    suggestions
        .iter()
        .map(|suggestion| suggestion.label.as_str())
        .collect()
}

#[test]
fn uri_round_trips_spaces_and_unicode() {
    let path = Path::new("/home/example/notes/中文 空格/note#1.md");
    let uri = path_to_uri(path);
    assert_eq!(
        uri,
        "file:///home/example/notes/%E4%B8%AD%E6%96%87%20%E7%A9%BA%E6%A0%BC/note%231.md"
    );
    assert_eq!(uri_to_path(&uri).as_deref(), Some(path));
    assert_eq!(
        uri_to_path("file:///tmp/a.md"),
        Some(PathBuf::from("/tmp/a.md"))
    );
    assert_eq!(uri_to_path("untitled:Untitled-1"), None);
}

#[test]
fn utf16_positions_handle_cjk_and_surrogates() {
    let line = "中文😀ab";
    // 中(1) 文(1) 😀(2) a(1) b(1)
    assert_eq!(byte_to_utf16(line, "中".len()), 1);
    assert_eq!(byte_to_utf16(line, "中文".len()), 2);
    assert_eq!(byte_to_utf16(line, "中文😀".len()), 4);
    assert_eq!(position_to_byte(line, 0), 0);
    assert_eq!(position_to_byte(line, 2), "中文".len());
    assert_eq!(position_to_byte(line, 4), "中文😀".len());
    assert_eq!(position_to_byte(line, 99), line.len());
}

#[test]
fn diagnostics_cover_every_error_with_line_ranges() {
    let text = "# 标题\n@unknown thing\n@property collection=\"a\"\n@trigger cron=\"99 99 * * *\"\n@input bad-name\n";
    let diagnostics = diagnostics_for(text);
    assert_eq!(diagnostics.len(), 3, "{diagnostics:?}");
    for (diag, line) in diagnostics.iter().zip([1, 3, 4]) {
        assert_eq!(diag["range"]["start"]["line"], line);
        assert_eq!(diag["range"]["start"]["character"], 0);
        assert_eq!(diag["severity"], 1);
        assert_eq!(diag["source"], "notee");
        assert_eq!(diag["code"], "parse");
    }
    assert!(diagnostics[0]["message"]
        .as_str()
        .unwrap()
        .contains("未知指令"));
    assert!(
        diagnostics[1]["message"]
            .as_str()
            .unwrap()
            .contains("无效时间")
            || diagnostics[1]["message"].as_str().unwrap().contains("cron")
    );
    assert!(diagnostics[2]["message"]
        .as_str()
        .unwrap()
        .contains("无效的输入名"));
}

#[test]
fn diagnostics_report_unclosed_code_block_at_its_start_line() {
    let diagnostics = diagnostics_for("x\n@py\nprint(1)\n");
    assert_eq!(diagnostics.len(), 1);
    assert_eq!(diagnostics[0]["range"]["start"]["line"], 1);
    assert!(diagnostics[0]["message"]
        .as_str()
        .unwrap()
        .contains("`@py` 代码块未闭合"));
}

#[test]
fn completions_offer_directives_and_keys() {
    let all = completions("@", 1, &[], &[]);
    assert_eq!(
        labels(&all),
        vec!["py", "end", "input", "query", "depends", "property", "trigger", "output"]
    );
    let filtered = completions("@pr", 3, &[], &[]);
    assert_eq!(labels(&filtered), vec!["property"]);
    assert_eq!((filtered[0].edit_start, filtered[0].edit_end), (1, 3));
    // Typing a complete directive name must not suggest itself again.
    assert!(completions("@property", 9, &[], &[]).is_empty());

    let keys = completions("@property ", 10, &[], &[]);
    assert_eq!(labels(&keys), vec!["collection", "tag"]);
    assert_eq!((keys[0].edit_start, keys[0].edit_end), (10, 10));

    let partial_key = completions("@property coll", 14, &[], &[]);
    assert_eq!(labels(&partial_key), vec!["collection"]);
    assert_eq!(
        (partial_key[0].edit_start, partial_key[0].edit_end),
        (10, 14)
    );

    let line = "@query todos = ";
    let query_keys = completions(line, line.len(), &[], &[]);
    assert_eq!(labels(&query_keys), vec!["collection", "tag", "sort"]);
    assert_eq!(
        (query_keys[0].edit_start, query_keys[0].edit_end),
        (line.len(), line.len())
    );
    let line = "@query todos ";
    assert!(completions(line, line.len(), &[], &[]).is_empty());
    let line = "@query ";
    assert!(completions(line, line.len(), &[], &[]).is_empty());
}

#[test]
fn completions_offer_property_and_query_values() {
    let collections = vec!["学习".to_string(), "工作 安排".to_string()];
    let tags = vec!["期末".to_string(), "复习".to_string()];
    let line = "@property collection=\"";
    let values = completions(line, line.len(), &collections, &tags);
    assert_eq!(labels(&values), vec!["学习", "工作 安排"]);
    assert_eq!(values[0].detail.as_deref(), Some("合集"));
    // Inside an open quote: replace between the quotes, keep them.
    let line = "@property collection=\"学";
    let quote = line.rfind('"').unwrap();
    let quoted = completions(line, line.len(), &collections, &tags);
    assert_eq!(labels(&quoted), vec!["学习"]);
    assert_eq!(
        (quoted[0].edit_start, quoted[0].edit_end),
        (quote + 1, line.len())
    );
    assert_eq!(quoted[0].new_text, "学习");
    // Value with a space needs quotes when inserted unquoted.
    let line = "@property collection=工";
    let unquoted = completions(line, line.len(), &collections, &tags);
    assert_eq!(labels(&unquoted), vec!["工作 安排"]);
    assert_eq!(unquoted[0].new_text, "\"工作 安排\"");
    assert_eq!(
        (unquoted[0].edit_start, unquoted[0].edit_end),
        (line.find('=').unwrap() + 1, line.len())
    );
    // Cursor after the closing quote: no completion.
    let line = "@property collection=\"学习\"";
    assert!(completions(line, line.len(), &collections, &tags).is_empty());

    let line = "@property tag=\"期末\",复";
    let tag_list = completions(line, line.len(), &collections, &tags);
    assert_eq!(labels(&tag_list), vec!["复习"]);
    assert_eq!(tag_list[0].new_text, "\"复习\"");
    assert_eq!(
        (tag_list[0].edit_start, tag_list[0].edit_end),
        (line.rfind(',').unwrap() + 1, line.len())
    );
    let line = "@property tag=\"期末\",\"复";
    let quoted_tag = completions(line, line.len(), &collections, &tags);
    assert_eq!(labels(&quoted_tag), vec!["复习"]);
    assert_eq!(quoted_tag[0].new_text, "复习");
    assert_eq!(
        (quoted_tag[0].edit_start, quoted_tag[0].edit_end),
        (line.rfind('"').unwrap() + 1, line.len())
    );
    let line = "@property tag=\"期末\",";
    let new_tag = completions(line, line.len(), &collections, &tags);
    assert_eq!(labels(&new_tag), vec!["期末", "复习"]);
    assert_eq!(new_tag[0].new_text, "\"期末\"");
    assert_eq!(
        (new_tag[0].edit_start, new_tag[0].edit_end),
        (line.len(), line.len())
    );
    // Natural spaces after a list comma (allowed by the parser).
    let line = "@property tag=\"期末\", ";
    let spaced = completions(line, line.len(), &collections, &tags);
    assert_eq!(labels(&spaced), vec!["期末", "复习"]);
    assert_eq!(spaced[1].new_text, "\"复习\"");
    assert_eq!(
        (spaced[0].edit_start, spaced[0].edit_end),
        (line.len(), line.len())
    );
    let line = "@property tag=\"期末\", 复";
    let spaced = completions(line, line.len(), &collections, &tags);
    assert_eq!(labels(&spaced), vec!["复习"]);
    assert_eq!(
        (spaced[0].edit_start, spaced[0].edit_end),
        (line.rfind(' ').unwrap() + 1, line.len())
    );
    // A value containing a comma must be quoted when inserted bare.
    let comma_tags = vec!["a,b".to_string()];
    let line = "@property tag=";
    let comma = completions(line, line.len(), &[], &comma_tags);
    assert_eq!(comma[0].new_text, "\"a,b\"");

    let line = "@query todos = sort=-";
    let sorts = completions(line, line.len(), &collections, &tags);
    assert_eq!(labels(&sorts), vec!["-mtime", "-title", "-path"]);
    let line = "@property sort=-";
    assert!(completions(line, line.len(), &collections, &tags).is_empty());
}

#[test]
fn completions_offer_custom_property_keys_values_and_sorts() {
    let mut values = BTreeMap::new();
    values.insert(
        "priority".to_string(),
        vec!["P3".to_string(), "P2".to_string(), "P1".to_string()],
    );
    values.insert(
        "status".to_string(),
        vec!["todo".to_string(), "doing".to_string()],
    );
    let props = PropertyVocabulary {
        keys: vec!["priority".to_string(), "status".to_string()],
        values,
    };
    let keys = completions_with("@property ", 10, &[], &[], &props);
    assert_eq!(
        labels(&keys),
        vec!["collection", "tag", "priority", "status"]
    );
    let partial = completions_with("@property sta", 14, &[], &[], &props);
    assert_eq!(labels(&partial), vec!["status"]);
    assert_eq!(partial[0].detail.as_deref(), Some("属性"));
    let query_keys = completions_with("@query todos = ", 16, &[], &[], &props);
    assert_eq!(
        labels(&query_keys),
        vec!["collection", "tag", "sort", "priority", "status"]
    );

    let line = "@query todos = priority>=\"P";
    let values = completions_with(line, line.len(), &[], &[], &props);
    assert_eq!(labels(&values), vec!["P3", "P2", "P1"]);
    assert_eq!(values[0].detail.as_deref(), Some("属性"));
    assert_eq!(values[0].edit_start, line.rfind('"').unwrap() + 1);
    let line = "@property status=";
    let status_values = completions_with(line, line.len(), &[], &[], &props);
    assert_eq!(labels(&status_values), vec!["todo", "doing"]);
    let line = "@query todos = status!=\"d";
    let quoted = completions_with(line, line.len(), &[], &[], &props);
    assert_eq!(labels(&quoted), vec!["doing"]);
    assert_eq!(quoted[0].new_text, "doing");

    let line = "@query todos = sort=";
    let sorts = completions_with(line, line.len(), &[], &[], &props);
    let labels = labels(&sorts);
    assert!(labels.contains(&"priority"));
    assert!(labels.contains(&"-priority"));
    let line = "@property unknown=";
    assert!(completions_with(line, line.len(), &[], &[], &props).is_empty());
}

#[test]
fn completions_do_not_fire_in_prose_or_with_wrong_directive() {
    for line in ["hello @property ", "@trigger at 21:30", "  @property "] {
        assert!(completions(line, line.len(), &[], &[]).is_empty(), "{line}");
    }
}

#[test]
fn directive_help_covers_known_stray_and_unknown() {
    assert!(directive_help("property").contains("@property"));
    assert!(directive_help("property").contains(".notee-properties.json"));
    assert!(directive_help("query").contains("properties"));
    assert!(directive_help("").contains("\\@"));
    assert!(directive_help("nope").contains("未知指令"));
}

#[test]
fn read_and_write_messages_round_trip() {
    let message = json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {}});
    let mut buffer = Vec::new();
    write_message(&mut buffer, &message).unwrap();
    assert!(buffer.starts_with(b"Content-Length: "));
    let mut reader = BufReader::new(buffer.as_slice());
    match read_message(&mut reader).unwrap().unwrap() {
        Frame::Message(decoded) => assert_eq!(decoded, message),
        Frame::ParseError => panic!("expected a valid message"),
    }
    assert!(read_message(&mut reader).unwrap().is_none());

    let mut reader = BufReader::new(b"Content-Length: 5\r\n\r\n{bad}".as_slice());
    assert!(matches!(
        read_message(&mut reader).unwrap(),
        Some(Frame::ParseError)
    ));
}

#[test]
fn dependency_diagnostics_follow_unsaved_titles_and_clear_on_close() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let mut server = super::Server::new(Some(root.to_owned()), false);
    let report = path_to_uri(&root.join("report.md"));
    let source = path_to_uri(&root.join("source.md"));
    std::fs::write(root.join("source.md"), "# Stock").unwrap();
    let text = "@depends data = [[Stock]]\n@py\nprint(data['title'])\n@end";
    let open = |uri: &str, text: &str| json!({"textDocument":{"uri":uri,"text":text,"version":1}});
    let first = server.did_open(&open(&report, text));
    assert_eq!(first[0]["params"]["diagnostics"], json!([]));
    let changed = server.did_open(&open(&source, "# Different"));
    assert_eq!(changed[1]["params"]["uri"], report);
    let error = &changed[1]["params"]["diagnostics"][0];
    assert_eq!(error["code"], "dependency");
    assert_eq!(error["range"]["start"]["line"], 0);
    let change = |title: &str| json!({"textDocument":{"uri":source,"version":2},"contentChanges":[{"text": title}]});
    let restored = server.did_change(&change("# Stock"));
    assert_eq!(restored[1]["params"]["diagnostics"], json!([]));
    server.did_change(&change("# Moved"));
    let closed = server.did_close(&json!({"textDocument":{"uri":source}}));
    assert_eq!(closed[1]["params"]["diagnostics"], json!([]));
    assert!(!root.join(".state").exists());
}
