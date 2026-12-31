//! End-to-end tests for `notee lsp`: drive the real binary over stdio using
//! the LSP JSON-RPC framing (initialize, diagnostics, hover, definition,
//! completion, shutdown).

use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::Duration;

use serde_json::{json, Value};

struct Client {
    child: Child,
    stdin: ChildStdin,
    rx: Receiver<Value>,
    pending: Vec<Value>,
    next_id: i64,
}

impl Client {
    fn start(root: Option<&Path>) -> Self {
        Self::start_with_env(root, &[])
    }

    fn start_with_env(root: Option<&Path>, envs: &[(&str, &str)]) -> Self {
        Self::start_in(root, envs, "en")
    }

    fn start_in(root: Option<&Path>, envs: &[(&str, &str)], language: &str) -> Self {
        let mut command = Command::new(env!("CARGO_BIN_EXE_notee"));
        command
            .env_remove("NOTEE_PY_LSP")
            .args(["--lang", language]);
        if let Some(root) = root {
            command.env("XDG_CONFIG_HOME", root.join("xdg"));
            command.arg("--root").arg(root);
        }
        for (key, value) in envs {
            command.env(key, value);
        }
        command
            .arg("lsp")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        let mut child = command.spawn().expect("spawn notee lsp");
        let stdin = child.stdin.take().unwrap();
        let stdout = BufReader::new(child.stdout.take().unwrap());
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            let mut stdout = stdout;
            while let Some(message) = read_lsp_message(&mut stdout) {
                if tx.send(message).is_err() {
                    break;
                }
            }
        });
        Self {
            child,
            stdin,
            rx,
            pending: Vec::new(),
            next_id: 0,
        }
    }

    fn send(&mut self, message: &Value) {
        let body = serde_json::to_vec(message).unwrap();
        write!(self.stdin, "Content-Length: {}\r\n\r\n", body.len()).unwrap();
        self.stdin.write_all(&body).unwrap();
        self.stdin.flush().unwrap();
    }

    fn recv(&mut self) -> Value {
        match self.rx.recv_timeout(Duration::from_secs(15)) {
            Ok(message) => message,
            Err(mpsc::RecvTimeoutError::Timeout) => {
                panic!("timed out waiting for an LSP message")
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                panic!("LSP server closed the connection unexpectedly")
            }
        }
    }

    fn request(&mut self, method: &str, params: Value) -> Value {
        self.next_id += 1;
        let id = self.next_id;
        self.send(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}));
        loop {
            let message = self.recv();
            if message.get("id") == Some(&json!(id)) {
                return message;
            }
            self.pending.push(message);
        }
    }

    fn result(&mut self, method: &str, params: Value) -> Value {
        let message = self.request(method, params);
        assert!(message.get("error").is_none(), "request failed: {message}");
        message.get("result").cloned().unwrap_or(Value::Null)
    }

    fn notify(&mut self, method: &str, params: Value) {
        self.send(&json!({"jsonrpc": "2.0", "method": method, "params": params}));
    }

    fn wait_notification(&mut self, method: &str) -> Value {
        if let Some(index) = self
            .pending
            .iter()
            .position(|message| message.get("method") == Some(&json!(method)))
        {
            return self.pending.remove(index);
        }
        loop {
            let message = self.recv();
            if message.get("method") == Some(&json!(method)) {
                return message;
            }
            self.pending.push(message);
        }
    }

    fn wait_diagnostics_where(&mut self, uri: &str, predicate: impl Fn(&[Value]) -> bool) -> Value {
        let matches = |message: &Value| {
            message.get("method") == Some(&json!("textDocument/publishDiagnostics"))
                && message["params"]["uri"] == json!(uri)
                && predicate(diagnostics_of(message))
        };
        if let Some(index) = self.pending.iter().position(matches) {
            return self.pending.remove(index);
        }
        loop {
            let message = self.recv();
            if matches(&message) {
                return message;
            }
            self.pending.push(message);
        }
    }

    fn initialize(&mut self, root_uri: Option<&str>) -> Value {
        let params = json!({
            "processId": null,
            "rootUri": root_uri,
            "capabilities": {}
        });
        let response = self.request("initialize", params);
        assert!(response.get("error").is_none(), "{response}");
        self.notify("initialized", json!({}));
        response["result"].clone()
    }

    fn open(&mut self, uri: &str, version: i64, text: &str) -> Value {
        self.notify(
            "textDocument/didOpen",
            json!({"textDocument": {
                "uri": uri,
                "languageId": "markdown",
                "version": version,
                "text": text
            }}),
        );
        self.wait_notification("textDocument/publishDiagnostics")
    }

    fn change(&mut self, uri: &str, version: i64, text: &str) -> Value {
        self.notify(
            "textDocument/didChange",
            json!({
                "textDocument": {"uri": uri, "version": version},
                "contentChanges": [{"text": text}]
            }),
        );
        self.wait_notification("textDocument/publishDiagnostics")
    }

    fn shutdown(mut self) {
        let response = self.request("shutdown", Value::Null);
        assert!(response.get("error").is_none(), "{response}");
        assert_eq!(response["result"], Value::Null);
        self.notify("exit", Value::Null);
        let status = self.child.wait().expect("wait for lsp process");
        assert!(status.success(), "lsp exited with {status}");
    }
}

fn read_lsp_message(stdout: &mut BufReader<ChildStdout>) -> Option<Value> {
    let mut length: Option<usize> = None;
    loop {
        let mut line = String::new();
        let read = stdout.read_line(&mut line).ok()?;
        if read == 0 {
            return None;
        }
        let header = line.trim_end_matches(['\r', '\n']);
        if header.is_empty() {
            break;
        }
        if let Some((name, value)) = header.split_once(':') {
            if name.eq_ignore_ascii_case("Content-Length") {
                length = value.trim().parse().ok();
            }
        }
    }
    let length = length?;
    let mut body = vec![0u8; length];
    stdout.read_exact(&mut body).ok()?;
    serde_json::from_slice(&body).ok()
}

fn setup_vault() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir_all(root).unwrap();
    fs::write(root.join(".notee"), "").unwrap();
    fs::write(root.join("alpha.md"), "# Alpha\n\nAlpha body\n").unwrap();
    fs::write(root.join("beta.md"), "# Beta\n").unwrap();
    fs::write(
        root.join(".notee-collections.json"),
        r#"{"version":1,"collections":["空合集"]}"#,
    )
    .unwrap();
    dir
}

fn file_uri(path: &Path) -> String {
    let mut out = String::from("file://");
    for byte in path.to_string_lossy().as_bytes() {
        let byte = *byte;
        let unreserved =
            byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~' | b'/');
        if unreserved {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

fn uri_of(root: &Path, name: &str) -> String {
    file_uri(&root.join(name))
}

fn diagnostics_of(notification: &Value) -> &Vec<Value> {
    notification["params"]["diagnostics"].as_array().unwrap()
}

fn utf16_col(line: &str, byte: usize) -> u32 {
    line[..byte].encode_utf16().count() as u32
}

fn position(line_no: u32, line: &str, needle: &str, offset: usize) -> Value {
    let byte = line.find(needle).unwrap() + offset;
    json!({"line": line_no, "character": utf16_col(line, byte)})
}

#[test]
fn diagnostic_language_preserves_ranges_and_user_text() {
    let vault = setup_vault();
    let uri = format!("file://{}/mixed.md", vault.path().display());
    let text = "@错误😀\r\n@input class\r\n@property tag=a,,b\r\n@query bad-name = tag=x\r\n@trigger cron=\"99 * * * *\"\r\n@trigger cron=\"*/00 * * * *\"\r\n@output ../x\r\n@end\r\n@py\r\n";
    let read = |lang| {
        let mut client = Client::start_in(Some(vault.path()), &[("NOTEE_PY_LSP", "")], lang);
        client.initialize(None);
        let published = client.open(&uri, 1, text);
        client.shutdown();
        diagnostics_of(&published).clone()
    };
    let mut zh = read("zh-CN");
    let mut en = read("en");
    assert_eq!(zh.len(), 9);
    assert!(zh[5]["message"]
        .as_str()
        .unwrap()
        .contains("步长必须大于 0"));
    assert!(en[5]["message"]
        .as_str()
        .unwrap()
        .contains("step must be > 0"));
    assert_eq!(zh[0]["range"]["end"]["character"], 5);
    assert!(zh[0]["message"]
        .as_str()
        .unwrap()
        .contains("未知指令 `@错误😀`"));
    assert!(en[0]["message"]
        .as_str()
        .unwrap()
        .contains("unknown directive `@错误😀`"));
    for (a, b) in zh.iter_mut().zip(&mut en) {
        assert_ne!(a["message"].take(), b["message"].take());
    }
    assert_eq!(zh, en);
}

#[test]
fn lsp_initialize_diagnostics_and_lifecycle() {
    let vault = setup_vault();
    let root = vault.path();
    let mut client = Client::start(None);

    let capabilities = client.initialize(Some(&format!("file://{}", root.display())));
    assert_eq!(capabilities["serverInfo"]["name"], "notee");
    assert_eq!(
        capabilities["capabilities"]["textDocumentSync"]["change"],
        1
    );
    assert_eq!(
        capabilities["capabilities"]["textDocumentSync"]["openClose"],
        true
    );
    assert_eq!(capabilities["capabilities"]["hoverProvider"], true);
    assert_eq!(capabilities["capabilities"]["definitionProvider"], true);
    assert!(
        capabilities["capabilities"]["completionProvider"]["triggerCharacters"]
            .as_array()
            .unwrap()
            .contains(&json!("@"))
    );

    let uri = uri_of(root, "bad.md");
    let broken = "@unknown thing\n@property collection=\"学习\"\n@trigger cron=\"99 99 * * *\"\n";
    let published = client.open(&uri, 1, broken);
    assert_eq!(published["params"]["uri"], json!(uri));
    assert_eq!(published["params"]["version"], 1);
    let diagnostics = diagnostics_of(&published);
    assert_eq!(diagnostics.len(), 2, "{diagnostics:?}");
    assert_eq!(
        diagnostics[0]["range"]["start"],
        json!({"line": 0, "character": 0})
    );
    assert_eq!(diagnostics[1]["range"]["start"]["line"], 2);
    assert_eq!(diagnostics[0]["severity"], 1);
    assert_eq!(diagnostics[0]["source"], "notee");
    assert_eq!(diagnostics[0]["code"], "parse");
    assert!(diagnostics[0]["message"]
        .as_str()
        .unwrap()
        .contains("unknown directive"));
    assert!(diagnostics[1]["message"].as_str().unwrap().contains("cron"));

    let valid = "@property collection=\"学习\"\n\n# 标题\n";
    let published = client.change(&uri, 2, valid);
    assert_eq!(published["params"]["version"], 2);
    assert!(diagnostics_of(&published).is_empty(), "{published}");

    let unclosed = "@py\nprint(1)\n";
    let published = client.change(&uri, 3, unclosed);
    let diagnostics = diagnostics_of(&published);
    assert_eq!(diagnostics.len(), 1);
    assert_eq!(diagnostics[0]["range"]["start"]["line"], 0);
    assert!(diagnostics[0]["message"]
        .as_str()
        .unwrap()
        .contains("unclosed `@py`"));

    client.notify(
        "textDocument/didSave",
        json!({"textDocument": {"uri": uri}}),
    );
    let published = client.wait_notification("textDocument/publishDiagnostics");
    assert_eq!(diagnostics_of(&published).len(), 1);
    assert_eq!(published["params"]["version"], 3);

    client.notify(
        "textDocument/didClose",
        json!({"textDocument": {"uri": uri}}),
    );
    let published = client.wait_notification("textDocument/publishDiagnostics");
    assert!(diagnostics_of(&published).is_empty());
    assert_eq!(published["params"]["uri"], json!(uri));

    let unknown = client.request("textDocument/nope", json!({}));
    assert_eq!(unknown["error"]["code"], -32601);

    client.shutdown();
}

#[test]
fn hover_and_completion_localize_only_descriptions() {
    let vault = setup_vault();
    let uri = uri_of(vault.path(), "mixed.md");
    let property = r#"@property collection="学习😀""#;
    let links = "😀 [[alpha#Alpha]] [[missing]]";
    let responses = |lang| {
        let mut client = Client::start_in(Some(vault.path()), &[("NOTEE_PY_LSP", "")], lang);
        client.initialize(None);
        client.open(
            &uri,
            1,
            &format!("{property}\r\n{links}\r\n@\r\n@unknown\r\n"),
        );
        let mut request = |method, pos: Value| {
            client.result(method, json!({"textDocument":{"uri":uri},"position":pos}))
        };
        let mut hovers = Vec::new();
        for (pos, zh, en) in [
            (
                position(0, property, "@", 1),
                "自定义属性",
                "custom properties",
            ),
            (position(1, links, "[[alpha", 2), "第 1 行", "line 1"),
            (
                position(1, links, "[[missing", 2),
                "目标笔记不存在",
                "Target note does not exist",
            ),
            (position(2, "@", "@", 0), "转义", "Escape"),
            (
                position(3, "@unknown", "@", 1),
                "未知指令",
                "Unknown directive",
            ),
        ] {
            let hover = request("textDocument/hover", pos);
            let expected = if lang == "en" { en } else { zh };
            assert!(
                hover["contents"]["value"]
                    .as_str()
                    .unwrap()
                    .contains(expected),
                "{hover}"
            );
            hovers.push(hover["range"].clone());
        }
        let mut completions = Vec::new();
        for (pos, label, zh, en) in [
            (position(2, "@", "@", 1), "py", "开始", "Start"),
            (
                position(0, property, "collection", 0),
                "collection",
                "合集名",
                "Collection name",
            ),
            (
                position(0, property, "学习", 0),
                "学习😀",
                "合集",
                "Collection",
            ),
        ] {
            let list = request("textDocument/completion", pos);
            let items = list.as_array().unwrap();
            let item = items.iter().find(|x| x["label"] == label).unwrap();
            let expected = if lang == "en" { en } else { zh };
            assert!(
                item["detail"].as_str().unwrap().contains(expected),
                "{item}"
            );
            if label == "py" {
                assert_eq!(items.len(), 8);
                for (name, zh, en) in [
                    ("py", "一起编译", "compiles all blocks"),
                    ("end", "行尾空白", "Trailing whitespace"),
                    ("input", "默认值", "default"),
                    ("query", "属性条件", "Filter properties"),
                    ("depends", "上游", "dictionary"),
                    ("property", "自定义属性", "custom properties"),
                    ("trigger", "本地时区", "Times are local"),
                    ("output", "相对路径", "relative"),
                ] {
                    let entry = items.iter().find(|x| x["label"] == name).unwrap();
                    let doc = entry["documentation"]["value"].as_str().unwrap();
                    assert!(doc.contains(if lang == "en" { en } else { zh }), "{doc}");
                }
            }
            for entry in items {
                completions.push(json!([entry["label"], entry["kind"], entry["textEdit"]]));
            }
        }
        client.shutdown();
        (hovers, completions)
    };
    assert_eq!(responses("zh-CN"), responses("en"));
}

#[test]
fn lsp_hover_definition_and_completion_with_overlays() {
    let vault = setup_vault();
    let root = vault.path();
    let mut client = Client::start(Some(root));
    client.initialize(None);

    let beta = uri_of(root, "beta.md");
    let beta_line = "See [[alpha]] and [[missing]] and [[#Beta Note]] and [[Alpha#Alpha]].";
    let beta_text = format!(
        "@property collection=\"学习\" tag=\"期末\"\n# Beta Note\n\n{beta_line}\n@trigger at 21:30\n"
    );
    let published = client.open(&beta, 1, &beta_text);
    assert!(diagnostics_of(&published).is_empty(), "{published}");

    // Directive hover.
    let hover = client.result(
        "textDocument/hover",
        json!({"textDocument": {"uri": beta}, "position": position(0, "@property collection", "@property", 1)}),
    );
    let value = hover["contents"]["value"].as_str().unwrap();
    assert!(value.contains("@property"), "{value}");
    assert!(value.contains("collection"), "{value}");
    assert_eq!(hover["range"]["start"]["line"], 0);

    // Link hover: resolved target, broken target.
    let hover = client.result(
        "textDocument/hover",
        json!({"textDocument": {"uri": beta}, "position": position(3, beta_line, "[[alpha]]", 4)}),
    );
    let value = hover["contents"]["value"].as_str().unwrap();
    assert!(value.contains("alpha.md"), "{value}");
    assert!(value.contains("Alpha"), "{value}");
    let hover = client.result(
        "textDocument/hover",
        json!({"textDocument": {"uri": beta}, "position": position(3, beta_line, "[[missing]]", 4)}),
    );
    assert!(hover["contents"]["value"]
        .as_str()
        .unwrap()
        .contains("Target note does not exist"));
    let hover = client.result(
        "textDocument/hover",
        json!({"textDocument": {"uri": beta}, "position": position(4, "@trigger at", "@trigger", 2)}),
    );
    assert!(hover["contents"]["value"]
        .as_str()
        .unwrap()
        .contains("cron"));

    // Definition: by stem, by title + heading, local heading, broken.
    let definition = client.result(
        "textDocument/definition",
        json!({"textDocument": {"uri": beta}, "position": position(3, beta_line, "[[alpha]]", 4)}),
    );
    assert_eq!(definition["uri"], json!(uri_of(root, "alpha.md")));
    assert_eq!(definition["range"]["start"]["line"], 0);

    let definition = client.result(
        "textDocument/definition",
        json!({"textDocument": {"uri": beta}, "position": position(3, beta_line, "[[Alpha#Alpha]]", 4)}),
    );
    assert_eq!(definition["uri"], json!(uri_of(root, "alpha.md")));
    assert_eq!(definition["range"]["start"]["line"], 0);

    let definition = client.result(
        "textDocument/definition",
        json!({"textDocument": {"uri": beta}, "position": position(3, beta_line, "[[#Beta Note]]", 4)}),
    );
    assert_eq!(definition["uri"], json!(beta));
    assert_eq!(definition["range"]["start"]["line"], 1);

    let definition = client.result(
        "textDocument/definition",
        json!({"textDocument": {"uri": beta}, "position": position(3, beta_line, "[[missing]]", 4)}),
    );
    assert_eq!(definition, Value::Null);

    // Completion: directive keys and collection values (including declared
    // empty collections).
    let line0 = "@property collection=\"学习\" tag=\"期末\"";
    let completion = client.result(
        "textDocument/completion",
        json!({
            "textDocument": {"uri": beta},
            "position": {"line": 0, "character": utf16_col(line0, line0.find("collection").unwrap())}
        }),
    );
    let labels: Vec<&str> = completion
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["label"].as_str().unwrap())
        .collect();
    assert_eq!(labels, vec!["collection", "tag"]);

    let inside_quote = line0.find("学习").unwrap();
    let completion = client.result(
        "textDocument/completion",
        json!({
            "textDocument": {"uri": beta},
            "position": {"line": 0, "character": utf16_col(line0, inside_quote)}
        }),
    );
    let items = completion.as_array().unwrap();
    let labels: Vec<&str> = items
        .iter()
        .map(|item| item["label"].as_str().unwrap())
        .collect();
    assert_eq!(labels, vec!["学习", "空合集"], "{completion}");
    let learning = items.iter().find(|item| item["label"] == "学习").unwrap();
    let start = utf16_col(line0, line0.find('"').unwrap() + 1);
    let end = utf16_col(line0, line0.find('"').unwrap() + 1 + "学习".len());
    assert_eq!(
        learning["textEdit"]["range"],
        json!({
            "start": {"line": 0, "character": start},
            "end": {"line": 0, "character": end}
        })
    );
    assert_eq!(learning["textEdit"]["newText"], "学习");

    // Sorting completion for @query.
    let query_text = "@property collection=\"学习\"\n@query todos = sort=-\n";
    let published = client.change(&beta, 2, query_text);
    // `sort=-` is still an incomplete value, so the parser flags it until a
    // valid sort order is completed.
    assert_eq!(diagnostics_of(&published).len(), 1);
    let query_line = "@query todos = sort=-";
    let completion = client.result(
        "textDocument/completion",
        json!({
            "textDocument": {"uri": beta},
            "position": {"line": 1, "character": query_line.encode_utf16().count()}
        }),
    );
    let labels: Vec<&str> = completion
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["label"].as_str().unwrap())
        .collect();
    assert_eq!(labels, vec!["-mtime", "-title", "-path"]);

    // Unsaved edits from another open document participate in the index:
    // alpha's new heading is not on disk yet.
    let alpha = uri_of(root, "alpha.md");
    let published = client.open(&alpha, 1, "# Alpha\n\n## New Heading\n\nbody\n");
    assert!(diagnostics_of(&published).is_empty());
    let link_text = "See [[alpha#New Heading]].\n";
    let published = client.change(&beta, 3, link_text);
    assert!(diagnostics_of(&published).is_empty());
    let definition = client.result(
        "textDocument/definition",
        json!({"textDocument": {"uri": beta}, "position": position(0, link_text, "[[alpha#New Heading]]", 4)}),
    );
    assert_eq!(definition["uri"], json!(alpha));
    assert_eq!(definition["range"]["start"]["line"], 2);
    let hover = client.result(
        "textDocument/hover",
        json!({"textDocument": {"uri": beta}, "position": position(0, link_text, "[[alpha#New Heading]]", 4)}),
    );
    assert!(hover["contents"]["value"]
        .as_str()
        .unwrap()
        .contains("line 3"));

    client.shutdown();
}

#[test]
fn lsp_handles_auto_root_unicode_paths_code_blocks_and_empty_docs() {
    let vault = tempfile::tempdir().unwrap();
    let root = vault.path();
    fs::write(root.join(".notee"), "").unwrap();
    let unicode_dir = root.join("中文 目录");
    fs::create_dir_all(&unicode_dir).unwrap();
    let target = unicode_dir.join("目标.md");
    fs::write(&target, "# 目标\n\n## 小节\n").unwrap();
    let source = root.join("source.md");
    fs::write(&source, "# Source\n").unwrap();

    // No --root and no rootUri: the server discovers the vault from `.notee`
    // when the first note is opened.
    let mut client = Client::start(None);
    client.initialize(None);

    let source_uri = uri_of(root, "source.md");
    let link_line = "中文前缀 [[目标#小节]] and [[missing]]";
    let text = format!("# Source\n{link_line}\n```\n[[目标]]\n```\n@unknown thing\n");
    let published = client.open(&source_uri, 1, &text);
    let diagnostics = diagnostics_of(&published);
    assert_eq!(diagnostics.len(), 1, "{diagnostics:?}");
    assert_eq!(diagnostics[0]["range"]["start"]["line"], 5);

    // Hover/definition after a Chinese prefix use UTF-16 columns correctly.
    let target_link = position(1, link_line, "[[目标#小节]]", 2);
    let hover = client.result(
        "textDocument/hover",
        json!({"textDocument": {"uri": source_uri}, "position": target_link}),
    );
    let value = hover["contents"]["value"].as_str().unwrap();
    assert!(value.contains("目标.md"), "{value}");
    assert!(value.contains("line 3"), "{value}");

    let definition = client.result(
        "textDocument/definition",
        json!({"textDocument": {"uri": source_uri}, "position": target_link}),
    );
    let definition_uri = definition["uri"].as_str().unwrap();
    assert!(definition_uri.contains("%20"), "{definition_uri}");
    assert!(
        definition_uri.ends_with("%E7%9B%AE%E6%A0%87.md"),
        "{definition_uri}"
    );
    assert_eq!(definition["range"]["start"]["line"], 2);

    let missing = client.result(
        "textDocument/hover",
        json!({
            "textDocument": {"uri": source_uri},
            "position": position(1, link_line, "[[missing]]", 4)
        }),
    );
    assert!(missing["contents"]["value"]
        .as_str()
        .unwrap()
        .contains("Target note does not exist"));

    // `[[目标]]` inside a fenced code block is not a link: hover/definition
    // return null instead of claiming the index is unavailable.
    let code_line = "[[目标]]";
    for method in ["textDocument/hover", "textDocument/definition"] {
        let response = client.result(
            method,
            json!({
                "textDocument": {"uri": source_uri},
                "position": {"line": 3, "character": utf16_col(code_line, 2)}
            }),
        );
        assert_eq!(response, Value::Null, "{method} in code block: {response}");
    }

    // didOpen with a percent-encoded unicode path decodes to the right path
    // and its unsaved overlay is visible from another note.
    let target_uri = file_uri(&target);
    let published = client.open(&target_uri, 1, "# 目标\n\n## 小节\n\n## 新标题\n");
    assert!(diagnostics_of(&published).is_empty());
    let updated_link = "[[目标#新标题]]";
    let published = client.change(&source_uri, 2, &format!("{updated_link}\n"));
    assert!(diagnostics_of(&published).is_empty());
    let definition = client.result(
        "textDocument/definition",
        json!({
            "textDocument": {"uri": source_uri},
            "position": position(0, updated_link, "[[", 2)
        }),
    );
    assert_eq!(definition["uri"], json!(target_uri));
    assert_eq!(definition["range"]["start"]["line"], 4);

    // Empty documents parse cleanly and have no hover/completion.
    let published = client.change(&source_uri, 3, "");
    assert!(diagnostics_of(&published).is_empty());
    let completion = client.result(
        "textDocument/completion",
        json!({"textDocument": {"uri": source_uri}, "position": {"line": 0, "character": 0}}),
    );
    assert_eq!(completion, Value::Null);
    let hover = client.result(
        "textDocument/hover",
        json!({"textDocument": {"uri": source_uri}, "position": {"line": 0, "character": 0}}),
    );
    assert_eq!(hover, Value::Null);

    client.shutdown();
}

#[test]
fn lsp_ignores_code_directives_strict_link_bounds_and_missing_headings() {
    let vault = setup_vault();
    let root = vault.path();
    let mut client = Client::start(Some(root));
    client.initialize(None);
    let uri = uri_of(root, "edge.md");
    let text = "@py\n@property\ndef value(self):\n    return 1\n@end\n```md\n@unknown in fence\n```\nSee [[alpha]]X and [[alpha#Missing]].\n";
    let published = client.open(&uri, 1, text);
    assert!(diagnostics_of(&published).is_empty(), "{published}");

    // Directive hover/completion must not fire inside fenced code. (A line
    // starting with @ inside @py may get Python LSP results, just not NoteE
    // directive results.)
    let hover = client.result(
        "textDocument/hover",
        json!({
            "textDocument": {"uri": uri},
            "position": {"line": 6, "character": 1}
        }),
    );
    assert_eq!(hover, Value::Null);
    let completion = client.result(
        "textDocument/completion",
        json!({
            "textDocument": {"uri": uri},
            "position": {"line": 6, "character": 1}
        }),
    );
    assert_eq!(completion, Value::Null);
    let py_hover = client.result(
        "textDocument/hover",
        json!({
            "textDocument": {"uri": uri},
            "position": {"line": 1, "character": 1}
        }),
    );
    if let Some(value) = py_hover.pointer("/contents/value").and_then(Value::as_str) {
        assert!(!value.contains("custom properties"), "{value}");
    }
    let py_completion = client.result(
        "textDocument/completion",
        json!({
            "textDocument": {"uri": uri},
            "position": {"line": 1, "character": 1}
        }),
    );
    if let Some(items) = py_completion.as_array() {
        for item in items {
            let label = item.get("label").and_then(Value::as_str).unwrap_or("");
            assert!(
                !matches!(label, "trigger" | "output" | "collection" | "sort"),
                "unexpected NoteE completion item: {item}"
            );
        }
    }

    let link_line = "See [[alpha]]X and [[alpha#Missing]].";
    // The link span is `[start, end)`; the character right after `]]` must
    // not count as part of the link.
    let after = utf16_col(
        link_line,
        link_line.find("[[alpha]]").unwrap() + "[[alpha]]".len(),
    );
    for method in ["textDocument/hover", "textDocument/definition"] {
        let result = client.result(
            method,
            json!({
                "textDocument": {"uri": uri},
                "position": {"line": 8, "character": after}
            }),
        );
        assert_eq!(result, Value::Null, "{method} after ]]");
    }
    // A heading that does not exist has no definition.
    let missing_heading = client.result(
        "textDocument/definition",
        json!({
            "textDocument": {"uri": uri},
            "position": position(8, link_line, "[[alpha#Missing]]", 2)
        }),
    );
    assert_eq!(missing_heading, Value::Null);

    client.shutdown();
}

#[test]
fn lsp_lifecycle_parse_errors_and_notes_outside_root() {
    let vault = setup_vault();
    let root = vault.path();
    let mut client = Client::start(Some(root));

    // Requests before initialize are rejected with ServerNotInitialized.
    let response = client.request("textDocument/hover", json!({}));
    assert_eq!(response["error"]["code"], -32002);

    client.initialize(None);

    // Malformed JSON gets a parse-error response and the server keeps going.
    let body = b"{bad";
    write!(client.stdin, "Content-Length: {}\r\n\r\n", body.len()).unwrap();
    client.stdin.write_all(body).unwrap();
    client.stdin.flush().unwrap();
    let parse_error = client.recv();
    assert_eq!(parse_error["error"]["code"], -32700);
    assert_eq!(parse_error["id"], Value::Null);

    // A note outside the explicit vault root has no index features.
    let outside_dir = tempfile::tempdir().unwrap();
    let outside = outside_dir.path().join("outside.md");
    fs::write(&outside, "# Outside\n").unwrap();
    let outside_uri = file_uri(&outside);
    let outside_text = "@property collection=\"学习\"\nSee [[alpha]].\n";
    let published = client.open(&outside_uri, 1, outside_text);
    assert!(diagnostics_of(&published).is_empty());
    let hover = client.result(
        "textDocument/hover",
        json!({
            "textDocument": {"uri": outside_uri},
            "position": position(1, "See [[alpha]].", "[[alpha]]", 2)
        }),
    );
    assert!(hover["contents"]["value"]
        .as_str()
        .unwrap()
        .contains("outside the NoteE vault"));
    let value_pos = "@property collection=\"".encode_utf16().count() as u32;
    let completion = client.result(
        "textDocument/completion",
        json!({
            "textDocument": {"uri": outside_uri},
            "position": {"line": 0, "character": value_pos}
        }),
    );
    assert_eq!(completion, Value::Null);

    // Requests after shutdown are rejected.
    let response = client.request("shutdown", Value::Null);
    assert_eq!(response["result"], Value::Null);
    let response = client.request("textDocument/hover", json!({}));
    assert_eq!(response["error"]["code"], -32600);
    client.notify("exit", Value::Null);
    let status = client.child.wait().expect("wait for lsp process");
    assert_eq!(status.code(), Some(0));

    // Exiting without a shutdown request is an error exit.
    let mut client = Client::start(None);
    client.initialize(None);
    client.notify("exit", Value::Null);
    let status = client.child.wait().expect("wait for lsp process");
    assert_eq!(status.code(), Some(1));
}

fn python_lsp_available() -> bool {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let home = std::env::var_os("HOME").unwrap_or_default();
    std::env::split_paths(&path)
        .chain(std::iter::once(
            std::path::PathBuf::from(home).join(".local/bin"),
        ))
        .any(|dir| {
            dir.join("basedpyright-langserver").is_file()
                || dir.join("pyright-langserver").is_file()
        })
}

#[test]
fn lsp_python_proxy_with_basedpyright() {
    if !python_lsp_available() {
        eprintln!("skipping: basedpyright-langserver/pyright-langserver not installed");
        return;
    }
    let vault = setup_vault();
    let root = vault.path();
    let mut client = Client::start(Some(root));
    client.initialize(None);
    let uri = uri_of(root, "py.md");
    let lines = [
        "@property collection=\"学习\"",
        "# Py 测试",
        "",
        "@input greeting=\"hello\"",
        "@query todos = collection=\"学习\"",
        "@depends baseline = [[alpha]]",
        "@py",
        "print(greeting.upper())",
        "def helper(x: int) -> str:",
        "    return str(x)",
        "print(helper(\"bad\"))",
        "print(todos[0][\"title\"], __note__[\"title\"], baseline[\"text\"])",
        "@end",
        "",
        "@unknown thing",
    ];
    let text = format!("{}\n", lines.join("\n"));
    let first = client.open(&uri, 1, &text);
    let first_diags = diagnostics_of(&first);
    assert_eq!(first_diags.len(), 1, "{first_diags:?}");
    assert_eq!(first_diags[0]["source"], "notee");

    // Python diagnostics arrive asynchronously and are merged with NoteE's.
    let published = client.wait_diagnostics_where(&uri, |diags| {
        diags.iter().any(|diag| diag["source"] == "basedpyright")
    });
    let diags = diagnostics_of(&published);
    let parse = diags
        .iter()
        .find(|diag| diag["source"] == "notee")
        .expect("NoteE parse diagnostic is preserved");
    assert_eq!(parse["range"]["start"]["line"], 14);
    assert!(parse["message"]
        .as_str()
        .unwrap()
        .contains("unknown directive"));
    let py_diags: Vec<&Value> = diags
        .iter()
        .filter(|diag| diag["source"] == "basedpyright")
        .collect();
    assert!(!py_diags.is_empty(), "{diags:?}");
    let type_error = py_diags
        .iter()
        .find(|diag| diag["range"]["start"]["line"] == 10)
        .unwrap_or_else(|| panic!("type error mapped to line 10: {py_diags:?}"));
    let message = type_error["message"].as_str().unwrap();
    assert!(
        message.contains("bad") || message.to_lowercase().contains("int"),
        "{message}"
    );
    for diag in &py_diags {
        let line = diag["range"]["start"]["line"].as_u64().unwrap();
        assert!(
            (7..=11).contains(&line),
            "diagnostic leaked outside @py code: {diag}"
        );
    }

    // Re-opening the same URI must not clear Python diagnostics.
    client.notify(
        "textDocument/didOpen",
        json!({"textDocument": {
            "uri": uri,
            "languageId": "markdown",
            "version": 1,
            "text": text
        }}),
    );
    let reopened = client.wait_diagnostics_where(&uri, |diags| {
        diags.iter().any(|diag| diag["source"] == "basedpyright")
    });
    assert!(diagnostics_of(&reopened)
        .iter()
        .any(|diag| diag["source"] == "basedpyright"));

    // Hover on an injected @input variable comes from Python.
    let hover = client.result(
        "textDocument/hover",
        json!({
            "textDocument": {"uri": uri},
            "position": position(7, lines[7], "greeting", 3)
        }),
    );
    let value = hover
        .pointer("/contents/value")
        .and_then(Value::as_str)
        .unwrap_or_else(|| panic!("python hover for greeting: {hover}"));
    assert!(value.contains("greeting"), "{value}");
    assert!(value.contains("str"), "{value}");
    // @query variables are typed as a list of a TypedDict with note fields.
    let hover = client.result(
        "textDocument/hover",
        json!({
            "textDocument": {"uri": uri},
            "position": position(11, lines[11], "todos", 2)
        }),
    );
    let value = hover
        .pointer("/contents/value")
        .and_then(Value::as_str)
        .unwrap_or_else(|| panic!("python hover for todos: {hover}"));
    assert!(value.contains("todos"), "{value}");
    assert!(value.contains("_NoteeQueryNote"), "{value}");

    let position_in_code = position(11, lines[11], "baseline", 2);
    let params = json!({"textDocument": {"uri": uri}, "position": position_in_code});
    let hover = client.result("textDocument/hover", params.clone());
    let ty = hover["contents"]["value"].as_str().unwrap();
    assert!(
        ty.contains("_NoteeQueryNote") && !ty.contains("list["),
        "{ty}"
    );
    let defs = client.result("textDocument/definition", params);
    let def = defs.get(0).unwrap_or(&defs);
    assert_eq!(def["uri"], uri, "{defs}");
    assert_eq!(def["range"]["start"]["line"], 5, "{defs}");

    // __note__ carries the current note's own metadata as _NoteeNote.
    let hover = client.result(
        "textDocument/hover",
        json!({
            "textDocument": {"uri": uri},
            "position": position(11, lines[11], "__note__", 2)
        }),
    );
    let value = hover
        .pointer("/contents/value")
        .and_then(Value::as_str)
        .unwrap_or_else(|| panic!("python hover for __note__: {hover}"));
    assert!(value.contains("__note__"), "{value}");
    assert!(value.contains("_NoteeNote"), "{value}");

    // Completion inside @py comes from Python and maps its edit range back.
    let completion = client.result(
        "textDocument/completion",
        json!({
            "textDocument": {"uri": uri},
            "position": position(7, lines[7], "greeting.", "greeting.".len())
        }),
    );
    let items = completion
        .get("items")
        .and_then(Value::as_array)
        .or_else(|| completion.as_array())
        .unwrap_or_else(|| panic!("python completion items: {completion}"));
    assert!(
        items.iter().any(|item| item["label"] == "upper"),
        "expected str.upper in completion: {completion}"
    );
    let upper = items
        .iter()
        .find(|item| item["label"] == "upper")
        .expect("upper item");
    let resolved = client.result("completionItem/resolve", upper.clone());
    assert_eq!(resolved["label"], "upper");
    // Items that carry a textEdit must have it mapped back to note line 7.
    for item in items {
        if let Some(range) = item
            .pointer("/textEdit/range/start/line")
            .and_then(Value::as_u64)
        {
            assert_eq!(range, 7, "completion edit mapped to line 7: {item}");
        }
    }

    // Go-to-definition for a function defined in the same block maps the
    // virtual document URI back to the note URI.
    let definition = client.result(
        "textDocument/definition",
        json!({
            "textDocument": {"uri": uri},
            "position": position(10, lines[10], "helper", 2)
        }),
    );
    let locations: Vec<Value> = definition
        .as_array()
        .cloned()
        .unwrap_or_else(|| vec![definition.clone()]);
    assert!(
        locations.iter().any(|location| {
            location["uri"] == json!(uri)
                && location
                    .pointer("/range/start/line")
                    .and_then(Value::as_u64)
                    == Some(8)
        }),
        "definition maps back to note line 8: {definition}"
    );

    // Definitions on injected variables/types jump to their note directives
    // instead of leaking virtual header line numbers.
    let header_def = client.result(
        "textDocument/definition",
        json!({
            "textDocument": {"uri": uri},
            "position": position(7, lines[7], "greeting", 3)
        }),
    );
    let header_locations: Vec<Value> = header_def
        .as_array()
        .cloned()
        .unwrap_or_else(|| vec![header_def.clone()]);
    assert!(
        header_locations.iter().any(|location| {
            location["uri"] == json!(uri)
                && location
                    .pointer("/range/start/line")
                    .and_then(Value::as_u64)
                    == Some(3)
        }),
        "injected @input definition maps to its directive line 3: {header_def}"
    );
    let field_def = client.result(
        "textDocument/definition",
        json!({
            "textDocument": {"uri": uri},
            "position": position(11, lines[11], "title", 2)
        }),
    );
    let field_locations: Vec<Value> = field_def
        .as_array()
        .cloned()
        .unwrap_or_else(|| vec![field_def.clone()]);
    assert!(
        field_locations.iter().any(|location| {
            location["uri"] == json!(uri)
                && location
                    .pointer("/range/start/line")
                    .and_then(Value::as_u64)
                    == Some(4)
        }),
        "TypedDict field definition maps to the first @query line 4: {field_def}"
    );

    // Methods outside the proxy whitelist do not leak virtual .md.py URIs.
    let references = client.request(
        "textDocument/references",
        json!({
            "textDocument": {"uri": uri},
            "position": position(10, lines[10], "helper", 2),
            "context": {"includeDeclaration": true}
        }),
    );
    assert_eq!(references["error"]["code"], -32601, "{references}");

    // NoteE hover on a directive still wins outside @py blocks.
    let hover = client.result(
        "textDocument/hover",
        json!({
            "textDocument": {"uri": uri},
            "position": position(0, lines[0], "@property", 2)
        }),
    );
    assert!(hover
        .pointer("/contents/value")
        .and_then(Value::as_str)
        .unwrap()
        .contains("custom properties"));

    // Fixing the Python error clears Python diagnostics while NoteE updates
    // its own.
    let fixed_lines: Vec<&str> = lines
        .iter()
        .map(|line| {
            if *line == "print(helper(\"bad\"))" {
                "print(helper(1))"
            } else if *line == "@unknown thing" {
                "# fixed"
            } else {
                line
            }
        })
        .collect();
    let fixed = format!("{}\n", fixed_lines.join("\n"));
    client.change(&uri, 2, &fixed);
    let cleared = client.wait_diagnostics_where(&uri, |diags| diags.is_empty());
    assert!(diagnostics_of(&cleared).is_empty());

    client.shutdown();
}

#[test]
fn lsp_python_diagnostics_stay_inside_code_lines() {
    if !python_lsp_available() {
        eprintln!("skipping: basedpyright-langserver/pyright-langserver not installed");
        return;
    }
    let vault = setup_vault();
    let root = vault.path();
    let mut client = Client::start(Some(root));
    client.initialize(None);
    let uri = uri_of(root, "unclosed.md");
    let text = "# T\n@py\nx = (\n@end\n\nprose line\n";
    client.open(&uri, 1, text);
    let published = client.wait_diagnostics_where(&uri, |diags| {
        diags.iter().any(|diag| diag["source"] == "basedpyright")
    });
    let diags = diagnostics_of(&published);
    let py_diags: Vec<&Value> = diags
        .iter()
        .filter(|diag| diag["source"] == "basedpyright")
        .collect();
    assert!(!py_diags.is_empty(), "{diags:?}");
    for diag in &py_diags {
        assert_eq!(
            diag["range"]["start"]["line"], 2,
            "Python diagnostic must stay on the @py code line: {diag}"
        );
        assert_eq!(
            diag["range"]["end"]["line"], 2,
            "Python diagnostic end must stay on the @py code line: {diag}"
        );
    }
    client.change(&uri, 2, "# T\n@py\nx = 1\n@end\n\nprose line\n");
    let cleared = client.wait_diagnostics_where(&uri, |diags| diags.is_empty());
    assert!(diagnostics_of(&cleared).is_empty());
    client.shutdown();
}

#[test]
fn lsp_python_crash_clears_stale_diagnostics_and_warns() {
    let vault = setup_vault();
    let root = vault.path();
    let script = root.join("fake_crash.py");
    let script_text = r#"
import json, sys, time
def read():
    headers = {}
    while True:
        line = sys.stdin.buffer.readline()
        if not line:
            return None
        line = line.decode().strip()
        if not line:
            break
        key, value = line.split(":", 1)
        headers[key.lower()] = value.strip()
    return json.loads(sys.stdin.buffer.read(int(headers["content-length"])))
def send(message):
    body = json.dumps(message).encode()
    sys.stdout.buffer.write(b"Content-Length: %d\r\n\r\n" % len(body) + body)
    sys.stdout.buffer.flush()
while True:
    message = read()
    if message is None:
        break
    method = message.get("method")
    msg_id = message.get("id")
    if method == "initialize":
        send({"jsonrpc": "2.0", "id": msg_id, "result": {"capabilities": {}}})
    elif method == "initialized":
        pass
    elif method == "textDocument/didOpen":
        uri = message["params"]["textDocument"]["uri"]
        send({"jsonrpc": "2.0", "method": "textDocument/publishDiagnostics", "params": {
            "uri": uri, "version": 1,
            "diagnostics": [{"range": {"start": {"line": 13, "character": 0},
                                       "end": {"line": 13, "character": 3}},
                             "message": "FAKE-STALE-ERROR", "severity": 1, "source": "fake"}]
        }})
        time.sleep(0.2)
        sys.exit(0)
    elif msg_id is not None:
        send({"jsonrpc": "2.0", "id": msg_id, "result": None})
"#;
    fs::write(&script, script_text).unwrap();
    let env_value = format!("python3 {}", script.display());
    // An explicit command wins over the global switch.
    disable_python(root);
    let mut client = Client::start_with_env(Some(root), &[("NOTEE_PY_LSP", &env_value)]);
    client.initialize(None);
    let uri = uri_of(root, "crash.md");
    let text = "@py\nprint(1)\n@end\n";
    let first = client.open(&uri, 1, text);
    assert!(diagnostics_of(&first).is_empty());
    let with_fake = client.wait_diagnostics_where(&uri, |diags| {
        diags.iter().any(|diag| diag["source"] == "fake")
    });
    assert_eq!(diagnostics_of(&with_fake).len(), 1);

    // After the fake Python server exits, stale diagnostics are cleared and a
    // single degradation warning is shown.
    let cleared = client.wait_diagnostics_where(&uri, |diags| diags.is_empty());
    assert!(diagnostics_of(&cleared).is_empty());
    let warning = client.wait_notification("window/showMessage");
    assert_eq!(warning["params"]["type"], 2);
    assert!(warning["params"]["message"]
        .as_str()
        .unwrap()
        .contains("basedpyright) exited or failed to restart"));

    let changed = client.change(&uri, 2, "@py\nprint(2)\n@end\n");
    assert!(diagnostics_of(&changed).is_empty());
    client.shutdown();
}

#[test]
fn lsp_python_restarts_after_crash() {
    let vault = setup_vault();
    let root = vault.path();
    let script = root.join("fake_restart.py");
    let script_text = r#"
import json, pathlib, sys, time
def read():
    headers = {}
    while True:
        line = sys.stdin.buffer.readline()
        if not line:
            return None
        line = line.decode().strip()
        if not line:
            break
        key, value = line.split(":", 1)
        headers[key.lower()] = value.strip()
    return json.loads(sys.stdin.buffer.read(int(headers["content-length"])))
def send(message):
    body = json.dumps(message).encode()
    sys.stdout.buffer.write(b"Content-Length: %d\r\n\r\n" % len(body) + body)
    sys.stdout.buffer.flush()
count = pathlib.Path(__file__).with_suffix(".count")
first = not count.exists()
if first:
    count.write_text("1")
while True:
    message = read()
    if message is None:
        break
    method = message.get("method")
    msg_id = message.get("id")
    if method == "initialize":
        send({"jsonrpc": "2.0", "id": msg_id, "result": {"capabilities": {}}})
    elif method == "initialized":
        pass
    elif method == "exit":
        break
    elif method == "textDocument/didOpen":
        uri = message["params"]["textDocument"]["uri"]
        if first:
            time.sleep(0.05)
            sys.exit(0)
        send({"jsonrpc": "2.0", "method": "textDocument/publishDiagnostics", "params": {
            "uri": uri, "version": 1,
            "diagnostics": [{"range": {"start": {"line": 13, "character": 0},
                                       "end": {"line": 13, "character": 3}},
                             "message": "RESTARTED-OK", "severity": 1, "source": "fake"}]
        }})
    elif msg_id is not None:
        send({"jsonrpc": "2.0", "id": msg_id, "result": None})
"#;
    fs::write(&script, script_text).unwrap();
    let env_value = format!("python3 {}", script.display());
    let mut client = Client::start_with_env(Some(root), &[("NOTEE_PY_LSP", &env_value)]);
    client.initialize(None);
    let uri = uri_of(root, "restart.md");
    let text = "@py\nprint(1)\n@end\n";
    let first = client.open(&uri, 1, text);
    assert!(diagnostics_of(&first).is_empty());

    // The first fake server exits right after didOpen; the proxy restarts it
    // and reopens the virtual document, so the second server's diagnostics
    // still arrive without reopening the note or the editor.
    let restarted = client.wait_diagnostics_where(&uri, |diags| {
        diags.iter().any(|diag| diag["message"] == "RESTARTED-OK")
    });
    assert_eq!(diagnostics_of(&restarted).len(), 1);
    client.shutdown();
}

#[test]
fn lsp_python_spawn_does_not_block_note_lsp() {
    let vault = setup_vault();
    let root = vault.path();
    let script = root.join("fake_hang.py");
    fs::write(
        &script,
        "import sys\nfor _ in sys.stdin.buffer:\n    pass\n",
    )
    .unwrap();
    let env_value = format!("python3 {}", script.display());
    let mut client = Client::start_with_env(Some(root), &[("NOTEE_PY_LSP", &env_value)]);
    client.initialize(None);
    let uri = uri_of(root, "hang.md");
    let text = "@property collection=\"学习\"\n@py\nprint(1)\n@end\n";
    let started = std::time::Instant::now();
    let published = client.open(&uri, 1, text);
    assert!(diagnostics_of(&published).is_empty());
    let hover = client.result(
        "textDocument/hover",
        json!({
            "textDocument": {"uri": uri},
            "position": position(0, "@property collection=\"学习\"", "@property", 2)
        }),
    );
    assert!(hover
        .pointer("/contents/value")
        .and_then(Value::as_str)
        .unwrap()
        .contains("custom properties"));
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "NoteE LSP was blocked by a hanging Python server: {:?}",
        started.elapsed()
    );
    let py_hover = client.result(
        "textDocument/hover",
        json!({
            "textDocument": {"uri": uri},
            "position": {"line": 2, "character": 1}
        }),
    );
    assert_eq!(py_hover, Value::Null);
    client.shutdown();
}

#[test]
fn lsp_python_proxy_degrades_without_server() {
    let vault = setup_vault();
    let root = vault.path();
    let mut client = Client::start_in(Some(root), &[("NOTEE_PY_LSP", "")], "zh-CN");
    client.initialize(None);
    let uri = uri_of(root, "nopy.md");
    let text = "@property collection=\"学习\"\n@py\nprint(1)\n@end\n";
    let published = client.open(&uri, 1, text);
    assert!(diagnostics_of(&published).is_empty());
    let warning = client.wait_notification("window/showMessage");
    assert_eq!(warning["params"]["type"], 2);
    assert!(warning["params"]["message"]
        .as_str()
        .unwrap()
        .contains("未找到或无法启动 Python 语言服务器（basedpyright"));

    // Python requests return null, NoteE hover still works, and the warning
    // is only emitted once per session.
    let hover = client.result(
        "textDocument/hover",
        json!({
            "textDocument": {"uri": uri},
            "position": {"line": 2, "character": 1}
        }),
    );
    assert_eq!(hover, Value::Null);
    let hover = client.result(
        "textDocument/hover",
        json!({
            "textDocument": {"uri": uri},
            "position": position(0, "@property collection=\"学习\"", "@property", 2)
        }),
    );
    assert!(hover
        .pointer("/contents/value")
        .and_then(Value::as_str)
        .unwrap()
        .contains("自定义属性"));
    client.change(
        &uri,
        2,
        "@property collection=\"学习\"\n@py\nprint(2)\n@end\n",
    );
    // Drain messages queued after the change up to the next response.
    client.result(
        "textDocument/hover",
        json!({
            "textDocument": {"uri": uri},
            "position": position(0, "@property collection=\"学习\"", "@property", 2)
        }),
    );
    assert!(
        !client
            .pending
            .iter()
            .any(|message| message.get("method") == Some(&json!("window/showMessage"))),
        "warning should only be sent once"
    );
    client.shutdown();
}

fn disable_python(root: &Path) {
    let config = root.join("xdg/notee");
    fs::create_dir_all(&config).unwrap();
    fs::write(config.join("settings.toml"), "[lsp]\npython = false").unwrap();
}

#[test]
fn disabled_python_preserves_notee_diagnostics_and_completion() {
    let vault = setup_vault();
    let root = vault.path();
    disable_python(root);
    let mut client = Client::start(Some(root));
    client.initialize(None);
    let uri = uri_of(root, "disabled.md");
    let msg = client.open(
        &uri,
        1,
        "@property collection=\"demo\"\n@py\nprint(1)\n@end\n@unknown thing\n",
    );
    assert!(!diagnostics_of(&msg).is_empty());
    let completion = client.result(
        "textDocument/completion",
        json!({"textDocument":{"uri":uri}, "position":{"line":0,"character":10}}),
    );
    assert!(completion
        .as_array()
        .unwrap()
        .iter()
        .any(|item| item["label"] == "collection"));
    let hover = client.result(
        "textDocument/hover",
        json!({"textDocument":{"uri":uri}, "position":{"line":2,"character":1}}),
    );
    assert_eq!(hover, Value::Null);
    assert!(!client
        .pending
        .iter()
        .any(|msg| msg["method"] == "window/showMessage"));
    client.shutdown();
}
