//! Terminal grid, selection, copy rules and link detection; testable without a window.
//! Must never depend on `gpui`.
//!
//! The grid and the escape sequence parser come from `alacritty_terminal`.
//! Selection and the copy rules are Mimir's own (docs/SPEC.md, section
//! "Terminal und Copy/Paste"): selection, scrollback and clipboard always
//! belong to Mimir, never to the program in the pane.

mod backlog;
mod copy;
mod guard;
mod host_clipboard;
mod keys;
pub mod limits;
pub mod links;
mod mouse;
pub mod palette;
mod paste;
pub mod references;
mod requests;
mod search;
mod selection;
mod sieve;
mod terminal;

pub use backlog::Backlog;
pub use copy::{as_one_line, without_box_frame};
pub use host_clipboard::{host_may_write, MAX_HOST_CLIPBOARD_BYTES};
pub use keys::{encode_key, KeyModifiers};
/// What Mimir says about the output of a pane beside the output
/// ([`Terminal::mark`]).
pub use mimir_proto::PaneMark as Mark;
pub use links::{link_at, links_in_rows, Link};
pub use mouse::{encode_mouse, MouseAction, MouseButton, MouseModes, MouseReporting};
pub use palette::{default_color, Rgb};
pub use paste::{clean_paste, encode_paste, Paste};
pub use references::{reference_at, references, GridReference, Reference, ReferenceSign};
pub use search::{search, search_rows, RowChar, SearchMatch, MAX_SEARCH_MATCHES};
pub use selection::{GridPoint, Selection};
pub use terminal::{
    CommandOutput, Copied, HyperlinkSpan, NumberedLine, Run, Terminal, TerminalEvent,
    TerminalOptions, MAX_COLUMNS, MAX_SCREEN_LINES,
};
