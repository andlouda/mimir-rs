//! Agent answers: Markdown shown as formatted text that can be selected with
//! the mouse and copied (docs/SPEC.md, section "Agent-Panel").

mod document;
mod view;

pub use document::{Block, BlockKind, DocPoint, Document, InlineStyle, Span};
pub use view::{init, Copy, MarkdownView, SELECTION_BACKGROUND};
