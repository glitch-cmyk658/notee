use std::fs::{self, File};
use std::io::{ErrorKind, Write};

use notee_core::{exec::run_reviewed_note_in, NoteeError, RunOptions};

use crate::{
    language::Language,
    settings::{self, Timeouts},
    Cli, Outcome,
};

fn recovery(lang: Language) -> &'static str {
    lang.text("已创建 notee-demo/。请先确认看板代码可信，再运行 notee run notee-demo/board.md",
              "Created notee-demo/. Review the board code first. If you trust it, run notee run notee-demo/board.md")
}

pub fn run(cli: &Cli) -> Result<(Outcome, Language), NoteeError> {
    let settings = settings::global()?;
    let lang = cli.lang.unwrap_or(settings.language).resolve();
    let timeouts = match cli.timeout {
        Some(seconds) => Timeouts::load(Some(seconds))?,
        None => Timeouts::from_global(&settings)?,
    };
    let board = lang.text(
        include_str!("../../../examples/tasks/board.md"),
        include_str!("../../../examples/tasks-en/board.md"),
    );
    if cli.root.is_some() {
        return Err(NoteeError::Invalid(
            lang.text(
                "demo 固定在当前目录创建 notee-demo/，请去掉 --root",
                "demo creates notee-demo/ in the current directory. Remove --root.",
            )
            .into(),
        ));
    }
    let root = std::env::current_dir()
        .map_err(|e| NoteeError::io(".", e))?
        .join("notee-demo");
    // Reserve the name once. Never reuse an existing directory, even an empty one.
    let mut dir = fs::DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut dir, 0o700);
    dir.create(&root).map_err(|e| {
        if e.kind() == ErrorKind::AlreadyExists {
            NoteeError::Invalid(lang.text(
                "notee-demo 已存在，未写入或执行。请先确认看板代码可信，再运行 notee run notee-demo/board.md，或换个目录试用。",
                "notee-demo already exists. Nothing was written or run. Try another directory, or review the board and run notee run notee-demo/board.md if you trust it."
            ).into())
        } else {
            NoteeError::io(root.display(), e)
        }
    })?;
    for (name, text) in [
        (".notee", ""),
        (
            "demo.md",
            lang.text(
                include_str!("../../../examples/tasks/demo.md"),
                include_str!("../../../examples/tasks-en/demo.md"),
            ),
        ),
        (
            "docs.md",
            lang.text(
                include_str!("../../../examples/tasks/docs.md"),
                include_str!("../../../examples/tasks-en/docs.md"),
            ),
        ),
        (
            "release.md",
            lang.text(
                include_str!("../../../examples/tasks/release.md"),
                include_str!("../../../examples/tasks-en/release.md"),
            ),
        ),
        ("board.md", board),
    ] {
        let path = root.join(name);
        File::create_new(&path)
            .and_then(|mut file| file.write_all(text.as_bytes()))
            .map_err(|e| NoteeError::io(path.display(), e))?;
    }
    let note = root.join("board.md");
    let opts = RunOptions {
        timeout: timeouts.for_root(&root)?,
        root,
        python: cli.python.clone(),
        inputs: Default::default(),
        trigger: None,
    };
    let report = run_reviewed_note_in(&note, board, &opts, lang).inspect_err(|_| {
        if !cli.json {
            eprintln!("{}", recovery(lang));
        }
    })?;
    Ok((Outcome::from_run("demo", &note, report), lang))
}

pub fn guidance(lang: Language, ok: bool) {
    if ok {
        println!("\n{}", lang.text(
            "打开 notee-demo/demo.md，把 status=\"todo\" 改成 status=\"done\" 并保存。\n再运行 notee run notee-demo/board.md，看看还剩几项待办。",
            "In notee-demo/demo.md, change status=\"todo\" to status=\"done\" and save.\nRun notee run notee-demo/board.md again to see what's left."
        ));
    } else {
        eprintln!("{}", recovery(lang));
    }
}
