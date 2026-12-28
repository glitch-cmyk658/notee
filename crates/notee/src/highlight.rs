//! TUI syntax highlighting, line wrapping and link-aware reader layout.

mod layout;
mod line;
mod markdown;
mod palette;
mod python;
mod scan;
#[cfg(test)]
mod tests;

use ratatui::style::Style;

#[derive(Debug, Clone, Default)]
pub struct RowPiece {
    pub text: String,
    pub link: Option<usize>,
    pub style: Style,
}

#[derive(Debug, Clone, Default)]
pub struct VisualRow {
    pub pieces: Vec<RowPiece>,
    /// 1-based source line this row belongs to (wrapped rows share a line).
    pub line: usize,
}

#[derive(Debug, Clone)]
pub struct ReaderLayout {
    pub width: usize,
    pub rows: Vec<VisualRow>,
}

pub use layout::build_reader_layout;
