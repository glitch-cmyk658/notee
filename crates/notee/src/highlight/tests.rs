use notee_core::parse_links;
use ratatui::style::{Color, Modifier, Style};

use super::line::highlight_line;
use super::palette::{fg, heading_style, st};
use super::scan::HighlightState;
use super::*;

fn style_at(line: &str, styles: &[Style], needle: &str) -> Style {
    let start = line.find(needle).unwrap();
    styles[line[..start].chars().count()]
}

fn keyword_style() -> Style {
    st(Color::Magenta, true, false, false)
}

#[test]
fn markdown_and_python_highlighting() {
    let mut state = HighlightState::default();
    let line = "## 标题 text";
    let styles = highlight_line(line, &mut state);
    assert_eq!(styles[0], fg(Color::DarkGray));
    assert_eq!(style_at(line, &styles, "标题 text"), heading_style(2));
    assert_eq!(heading_style(1), heading_style(6));
    assert_eq!(heading_style(3), st(Color::Cyan, true, false, false));

    let line = "a `code` **bold** *ital* _em_ ~~del~~ snake_case_name";
    let styles = highlight_line(line, &mut state);
    assert_eq!(style_at(line, &styles, "`code`"), fg(Color::Green));
    assert_eq!(
        style_at(line, &styles, "**bold**"),
        Style::default().add_modifier(Modifier::BOLD)
    );
    assert_eq!(
        style_at(line, &styles, "*ital*"),
        Style::default().add_modifier(Modifier::ITALIC)
    );
    assert_eq!(
        style_at(line, &styles, "~~del~~"),
        Style::default().add_modifier(Modifier::CROSSED_OUT)
    );
    assert_eq!(style_at(line, &styles, "snake_case_name"), Style::default());

    let line = "> 引用 **粗体** `代码`";
    let styles = highlight_line(line, &mut state);
    assert_eq!(styles[0], fg(Color::Cyan));
    assert_eq!(
        style_at(line, &styles, "引用"),
        st(Color::DarkGray, false, true, false)
    );
    assert_eq!(
        style_at(line, &styles, "**粗体**"),
        st(Color::DarkGray, false, true, false).add_modifier(Modifier::BOLD)
    );
    assert_eq!(style_at(line, &styles, "`代码`"), fg(Color::Green));

    let line = r#"@property collection="AI笔记" tag="自动化","示例""#;
    let styles = highlight_line(line, &mut state);
    assert_eq!(style_at(line, &styles, "@property"), keyword_style());
    assert_eq!(style_at(line, &styles, "\"AI笔记\""), fg(Color::Green));
    assert_eq!(style_at(line, &styles, "collection"), Style::default());

    let line = "@trigger every day 09:00";
    let styles = highlight_line(line, &mut state);
    assert_eq!(style_at(line, &styles, "@trigger"), keyword_style());
    assert_eq!(style_at(line, &styles, "09"), fg(Color::Yellow));
    assert_eq!(style_at(line, &styles, ":00"), Style::default());

    let escaped = r#"\@property not="directive""#;
    let styles = highlight_line(escaped, &mut state);
    assert_eq!(style_at(escaped, &styles, "@property"), Style::default());

    // Only up to 3 leading spaces open/close a fence (matches Rust parser).
    highlight_line("   ```python", &mut state);
    assert!(state.fence.is_some());
    let styles = highlight_line("    ```", &mut state);
    assert!(state.fence.is_some());
    assert!(styles.iter().all(|&s| s == Style::default()));
    let line = "def greet(name): return \"hi\"  # note";
    let styles = highlight_line(line, &mut state);
    assert_eq!(style_at(line, &styles, "def"), keyword_style());
    assert_eq!(style_at(line, &styles, "greet"), fg(Color::Cyan));
    assert_eq!(style_at(line, &styles, "\"hi\""), fg(Color::Green));
    assert_eq!(
        style_at(line, &styles, "# note"),
        st(Color::DarkGray, false, true, false)
    );
    assert!(highlight_line("   ```   ", &mut state)
        .iter()
        .all(|&s| s == fg(Color::DarkGray)));
    assert!(state.fence.is_none());

    let line = "@py";
    assert!(highlight_line(line, &mut state)
        .iter()
        .all(|&s| s == keyword_style()));
    let line = "if x == 1:  # c";
    let styles = highlight_line(line, &mut state);
    assert_eq!(style_at(line, &styles, "if"), keyword_style());
    assert_eq!(style_at(line, &styles, "1"), fg(Color::Yellow));
    // Indented `@end` is Python code, not the block terminator.
    let line = "  @end";
    let styles = highlight_line(line, &mut state);
    assert!(state.py);
    assert_eq!(style_at(line, &styles, "@end"), Style::default());
    // Trailing whitespace after a column-0 `@end` still closes the block.
    let line = "@end  ";
    let styles = highlight_line(line, &mut state);
    assert!(!state.py);
    assert_eq!(style_at(line, &styles, "@end"), keyword_style());
    // Indented `@py` is not a directive at all.
    let line = "  @py";
    let styles = highlight_line(line, &mut state);
    assert!(!state.py);
    assert_eq!(style_at(line, &styles, "@py"), Style::default());

    // Python roles: keywords/constants/builtins/function calls/strings.
    assert_eq!(highlight_line("@py", &mut state), vec![keyword_style(); 3]);
    let line = "result = print(str(health))";
    let styles = highlight_line(line, &mut state);
    assert_eq!(style_at(line, &styles, "print"), fg(Color::Blue));
    assert_eq!(style_at(line, &styles, "str"), fg(Color::Blue));
    assert_eq!(style_at(line, &styles, "result"), Style::default());
    let line = "if ok and not done: greet( x )";
    let styles = highlight_line(line, &mut state);
    assert_eq!(style_at(line, &styles, "if"), keyword_style());
    assert_eq!(style_at(line, &styles, "greet"), fg(Color::Cyan));
    assert_eq!(style_at(line, &styles, "done"), Style::default());
    let line = "path = Path.home() / self.dir";
    let styles = highlight_line(line, &mut state);
    assert_eq!(style_at(line, &styles, "Path"), fg(Color::Blue));
    assert_eq!(style_at(line, &styles, "home"), fg(Color::Cyan));
    assert_eq!(style_at(line, &styles, "self"), fg(Color::Blue));
    let line = "flag = True; n = None; m = 25";
    let styles = highlight_line(line, &mut state);
    assert_eq!(style_at(line, &styles, "True"), fg(Color::Yellow));
    assert_eq!(style_at(line, &styles, "None"), fg(Color::Yellow));
    assert_eq!(style_at(line, &styles, "25"), fg(Color::Yellow));

    // Triple-quoted strings continue across lines.
    let line = "s = \"\"\"多行";
    let styles = highlight_line(line, &mut state);
    assert_eq!(style_at(line, &styles, "\"\"\"多行"), fg(Color::Green));
    assert_eq!(state.triple, Some('"'));
    let line = "字符串\"\"\" + x";
    let styles = highlight_line(line, &mut state);
    assert_eq!(style_at(line, &styles, "字符串\"\"\""), fg(Color::Green));
    assert_eq!(style_at(line, &styles, "x"), Style::default());
    assert_eq!(state.triple, None);

    // An unclosed @py block runs to the end of the text.
    let mut state = HighlightState::default();
    highlight_line("@py", &mut state);
    highlight_line("x = 1", &mut state);
    assert!(state.py);
}

#[test]
fn reader_layout_wraps_links_and_lines() {
    let text = "# 标题 [[目标笔记|显示文本]]\n> 引用 **粗体** 与 `代码`\n- [x] [[链接|显示]]\n";
    let occurrences = parse_links(text);
    let layout = build_reader_layout(text, 7, &occurrences);
    for row in &layout.rows {
        let width: usize = row.pieces.iter().map(|p| crate::ui::width(&p.text)).sum();
        assert!(width <= 7, "row too wide: {width}");
    }
    for (index, expected) in ["[[目标笔记|显示文本]]", "[[链接|显示]]"]
        .iter()
        .enumerate()
    {
        let joined: String = layout
            .rows
            .iter()
            .flat_map(|r| r.pieces.iter())
            .filter(|p| p.link == Some(index))
            .map(|p| p.text.as_str())
            .collect();
        assert_eq!(&joined, expected);
    }
}
