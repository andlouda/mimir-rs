//! Text without the keys of clients in it (`docs/SPEC.md`, "Schlüssel je
//! KI-Client", "Kein Schlüssel geht an einen Client").
//!
//! A program that wraps its text itself cuts a key in two and may draw a
//! frame around the parts. A text that is a line of JSON says its line breaks
//! as `\n`. Both are looked for here, and only what is a letter or a digit of
//! the key is taken out, so a line of JSON stays one.

use std::borrow::Cow;
use std::ops::Range;

use super::{KEY_BYTES, KEY_START};

/// From how many digits on the beginning of a key is hidden like a whole one:
/// a text may have been cut in the middle of it.
const PART_OF_KEY: usize = 16;
/// The digits of a whole key.
const ALL_DIGITS: usize = KEY_BYTES * 2;
/// What stands in the place of a key. Shorter than the least that is taken out
/// for it, so no text grows here.
const HIDDEN: &str = "[key hidden by Mimir]";

/// Text without the keys of clients in it: a key that a client reads would let
/// it in as another. Every way out goes through this one function: what is
/// recorded of an agent (`crate::record`), every line the control interface
/// sends (`crate::access_server`), whatever the tool, and every line of an
/// audit log (`crate::audit`). A key that line breaks cut in parts is hidden
/// in all of them.
pub fn hide_keys(text: &str) -> Cow<'_, str> {
    let mut shown = String::new();
    let mut from = 0;
    for (at, _) in text.match_indices(&KEY_START[..1]) {
        if at < from {
            continue;
        }
        let Some(parts) = key_at(text, at) else {
            continue;
        };
        for (number, part) in parts.into_iter().enumerate() {
            shown.push_str(&text[from..part.start]);
            if number == 0 {
                shown.push_str(HIDDEN);
            }
            from = part.end;
        }
    }
    if from == 0 {
        return text.into();
    }
    shown.push_str(&text[from..]);
    shown.into()
}

/// The parts of the key that begins with the letter at `at`, if one does.
fn key_at(text: &str, at: usize) -> Option<Vec<Range<usize>>> {
    let bytes = text.as_bytes();
    let mut parts = Vec::new();
    let mut start = at;
    let mut end = at;
    for letter in KEY_START.bytes() {
        if bytes.get(end) != Some(&letter) {
            let next = behind_break(text, end)?;
            if bytes.get(next) != Some(&letter) {
                return None;
            }
            parts.push(start..end);
            start = next;
            end = next;
        }
        end += 1;
    }
    let mut digits = digits_at(bytes, end);
    end += digits;
    while digits < ALL_DIGITS {
        let Some(next) = behind_break(text, end) else {
            break;
        };
        let more = digits_at(bytes, next);
        // A word that only begins like digits is no part of the key.
        let is_word = digits + more < ALL_DIGITS
            && bytes
                .get(next + more)
                .is_some_and(|byte| byte.is_ascii_alphanumeric() || *byte == b'_');
        if more == 0 || is_word {
            break;
        }
        parts.push(start..end);
        start = next;
        end = next + more;
        digits += more;
    }
    parts.push(start..end);
    (digits >= PART_OF_KEY).then_some(parts)
}

/// How many digits of a key stand here in a row.
fn digits_at(bytes: &[u8], at: usize) -> usize {
    bytes[at..]
        .iter()
        .take_while(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
        .count()
}

/// Where the text goes on behind a line break at `from`, with the blanks and
/// the lines of a frame around it; `None` if there is no line break.
fn behind_break(text: &str, from: usize) -> Option<usize> {
    let mut at = from;
    let mut broke = false;
    while let Some(next) = text[at..].chars().next() {
        at += match next {
            '\n' => {
                broke = true;
                1
            }
            // A line break as JSON writes it, or a shell's at the end of a line.
            '\\' => {
                let rest = &text.as_bytes()[at..];
                let slashes = rest.iter().take_while(|byte| **byte == b'\\').count();
                match rest.get(slashes) {
                    Some(b'n') => {
                        broke = true;
                        slashes + 1
                    }
                    Some(b'r' | b't') => slashes + 1,
                    Some(b'\n') => slashes,
                    _ => break,
                }
            }
            next if next.is_whitespace() || is_frame(next) => next.len_utf8(),
            _ => break,
        };
    }
    broke.then_some(at)
}

/// Whether programs draw frames with it.
fn is_frame(character: char) -> bool {
    character == '|' || ('\u{2500}'..='\u{259F}').contains(&character)
}

#[cfg(test)]
mod hidden_tests;
