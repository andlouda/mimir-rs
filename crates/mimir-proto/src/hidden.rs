//! Which characters do not show, said once for the whole program
//! (`docs/SPEC.md`, "Unsichtbare Zeichen").
//!
//! Text from hosts, clients and agents is data that the user reads before
//! deciding. A character that takes no room, breaks the line, steers a
//! terminal or turns the direction of writing can hide a part of it or show
//! something else than is there. Every place that shows such text asks
//! [`is_hidden`] and leaves the character out, writes it as its code or
//! refuses the text. No place keeps a list of its own: the lists had grown
//! apart, and what one place caught the next one let through.

/// Whether a character does not show, or changes the lines or the direction
/// of the text around it:
///
/// - every control character (C0, DEL and C1),
/// - the separators of lines and paragraphs,
/// - everything Unicode calls "Default_Ignorable_Code_Point": soft hyphen,
///   characters without width, marks, embeddings, overrides and isolates of
///   the writing direction, Hangul fillers, variation selectors, the block
///   of the tags,
/// - the marks of interlinear annotation.
pub fn is_hidden(character: char) -> bool {
    character.is_control()
        || matches!(
            u32::from(character),
            // Soft hyphen, combining grapheme joiner, Arabic letter mark.
            0x00AD | 0x034F | 0x061C
            // Hangul fillers, which show as nothing.
            | 0x115F | 0x1160 | 0x3164 | 0xFFA0
            // Khmer vowels without form, Mongolian selectors and separator.
            | 0x17B4 | 0x17B5 | 0x180B..=0x180F
            // Zero width space, joiners, marks of direction.
            | 0x200B..=0x200F
            // Line and paragraph separator, embeddings and overrides.
            | 0x2028..=0x202E
            // Word joiner, invisible operators, isolates, old controls.
            | 0x2060..=0x206F
            // Variation selectors.
            | 0xFE00..=0xFE0F
            // Byte order mark, reserved, interlinear annotation.
            | 0xFEFF | 0xFFF0..=0xFFFB
            // Shorthand and musical formatting without width.
            | 0x1BCA0..=0x1BCA3 | 0x1D173..=0x1D17A
            // Tags, the supplement of variation selectors, and the rest of
            // their block, reserved for the like.
            | 0xE0000..=0xE0FFF
        )
}

/// Whether a character only chooses between the picture and the plain form
/// of the emoji before it (U+FE0E, U+FE0F). [`is_hidden`] holds for both.
/// Agents write them all the time: a place that marks every hidden character
/// leaves these two out without a mark.
pub fn is_emoji_style(character: char) -> bool {
    matches!(character, '\u{FE0E}' | '\u{FE0F}')
}
