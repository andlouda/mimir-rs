//! Text that came from a session file, as it leaves this crate: one plain
//! line for a name ([`one_line`]), or the text as it is up to a limit for
//! what its reader has to see exactly ([`unchanged_up_to`]).

use mimir_proto::hidden::is_hidden;

/// `text` as one line of at most `limit` characters, for a place where a
/// name or a short note is shown as it is and not as Markdown.
///
/// - Every run of spaces, tabs and line breaks becomes one space, and none
///   stands at the start or at the end.
/// - Control characters are left out: they steer a terminal.
/// - Characters that turn the direction of writing or take no room are left
///   out: with them one line can look like another.
/// - What goes beyond the limit is cut off, and `…` stands for it. The cut
///   text is not read further than it is kept.
pub(crate) fn one_line(text: &str, limit: usize) -> String {
    let mut line = String::new();
    let mut kept = 0;
    // A space is owed before the next character that shows.
    let mut gap = false;
    for character in text.chars() {
        if character.is_whitespace() {
            gap = kept > 0;
            continue;
        }
        // The separators of lines and paragraphs are white space and became
        // a space above.
        if is_hidden(character) {
            continue;
        }
        let needed = if gap { 2 } else { 1 };
        if kept + needed > limit {
            line.push('…');
            break;
        }
        if gap {
            line.push(' ');
            gap = false;
        }
        line.push(character);
        kept += needed;
    }
    line
}

/// `text` exactly as it is, if it has at most `limit` bytes. Of a longer one
/// the beginning: as many whole characters as fit into `limit` bytes, and
/// `mark` after them, which says that the text went on.
///
/// Nothing is cleaned here. This is for text that is shown where the user
/// decides about it (the command of a tool call): what does not show in it
/// is made visible by the one who shows it, and would be lost if it were
/// left out here.
pub(crate) fn unchanged_up_to(text: &str, limit: usize, mark: &str) -> String {
    if text.len() <= limit {
        return text.to_owned();
    }
    // Byte 0 is a boundary: the search ends there at the latest.
    let mut end = limit;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    let mut kept = String::with_capacity(end + mark.len());
    kept.push_str(&text[..end]);
    kept.push_str(mark);
    kept
}
