//! Terminal grid, selection, copy rules and link detection; testable without a window.
//! Must never depend on `gpui`.
//!
//! The grid and the escape sequence parser come from `alacritty_terminal`.
//! Selection and the copy rules are Mimir's own (docs/SPEC.md, section
//! "Terminal und Copy/Paste"): selection, scrollback and clipboard always
//! belong to Mimir, never to the program in the pane.

mod selection;
mod terminal;

pub use selection::{GridPoint, Selection};
pub use terminal::Terminal;
