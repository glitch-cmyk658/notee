use std::fs::{self, File};
use std::io::{ErrorKind, Write};

use notee_core::{run_reviewed_note, NoteeError, RunOptions};

use crate::{settings::Timeouts, Cli, Outcome};

const BOARD: &str = include_str!("../../../examples/tasks/board.md");
const RERUN: &str = "请先确认看板代码可信，再运行 notee run notee-demo/board.md";

pub fn run(cli: &Cli, timeouts: Timeouts) -> Result<Outcome, NoteeError> {
    if cli.root.is_some() {
        return Err(NoteeError::Invalid(
            "demo 固定在当前目录创建 notee-demo/，请去掉 --root".into(),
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
            NoteeError::Invalid(format!(
                "notee-demo 已存在，未写入或执行。{RERUN}，或换个目录试用。"
            ))
        } else {
            NoteeError::io(root.display(), e)
        }
    })?;
    for (name, text) in [
        (".notee", ""),
        ("demo.md", include_str!("../../../examples/tasks/demo.md")),
        ("docs.md", include_str!("../../../examples/tasks/docs.md")),
        (
            "release.md",
            include_str!("../../../examples/tasks/release.md"),
        ),
        ("board.md", BOARD),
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
    let report = run_reviewed_note(&note, BOARD, &opts).inspect_err(|_| {
        if !cli.json {
            eprintln!("已创建 notee-demo/。{RERUN}");
        }
    })?;
    Ok(Outcome::from_run("demo", &note, report))
}

pub fn guidance(ok: bool) {
    if ok {
        println!("\n打开 notee-demo/demo.md，把 status=\"todo\" 改成 status=\"done\" 并保存。");
        println!("再运行 notee run notee-demo/board.md，看看还剩几项待办。");
    } else {
        eprintln!("已创建 notee-demo/。{RERUN}");
    }
}
