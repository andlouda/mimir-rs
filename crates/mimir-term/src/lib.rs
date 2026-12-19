//! Terminal grid, selection, copy rules and link detection; testable without a window.
//! Must never depend on `gpui`.
//!
//! The grid and the escape sequence parser come from `alacritty_terminal`.
//! Selection and the copy rules are Mimir's own (docs/SPEC.md, section
//! "Terminal und Copy/Paste"): selection, scrollback and clipboard always
//! belong to Mimir, never to the program in the pane.

mod keys;
pub mod palette;
mod paste;
mod selection;
mod terminal;

pub use keys::{encode_key, KeyModifiers};
pub use palette::{default_color, Rgb};
pub use paste::{encode_paste, Paste};
pub use selection::{GridPoint, Selection};
pub use terminal::{
    CommandOutput, Run, Terminal, TerminalEvent, TerminalOptions, MAX_COLUMNS, MAX_SCREEN_LINES,
};
