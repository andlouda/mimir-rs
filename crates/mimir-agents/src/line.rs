//! One plain line out of text that came from a session file.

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
