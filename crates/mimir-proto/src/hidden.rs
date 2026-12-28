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

/// Whether a character that does not show ([`is_hidden`]) belongs to the
/// text all the same, so that a copy of the text keeps it: it joins
/// letters or keeps them apart (U+200C, U+200D: Persian, Indic scripts,
/// emoji made of several), or it chooses the form of the character before
/// it (the variation selectors: `❤️` is a heart and U+FE0F). Without them a
/// copy is another text than the one on the screen. They change neither
/// the order nor the lines of what is around them.
pub fn shapes_text(character: char) -> bool {
    matches!(
        u32::from(character),
        0x200C | 0x200D | 0xFE00..=0xFE0F | 0xE0100..=0xE01EF
    )
}

/// Whether a character turns the direction of writing or belongs to the
/// block of the tags: what a text that is handed on without being looked
/// at must not carry (a write of a host to the clipboard). The marks of
/// direction lay text out in another order than it is run; the tags are
/// letters nobody sees.
pub fn turns_or_tags(character: char) -> bool {
    matches!(
        u32::from(character),
        0x061C | 0x200E | 0x200F | 0x202A..=0x202E | 0x2066..=0x2069 | 0xE0000..=0xE007F
    )
}

/// Whether a character is written as its code where the user decides about
/// a text: in the question before a call of a client, and in the list of
/// entries to confirm. Beside what [`is_hidden`] names (finding P15 of the
/// fifth review):
///
/// - blanks that are not the plain one: they show as a blank and are
///   another character to a shell, or push what follows out of sight;
/// - letters written from right to left (Hebrew, Arabic, Syriac, Thaana,
///   N'Ko and the other scripts of the blocks Unicode sets aside for that
///   direction): the text around them is laid out in another order than it
///   is run.
///
/// Only for such a place. These characters are not hidden: a file or a
/// pane may well be named with them, and a place that refuses or drops
/// what does not show ([`is_hidden`]) must neither refuse nor drop them.
pub fn misleads(character: char) -> bool {
    is_hidden(character)
        || matches!(
            u32::from(character),
            // No-break space, Ogham space mark, the spaces of fixed width,
            // narrow no-break space, mathematical space, blank Braille
            // pattern, ideographic space.
            0x00A0 | 0x1680 | 0x2000..=0x200A | 0x202F | 0x205F | 0x2800 | 0x3000
            // From Hebrew to the second block of Arabic letters.
            | 0x0590..=0x08FF
            // The presentation forms of Hebrew and Arabic.
            | 0xFB1D..=0xFDFF | 0xFE70..=0xFEFE
            // Old scripts written from right to left, and those of today
            // beyond the first plane (Adlam, Arabic mathematics).
            | 0x10800..=0x10FFF | 0x1E800..=0x1EFFF
        )
}

/// Whether a character only chooses between the picture and the plain form
/// of the emoji before it (U+FE0E, U+FE0F). [`is_hidden`] holds for both.
/// Agents write them all the time: a place that marks every hidden character
/// leaves these two out without a mark.
pub fn is_emoji_style(character: char) -> bool {
    matches!(character, '\u{FE0E}' | '\u{FE0F}')
}
