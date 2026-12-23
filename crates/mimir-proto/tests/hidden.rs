//! The one list of characters that do not show (docs/SPEC.md, "Unsichtbare
//! Zeichen").

use mimir_proto::hidden::{is_emoji_style, is_hidden, misleads};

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

/// Finding P15 of the fifth review: a no-break space looks like a blank and
/// is part of a word to a shell; a Hebrew letter turns the order in which
/// the text around it is read. Where the user decides they are written as
/// codes, and nowhere are they refused or dropped as hidden.
#[test]
fn wide_blanks_and_letters_from_right_to_left_mislead_and_are_not_hidden() {
    for (first, last) in [
        ('\u{a0}', '\u{a0}'),
        ('\u{1680}', '\u{1680}'),
        ('\u{2000}', '\u{200a}'),
        ('\u{202f}', '\u{202f}'),
        ('\u{205f}', '\u{205f}'),
        ('\u{2800}', '\u{2800}'),
        ('\u{3000}', '\u{3000}'),
        // Hebrew, Arabic, Syriac, Thaana, N'Ko.
        ('\u{5d0}', '\u{5ea}'),
        ('\u{620}', '\u{64a}'),
        ('\u{710}', '\u{72f}'),
        ('\u{780}', '\u{7a5}'),
        ('\u{7ca}', '\u{7ea}'),
        // Presentation forms, Adlam.
        ('\u{fb1d}', '\u{fb4f}'),
        ('\u{fe70}', '\u{fefc}'),
        ('\u{1e900}', '\u{1e943}'),
    ] {
        for character in first..=last {
            assert!(misleads(character), "{character:?}");
            assert!(!is_hidden(character), "{character:?}");
        }
    }
    // What is hidden misleads as well.
    for character in ['\u{200b}', '\u{202e}', '\u{1b}', '\u{feff}', '\u{e0041}'] {
        assert!(misleads(character), "{character:?}");
    }
    for character in "aZ09 ~äß€漢한字→⏎⚠🚀\u{301}ελжя".chars() {
        assert!(!misleads(character), "{character:?}");
    }
}

#[test]
fn the_two_characters_that_style_an_emoji_are_hidden_too() {
    for character in ['\u{fe0e}', '\u{fe0f}'] {
        assert!(is_emoji_style(character) && is_hidden(character));
    }
    assert!(!is_emoji_style('\u{fe00}') && !is_emoji_style('\u{200d}'));
}
