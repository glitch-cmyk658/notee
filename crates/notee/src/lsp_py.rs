//! Python language-server proxy helpers for `notee lsp`.
//!
//! NoteE notes live in Markdown, so running a Python language server directly
//! on the note would not work. Instead we flatten every `@py ... @end` block
//! (including an unclosed trailing block while the user is typing) into a
//! virtual Python document whose lines line up with the note, prepend a short
//! header that declares the injected `@input` / `@query` variables, and map
//! positions, ranges, URIs and diagnostics between the two views.

mod map;
pub(crate) mod process;
mod server;
mod translate;
mod virtual_doc;

#[allow(unused_imports)]
pub use map::DocMap;
#[allow(unused_imports)]
pub use process::{find_in_path, python_lsp_command, PY_LSP_ENV};
#[allow(unused_imports)]
pub use server::{PyEvent, PyServer};
#[allow(unused_imports)]
pub use translate::{
    completion_for_python, translate_completion, translate_definition, translate_diagnostics,
    translate_hover, translate_resolved_item,
};
#[allow(unused_imports)]
pub use virtual_doc::{build_virtual, VirtualDoc};

#[cfg(test)]
mod tests;
