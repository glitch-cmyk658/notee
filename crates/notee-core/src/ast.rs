use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Document {
    pub blocks: Vec<CodeBlock>,
    pub inputs: Vec<InputDecl>,
    pub queries: Vec<QueryDecl>,
    pub depends: Vec<DependsDecl>,
    pub property: NoteProperty,
    pub triggers: Vec<Trigger>,
    pub output: Option<String>,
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
pub struct DependsDecl {
    pub var: String,
    pub link: crate::links::WikiLink,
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
    /// Custom `@property` conditions, ANDed with each other and with
    /// collection/tag conditions.
    pub properties: Vec<PropertyCondition>,
    pub sort: SortOrder,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PropertyCondition {
    pub key: String,
    pub op: PropertyOp,
    /// Candidate values for this condition (ORed within one condition).
    pub values: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PropertyOp {
    #[serde(rename = "=")]
    Eq,
    #[serde(rename = "!=")]
    Ne,
    #[serde(rename = ">")]
    Gt,
    #[serde(rename = ">=")]
    Ge,
    #[serde(rename = "<")]
    Lt,
    #[serde(rename = "<=")]
    Le,
}

impl PropertyOp {
    pub fn as_str(self) -> &'static str {
        match self {
            PropertyOp::Eq => "=",
            PropertyOp::Ne => "!=",
            PropertyOp::Gt => ">",
            PropertyOp::Ge => ">=",
            PropertyOp::Lt => "<",
            PropertyOp::Le => "<=",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum SortOrder {
    #[default]
    MtimeDesc,
    MtimeAsc,
    TitleAsc,
    TitleDesc,
    PathAsc,
    PathDesc,
    PropertyAsc(String),
    PropertyDesc(String),
}

impl SortOrder {
    pub fn as_str(&self) -> String {
        match self {
            SortOrder::MtimeDesc => "-mtime".to_string(),
            SortOrder::MtimeAsc => "mtime".to_string(),
            SortOrder::TitleAsc => "title".to_string(),
            SortOrder::TitleDesc => "-title".to_string(),
            SortOrder::PathAsc => "path".to_string(),
            SortOrder::PathDesc => "-path".to_string(),
            SortOrder::PropertyAsc(key) => key.clone(),
            SortOrder::PropertyDesc(key) => format!("-{key}"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct NoteProperty {
    pub collection: Option<String>,
    pub tags: Vec<String>,
    /// Arbitrary `key="value"` properties (BTreeMap keeps output sorted).
    pub properties: BTreeMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Trigger {
    At(String),
    EveryDay(String),
    Cron(String),
}
