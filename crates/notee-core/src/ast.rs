use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Document {
    pub blocks: Vec<CodeBlock>,
    pub inputs: Vec<InputDecl>,
    pub queries: Vec<QueryDecl>,
    pub property: NoteProperty,
    pub triggers: Vec<Trigger>,
    pub output: Option<String>,
    /// `@notify` body; `Some("")` for a bare `@notify` (derive from stdout).
    pub notify: Option<String>,
    pub title: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodeBlock {
    pub lang: String,
    pub code: String,
    /// 1-based line number of the first code line in the source note.
    pub start_line: usize,
    /// 1-based line number of the closing `@end`.
    pub end_line: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InputDecl {
    pub name: String,
    pub default: Option<String>,
    pub line: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueryDecl {
    pub var: String,
    pub filter: QueryFilter,
    pub line: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct QueryFilter {
    /// Any of these collections matches. Empty means no collection condition.
    pub collections: Vec<String>,
    /// Any of these tags matches. Empty means no tag condition.
    pub tags: Vec<String>,
    pub sort: SortOrder,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SortOrder {
    #[default]
    MtimeDesc,
    MtimeAsc,
    TitleAsc,
    TitleDesc,
    PathAsc,
    PathDesc,
}

impl SortOrder {
    pub fn as_str(self) -> &'static str {
        match self {
            SortOrder::MtimeDesc => "-mtime",
            SortOrder::MtimeAsc => "mtime",
            SortOrder::TitleAsc => "title",
            SortOrder::TitleDesc => "-title",
            SortOrder::PathAsc => "path",
            SortOrder::PathDesc => "-path",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct NoteProperty {
    pub collection: Option<String>,
    pub tags: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Trigger {
    At(String),
    EveryDay(String),
    Cron(String),
}
