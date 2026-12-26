//! The text of a command as Mimir shows it: the one rule for what a tool
//! of an agent was called on (docs/SPEC.md, "Agentenmanagement", "Inbox").
//!
//! # The rule
//!
//! What an agent wants to run comes out of its session file exactly as it
//! was written: `mimir-agents` hands it on unchanged, line breaks, control
//! characters and characters without width included, and cuts it only past
//! [`COMMAND_HANDED_ON`] bytes. It is cleaned here, where it is shown, and
//! nowhere before: a character that was left out on the way could not be
//! made visible any more, and a line break that became a blank made two
//! commands read as one.
//!
//! There are two forms, and both write what does not show through the one
//! function of the program that does that for a text the user decides about
//! ([`visible_text`]):
//!
//! - [`shown_exactly`], for the inbox: the whole command, on the lines it
//!   has.
//! - [`shown_on_one_line`], for the row of a tool call in the agent panel:
//!   the beginning, with a sign in the place of every line break.
//!
//! No other place shows such a text, and none shows it as it came.

use rust_i18n::t;

use crate::workspace::visible_text;

/// The most characters of a command that the inbox shows. A command longer
/// than that is no command a person reads in a list; the rest is counted,
/// so that nobody takes the part for the whole.
pub const COMMAND_SHOWN: usize = 4096;

/// How many bytes of a command reach the window at most: what
/// `mimir_agents::MAX_TOOL_BYTES` says. A text longer than this is one the
/// reader of the session cut. (The window does not depend on that crate;
/// `tests/command_text.rs` holds the two numbers together.)
pub const COMMAND_HANDED_ON: usize = 4 * COMMAND_SHOWN;

/// What stands at the end of a command the reader of the session cut:
/// `mimir_agents::TOOL_CUT_MARK`, held together by the same test.
pub const HANDED_ON_CUT_MARK: &str = " \u{2026}";

/// The most characters of a command in the row of a tool call in the agent
/// panel. The row is one line that is cut at the edge of the panel anyway.
pub const TOOL_ROW_SHOWN: usize = 200;

/// What stands at the end of the row of a tool call where the command goes
/// on.
pub const TOOL_ROW_MORE: char = '\u{2026}';

/// A command as the inbox shows it, exactly.
///
/// - A line break of the command stays a line break: two commands stand on
///   two lines.
/// - Everything else that does not show, or that misleads, is written as
///   [`visible_text`] writes it: a control character as its key, a
///   character without width or one that turns the writing around as its
///   code, a tab and a long run of blanks as a sign.
/// - Past [`COMMAND_SHOWN`] characters the rest is counted and not shown.
///   Where the reader of the session had cut the command already, the count
///   says that it is the least.
pub fn shown_exactly(text: &str) -> String {
    let cut = text.char_indices().nth(COMMAND_SHOWN).map(|(at, _)| at);
    let (head, rest) = match cut {
        Some(at) => text.split_at(at),
        None => (text, ""),
    };
    let mut shown = String::with_capacity(head.len());
    for (number, line) in head.split('\n').enumerate() {
        if number > 0 {
            shown.push('\n');
        }
        shown.push_str(&visible_text(line));
    }
    if !rest.is_empty() {
        shown.push(' ');
        if text.len() > COMMAND_HANDED_ON {
            // The mark of the cut is no part of the command.
            let known = rest.strip_suffix(HANDED_ON_CUT_MARK).unwrap_or(rest);
            shown.push_str(&t!("inbox.command_more_cut", count = known.len()));
        } else {
            shown.push_str(&t!("inbox.command_more", count = rest.len()));
        }
    }
    shown
}

/// A command as the row of a tool call shows it: its first
/// [`TOOL_ROW_SHOWN`] characters on one line, written by [`visible_text`].
/// A line break is the sign of the return key, so that a second command
/// is seen to be one; where the command goes on, [`TOOL_ROW_MORE`] stands
/// at the end.
pub fn shown_on_one_line(text: &str) -> String {
    let cut = text.char_indices().nth(TOOL_ROW_SHOWN).map(|(at, _)| at);
    let (head, more) = match cut {
        Some(at) => (&text[..at], true),
        None => (text, false),
    };
    let mut shown = visible_text(head);
    if more {
        shown.push(TOOL_ROW_MORE);
    }
    shown
}
