//! For how long a question that comes up by itself takes no yes
//! (`docs/SPEC.md`, "Kein Ja, bevor die Frage gestanden hat"; findings Q9
//! of the sixth and R30 of the seventh review).
//!
//! A key press or a click on its way to a program lands on whatever has just
//! come up in its place. Every such question of the window keeps this one
//! rule: the bar of the AI clients, the questions a pane asks before its
//! login, the offer to install tmux. A question the user asked for (closing
//! a pane, a paste of their own) needs none.

use std::time::{Duration, Instant};

/// For how long a question that has just come up takes no answer: a click
/// or a key press meant for the question before it, or for a program, must
/// not answer a question nobody has read.
pub const ANSWER_REST: Duration = Duration::from_millis(700);

/// Whether what the user has had in view since `since` takes an answer at
/// `now`. What was never in view takes none.
pub fn rested(since: Option<Instant>, now: Instant) -> bool {
    since.is_some_and(|since| now.saturating_duration_since(since) >= ANSWER_REST)
}

/// Since when a question has stood before the user.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Standing(Option<Instant>);

impl Standing {
    /// The question is in view at `now`. `true` the first time: whoever
    /// draws it draws it anew after [`ANSWER_REST`], when its yes counts.
    pub fn seen(&mut self, now: Instant) -> bool {
        let first = self.0.is_none();
        self.0.get_or_insert(now);
        first
    }

    /// Whether a yes counts at `now`.
    pub fn takes_yes(self, now: Instant) -> bool {
        rested(self.0, now)
    }

    /// A key or a click came at `now` that was not taken, because the
    /// question had not stood: the rest begins anew. Whoever types ahead
    /// into a pane that connects is still typing when the first rest is
    /// over, and their Enter must not answer a question they have not read
    /// (review of the patch, S11). `true` if there is a rest to begin anew:
    /// whoever draws the question draws it again after it.
    pub fn disturbed(&mut self, now: Instant) -> bool {
        match &mut self.0 {
            Some(since) => {
                *since = now;
                true
            }
            None => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_yes_counts_only_once_the_question_has_stood() {
        let start = Instant::now();
        let mut standing = Standing::default();
        assert!(!standing.takes_yes(start + ANSWER_REST * 10), "never seen");
        assert!(standing.seen(start));
        // Drawn again: it stands since the first time.
        assert!(!standing.seen(start + ANSWER_REST / 2));
        assert!(!standing.takes_yes(start + ANSWER_REST - Duration::from_millis(1)));
        assert!(standing.takes_yes(start + ANSWER_REST));
    }

    /// Review of the patch, S11. Fails where a key that was not taken
    /// leaves the rest running from the first look.
    #[test]
    fn what_was_not_taken_begins_the_rest_anew() {
        let start = Instant::now();
        let mut standing = Standing::default();
        // Nothing to begin anew for what was never in view.
        assert!(!standing.disturbed(start));
        assert!(!standing.takes_yes(start + ANSWER_REST * 10));
        standing.seen(start);
        let typed = start + ANSWER_REST / 2;
        assert!(standing.disturbed(typed));
        assert!(!standing.takes_yes(start + ANSWER_REST));
        assert!(!standing.takes_yes(typed + ANSWER_REST - Duration::from_millis(1)));
        assert!(standing.takes_yes(typed + ANSWER_REST));
        // Drawn again meanwhile: it still stands since the last key.
        assert!(!standing.seen(typed + Duration::from_millis(10)));
        assert!(!standing.takes_yes(start + ANSWER_REST));
    }
}
