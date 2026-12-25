//! Text of one line: what is taken, and where its characters and words begin.

use super::*;

/// `text` as a field takes it: one line of it, and no more than `room`
/// bytes.
///
/// A line break becomes one space, a tab becomes a space, every other
/// control character is dropped. What does not fit is left out; the cut
/// never splits a character.
pub(super) fn clean(text: &str, room: usize) -> String {
    // Room for all of it from the start: what is kept is never longer
    // than what came, so the bytes are written once and never moved.
    let mut line = String::with_capacity(text.len().min(room));
    let mut characters = text.chars().peekable();
    while let Some(character) = characters.next() {
        let kept = match character {
            // The two characters that end a line on Windows are one break.
            '\r' => {
                if characters.peek() == Some(&'\n') {
                    characters.next();
                }
                ' '
            }
            '\n' | '\t' | '\u{b}' | '\u{c}' | '\u{85}' | '\u{2028}' | '\u{2029}' => ' ',
            other if other.is_control() => continue,
            other => other,
        };
        if line.len() + kept.len_utf8() > room {
            break;
        }
        line.push(kept);
    }
    line
}

/// `text` as one line: a line break becomes one space, a tab becomes a
/// space, every other control character is dropped.
pub fn single_line(text: &str) -> String {
    clean(text, usize::MAX)
}

/// The last character boundary of `text` at or before `offset`.
pub(super) fn floor_boundary(text: &str, offset: usize) -> usize {
    let mut offset = offset.min(text.len());
    while !text.is_char_boundary(offset) {
        offset -= 1;
    }
    offset
}

/// Where the character before `offset` starts.
pub(super) fn previous(text: &str, offset: usize) -> usize {
    text[..offset]
        .char_indices()
        .next_back()
        .map_or(0, |(index, _)| index)
}

/// Where the character at `offset` ends.
pub(super) fn following(text: &str, offset: usize) -> usize {
    text[offset..]
        .chars()
        .next()
        .map_or(text.len(), |character| offset + character.len_utf8())
}

/// What a character is for stepping over words and for selecting one.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Class {
    /// Letters of any script, digits and the underscore.
    Word,
    Space,
    /// Punctuation, symbols, emoji.
    Other,
}

pub(super) fn class(character: char) -> Class {
    if character.is_alphanumeric() || character == '_' {
        Class::Word
    } else if character.is_whitespace() {
        Class::Space
    } else {
        Class::Other
    }
}

/// Where a step to the left over a word ends: at the start of the word that
/// `offset` is in or behind.
pub(super) fn word_start_before(text: &str, offset: usize) -> usize {
    let mut start = offset;
    let mut in_word = false;
    for (index, character) in text[..offset].char_indices().rev() {
        if class(character) == Class::Word {
            in_word = true;
        } else if in_word {
            break;
        }
        start = index;
    }
    start
}

/// Where a step to the right over a word ends: at the end of the word that
/// `offset` is in or before.
pub(super) fn word_end_after(text: &str, offset: usize) -> usize {
    let mut end = offset;
    let mut in_word = false;
    for (index, character) in text[offset..].char_indices() {
        if class(character) == Class::Word {
            in_word = true;
        } else if in_word {
            break;
        }
        end = offset + index + character.len_utf8();
    }
    end
}

/// The byte offset in `text` of an offset counted in units of UTF-16. An
/// offset between the two halves of a character outside the BMP counts as
/// the one behind that character; an offset beyond the text as its end.
pub(super) fn byte_offset_in(text: &str, utf16_offset: usize) -> usize {
    let mut units = 0;
    for (index, character) in text.char_indices() {
        if units >= utf16_offset {
            return index;
        }
        units += character.len_utf16();
    }
    text.len()
}

/// How far a text is moved to the left so that its cursor shows.
///
/// `scroll` is how far it was moved before, `cursor` where the cursor is in
/// the text, `room` how wide the place for the text is; all in pixels. The
/// text moves no further than needed, and never so far that room stays empty
/// behind its end while its start is cut off.
pub fn scroll_to_show(scroll: f32, cursor: f32, text_width: f32, room: f32) -> f32 {
    let mut scroll = scroll;
    if cursor - scroll > room {
        scroll = cursor - room;
    }
    if cursor < scroll {
        scroll = cursor;
    }
    scroll.clamp(0., (text_width - room).max(0.))
}
