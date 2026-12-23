//! The one list of characters that do not show (docs/SPEC.md, "Unsichtbare
//! Zeichen").

use mimir_proto::hidden::{is_emoji_style, is_hidden};

#[test]
fn every_kind_of_character_that_does_not_show_is_hidden() {
    for (first, last) in [
        // Control characters: C0, DEL and C1.
        ('\u{0}', '\u{1f}'),
        ('\u{7f}', '\u{9f}'),
        // Soft hyphen, grapheme joiner, Arabic letter mark.
        ('\u{ad}', '\u{ad}'),
        ('\u{34f}', '\u{34f}'),
        ('\u{61c}', '\u{61c}'),
        // Hangul fillers.
        ('\u{115f}', '\u{1160}'),
        ('\u{3164}', '\u{3164}'),
        ('\u{ffa0}', '\u{ffa0}'),
        // Khmer and Mongolian.
        ('\u{17b4}', '\u{17b5}'),
        ('\u{180b}', '\u{180f}'),
        // Without width, and the marks of direction.
        ('\u{200b}', '\u{200f}'),
        // Separators, embeddings, overrides.
        ('\u{2028}', '\u{202e}'),
        // Joiner, invisible operators, isolates.
        ('\u{2060}', '\u{206f}'),
        // Variation selectors, both blocks.
        ('\u{fe00}', '\u{fe0f}'),
        ('\u{e0100}', '\u{e01ef}'),
        // Byte order mark, annotation.
        ('\u{feff}', '\u{feff}'),
        ('\u{fff9}', '\u{fffb}'),
        // Shorthand, music, tags.
        ('\u{1bca0}', '\u{1bca3}'),
        ('\u{1d173}', '\u{1d17a}'),
        ('\u{e0000}', '\u{e007f}'),
    ] {
        for character in first..=last {
            assert!(is_hidden(character), "{character:?}");
        }
    }
}

#[test]
fn what_shows_is_not_hidden() {
    for character in "aZ09 ~äß€漢한字→⏎⚠✔🚀\u{a0}\u{301}\u{fffd}".chars() {
        assert!(!is_hidden(character), "{character:?}");
    }
}

#[test]
fn the_two_characters_that_style_an_emoji_are_hidden_too() {
    for character in ['\u{fe0e}', '\u{fe0f}'] {
        assert!(is_emoji_style(character) && is_hidden(character));
    }
    assert!(!is_emoji_style('\u{fe00}') && !is_emoji_style('\u{200d}'));
}
