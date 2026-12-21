//! The rule for the name of a pane: one rule for a name the user types and
//! a name an AI client gives (`docs/SPEC.md`, "Panes", Name, and "Werkzeug
//! für Pane-Namen").
//!
//! A name is text and never an instruction. It has at most
//! [`MAX_NAME_CHARS`] characters and holds no control character, no
//! character without width and none that turns the direction of writing:
//! such a character could hide what is there or show something else.
//!
//! The window keeps names (`mimir_ui::pane_names`); the gate of the control
//! interface cleans the name a client gives with [`cleaned`] before anybody
//! is asked.

/// The most characters a name has.
pub const MAX_NAME_CHARS: usize = 64;

/// Why a name is not taken.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NameRefusal {
    /// It has more than [`MAX_NAME_CHARS`] characters.
    TooLong,
    /// It has a control character, a character without width, or one that
    /// turns the direction of writing.
    RefusedCharacter,
}

/// Whether a name may not hold this character: a control character, a
/// character without width (that hides what is there), or one that turns
/// the direction of writing (that shows something else than is there). A
/// line or paragraph separator is a control character here too.
pub fn is_refused(character: char) -> bool {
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
            // Byte order mark, interlinear annotation.
            | 0xFEFF | 0xFFF9..=0xFFFB
            // Musical formatting without width.
            | 0x1D173..=0x1D17A
            // Tags and the supplement of variation selectors.
            | 0xE0000..=0xE007F | 0xE0100..=0xE01EF
        )
}

/// What the field keeps of what was typed or pasted into it: every
/// character the rule refuses is dropped, and no more than
/// [`MAX_NAME_CHARS`] characters stay. Space at the edges stays while the
/// user types; [`normalized`] takes it away.
pub fn accepted(text: &str) -> String {
    text.chars()
        .filter(|character| !is_refused(*character))
        .take(MAX_NAME_CHARS)
        .collect()
}

/// A name as it is kept: without space at its edges. `None` if nothing is
/// left, which removes the name. A name with a refused character or with
/// more than [`MAX_NAME_CHARS`] characters is refused, not cut.
pub fn normalized(text: &str) -> Result<Option<String>, NameRefusal> {
    let name = text.trim();
    if name.chars().any(is_refused) {
        return Err(NameRefusal::RefusedCharacter);
    }
    if name.chars().count() > MAX_NAME_CHARS {
        return Err(NameRefusal::TooLong);
    }
    Ok((!name.is_empty()).then(|| name.to_owned()))
}

/// The name a client gives, as it would stand after the field: every
/// character the rule refuses is dropped, as the field drops it, and space
/// at the edges falls away. `None` if nothing is left, which removes the
/// name. What has more than [`MAX_NAME_CHARS`] characters after that is
/// refused, not cut: cut, a name could say something else than was meant.
pub fn cleaned(text: &str) -> Result<Option<String>, NameRefusal> {
    let kept: String = text
        .chars()
        .filter(|character| !is_refused(*character))
        .collect();
    normalized(&kept)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_client_name_is_cleaned_like_the_field_and_refused_when_too_long() {
        assert_eq!(
            cleaned(" db\u{202e}-prod\u{200b}\n "),
            Ok(Some("db-prod".to_owned()))
        );
        assert_eq!(cleaned("\u{200b} \t"), Ok(None));
        assert_eq!(cleaned(""), Ok(None));
        let longest = "ä".repeat(MAX_NAME_CHARS);
        assert_eq!(cleaned(&longest), Ok(Some(longest.clone())));
        assert_eq!(cleaned(&format!("{longest}x")), Err(NameRefusal::TooLong));
        // What the field would have taken, the client gets too.
        for typed in ["Prüfstand 🚀", "tail -f", "a\u{1b}[31mb"] {
            assert_eq!(cleaned(typed), normalized(&accepted(typed)), "{typed:?}");
        }
    }
}
