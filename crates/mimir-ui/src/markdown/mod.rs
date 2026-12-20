//! Agent answers: Markdown shown as formatted text that can be selected with
//! the mouse and copied (docs/SPEC.md, section "Agent-Panel").

mod document;
mod view;

pub use document::{Block, BlockKind, DocPoint, Document, InlineStyle, Link, Span};
pub use view::{
    init, stops_of, tidy_links, Copy, MarkdownEvent, MarkdownStop, MarkdownView, Names, TextLink,
    COPIED_FOR, SELECTION_BACKGROUND,
};
