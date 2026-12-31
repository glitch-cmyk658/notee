use notee_core::{language::Language, parse_links, parse_note, parse_note_errors_in};

#[test]
fn declaration_matches_wikilink_rules_and_ignores_examples() {
    let text = "\u{feff}@depends src = [[ Sample data | 表 1 ]]\r\n\
        ```md\n@depends skip = [[skip]]\n```\n\\@depends prose = [[doc]]\n\
        @py\n@depends fake = [[skip]]\n@end\n";
    let doc = parse_note(text).unwrap();
    assert_eq!(doc.depends.len(), 1);
    let dep = &doc.depends[0];
    assert_eq!(dep.line, 1);
    assert_eq!(dep.var, "src");
    assert_eq!(dep.link.target, "Sample data");
    assert_eq!(dep.link.display.as_deref(), Some("表 1"));
    let links = parse_links(text);
    assert_eq!(links[0].link, dep.link);
    assert_eq!(links.len(), 2);
}

#[test]
fn requires_one_whole_note_and_an_executable_manual_consumer() {
    for link in [
        "",
        "data",
        "[[ ]]",
        "[[|alias]]",
        "[[#head]]",
        "[[data#]]",
        "[[A#head|display]]",
        "[[A]][[B]]",
        "prefix [[A]]",
        "[[A]] tail",
        "[[a [[b]]",
        "[[a]",
    ] {
        let source = format!("@depends x = {link}\n@py\npass\n@end");
        let en = parse_note_errors_in(&source, Language::English);
        let zh = parse_note_errors_in(&source, Language::Chinese);
        assert_eq!(en.len(), 1, "{link}");
        assert!(en[0].message.contains("whole-note"));
        assert!(zh[0].message.contains("整篇"));
    }
    let dep = "@depends x = [[A]]";
    assert!(parse_note(dep).unwrap_err().message.contains("@py"));
    for header in [
        format!("{dep}\n@trigger at 12:00"),
        format!("@trigger at 12:00\n{dep}"),
    ] {
        let err = parse_note(&format!("{header}\n@py\npass\n@end")).unwrap_err();
        assert!(err.message.contains("@trigger"));
    }
}

#[test]
fn all_injected_variables_share_one_namespace_in_both_orders() {
    for var in [
        "class", "a-b", "x y", "__file__", "__note__", "__name__", "9x",
    ] {
        assert!(parse_note(&format!("@depends {var} = [[x]]\n@py\npass\n@end")).is_err());
    }
    let dep = "@depends x = [[A]]";
    for other in ["@input x", "@query x = tag=abc", "@depends x = [[B]]"] {
        for header in [format!("{other}\n{dep}"), format!("{dep}\n{other}")] {
            let err = parse_note(&format!("{header}\n@py\npass\n@end")).unwrap_err();
            assert_eq!(err.line, 2);
            assert!(err.message.contains("@depends x"));
        }
    }
}
