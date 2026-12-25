//! The line at the cursor of a pane, as the window tells it: judged and shown
//! before Enter and before text with keys (`docs/SPEC.md`, "Die Zeile am
//! Cursor ist die ganze Zeile").
//!
//! The terminal goes back only so far for it
//! (`mimir_term::Terminal::line_at_cursor`). Where it stopped before the
//! beginning, the line begins with [`CUT_SHORT`]: then the question warns
//! that not all of it was read, and says so where the line is shown.

use mimir_term::CUT_SHORT;

use crate::command::{self, Danger, Judgment, Pattern};

/// What stands in the question for the part that was not read.
pub(super) const NOT_READ: &str = "[… more of this line was not read …]";

/// The line without its mark, and whether it had one.
pub(super) fn uncut(line: &str) -> (&str, bool) {
    match line.strip_prefix(CUT_SHORT) {
        Some(rest) => (rest, true),
        None => (line, false),
    }
}

/// Judges the line as the terminal told it: what was not read is never
/// nothing (`mimir_judge::limits`).
pub(super) fn judge(line: &str, own: &[Vec<String>]) -> Judgment {
    let (line, cut) = uncut(line);
    let mut judgment = command::judge_shown(line, own);
    if cut {
        judgment
            .dangers
            .push(Danger::Pattern(Pattern::ManyBraces));
        judgment.dangers.sort();
        judgment.dangers.dedup();
    }
    judgment
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Finding M8 of the review of 25 December 2026. Fails if the mark of the
    /// terminal is dropped without a word, here or where the line is shown.
    #[test]
    fn a_line_that_was_cut_short_is_warned_about_and_says_so() {
        let unread = Danger::Pattern(Pattern::ManyBraces);
        assert!(!judge("$ ls", &[]).is_dangerous());
        let line = format!("{CUT_SHORT}$ ls");
        assert_eq!(judge(&line, &[]).dangers, [unread]);
        assert!(judge(&format!("{CUT_SHORT}$ cat ~/.ssh/id_rsa"), &[]).refused);
        assert_eq!(super::super::shown_line("$ ls"), "$ ls");
        assert_eq!(super::super::shown_line(&line), format!("{NOT_READ} $ ls"));
    }

    /// The mark is no character a program can leave on the screen: a line
    /// without a cut never has it, one that is cut always.
    #[test]
    fn a_program_cannot_write_the_mark_itself() {
        let mut terminal = mimir_term::Terminal::new(20, 4, 10);
        let _ = terminal.feed(b"$ a\x00b");
        assert_eq!(terminal.line_at_cursor(), "$ ab");
    }
}
