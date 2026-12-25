//! Escapes of the shell, and a word as it is written, read for names.

use super::*;

/// A text with the escapes decoded that a shell (fish, or bash inside
/// `$'…'`) reads as one character: `\xHH`, `\uHHHH`, `\UHHHHHHHH` and
/// `\NNN` in octal. Anything else stays as it is.
pub(super) fn decode_escapes(text: &str) -> String {
    let characters: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut index = 0;
    while index < characters.len() {
        let character = characters[index];
        if character != '\\' || index + 1 >= characters.len() {
            out.push(character);
            index += 1;
            continue;
        }
        let (radix, most, skip) = match characters[index + 1] {
            'x' | 'X' => (16, 2, 2),
            'u' => (16, 4, 2),
            'U' => (16, 8, 2),
            '0'..='7' => (8, 3, 1),
            _ => {
                out.push(character);
                index += 1;
                continue;
            }
        };
        let digits: String = characters[index + skip..]
            .iter()
            .take(most)
            .take_while(|digit| digit.is_digit(radix))
            .collect();
        match u32::from_str_radix(&digits, radix)
            .ok()
            .and_then(char::from_u32)
        {
            Some(decoded) if !digits.is_empty() => {
                out.push(decoded);
                index += skip + digits.chars().count();
            }
            _ => {
                out.push(character);
                index += 1;
            }
        }
    }
    out
}

/// [`how_named`] for a text as it stands.
pub(super) fn as_written_named(text: &str) -> Named {
    // A `]` that is quoted or behind a backslash is a member of its class,
    // not its end: `.s[s\]]h` is `.ssh` (finding L4 of the third review of
    // the judge, 24 December 2026).
    let text = &named::closing_brackets_kept(text);
    let strict = lex(text);
    let flat = flatten(text);
    strongest(
        strict
            .segments
            .iter()
            .chain(flat.iter())
            .flat_map(|segment| segment.words.iter().chain(segment.targets.iter()))
            .map(String::as_str)
            .chain(text.split_whitespace())
            .map(word_named),
    )
}
