//! Parts of a text by byte positions that were worked out, without the
//! panic of `text[a..b]` (`docs/SPEC.md`, "Isolation: was über ein Terminal
//! hinaus gilt", finding I2 of the audit of the isolation).
//!
//! `text[a..b]` panics where `a` or `b` is inside a character, and the
//! message of that panic quotes up to 256 bytes of the text. What Mimir
//! cuts this way is what a pane showed or what an agent wrote into its
//! session file: none of it may reach standard error. So no such text is
//! cut with an index; it is cut here, and a position that is no boundary
//! gives the empty text instead of a panic.

use std::slice::SliceIndex;

/// The part of `text` in `range`; the empty text where the range is not
/// inside the text or does not lie on the boundaries of characters. Never
/// panics.
pub fn part<I>(text: &str, range: I) -> &str
where
    I: SliceIndex<str, Output = str>,
{
    text.get(range).unwrap_or("")
}

#[cfg(test)]
mod tests {
    use super::part;

    /// Fails if `part` indexes instead of asking: every one of the three
    /// would panic with the text in its message.
    #[test]
    fn a_position_inside_a_character_or_outside_the_text_gives_nothing() {
        let text = "aé€";
        assert_eq!(part(text, 0..1), "a");
        assert_eq!(part(text, 1..3), "é");
        assert_eq!(part(text, 3..), "€");
        assert_eq!(part(text, ..3), "aé");
        assert_eq!(part(text, ..), text);
        // Inside `é`, inside `€`, beyond the end, and the wrong way round.
        assert_eq!(part(text, 2..), "");
        assert_eq!(part(text, ..4), "");
        assert_eq!(part(text, 7..), "");
        assert_eq!(part(text, 0..7), "");
        let (start, end) = (3, 1);
        assert_eq!(part(text, start..end), "");
    }
}
