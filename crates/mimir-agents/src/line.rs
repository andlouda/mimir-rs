//! One plain line out of text that came from a session file.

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
        if character.is_control() || is_hidden(character) {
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

/// The marks and overrides of the writing direction, the characters without
/// width, the fillers that show as nothing, and the invisible tags. The
/// separators of lines and paragraphs (U+2028, U+2029) are not here: they
/// are white space and become a space.
fn is_hidden(character: char) -> bool {
    matches!(
        character,
        '\u{00AD}'
            | '\u{061C}'
            | '\u{115F}'
            | '\u{1160}'
            | '\u{180E}'
            | '\u{200B}'..='\u{200F}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2060}'..='\u{206F}'
            | '\u{3164}'
            | '\u{FEFF}'
            | '\u{FFA0}'
            | '\u{FFF9}'..='\u{FFFB}'
            | '\u{E0000}'..='\u{E007F}'
    )
}
