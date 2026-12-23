//! Input is refused whole from the first refusal on, never with a hole
//! (`docs/SPEC.md`, "Eingabe, die nicht ankommt").
//!
//! When a link stalls, the queues towards a pane run full and a key press is
//! refused. If the next one were let in because a place came free, the
//! program would get a command with a hole in it, and Enter might still
//! arrive: `rm -r ./old` could run as `rm -r ./`. So whoever refuses an
//! input holds a latch: from then on everything for that pane is refused
//! until what was accepted has drained and nobody has typed for a moment.
//! What reached the program is then always the beginning of what was typed,
//! and the window says that the rest was not taken.
//!
//! Every place that can refuse input for lack of room has a latch of its
//! own: the queue of the core, the queue of the pane and the program's own.
//! Each passes on a beginning of what it got, so what comes out at the end
//! is a beginning as well.

use std::time::Duration;

use tokio::time::Instant;

/// How long nothing may have been typed before input is taken again. Longer
/// than the pause between two keys of one word, so that a line that was
/// begun during the stall does not get its end through.
pub(crate) const QUIET: Duration = Duration::from_secs(1);

/// See the module.
#[derive(Debug, Default)]
pub(crate) struct InputLatch {
    /// When input was refused last; `None` while everything is taken.
    refused: Option<Instant>,
}

impl InputLatch {
    /// Whether the next input may go in. `drained` says that everything
    /// taken before has left the queue. A `false` is a refusal, and counts
    /// as one.
    pub(crate) fn lets_in(&mut self, drained: bool, now: Instant) -> bool {
        let Some(last) = self.refused else {
            return true;
        };
        if drained && now.saturating_duration_since(last) >= QUIET {
            self.refused = None;
            return true;
        }
        self.refused = Some(now);
        false
    }

    /// Input was refused for lack of room.
    pub(crate) fn refused(&mut self, now: Instant) {
        self.refused = Some(now);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn after_a_refusal_nothing_goes_in_until_the_queue_is_empty_and_nobody_types() {
        let start = Instant::now();
        let at = |ms: u64| start + Duration::from_millis(ms);
        let mut latch = InputLatch::default();
        assert!(latch.lets_in(false, at(0)), "a full queue says so itself");

        latch.refused(at(0));
        // A place is free again, but the user is in the middle of a line.
        assert!(!latch.lets_in(true, at(200)));
        assert!(!latch.lets_in(true, at(900)));
        // The pause counts from the last key that was refused.
        assert!(!latch.lets_in(true, at(1_800)));
        // Long quiet, but what was taken is still waiting.
        assert!(!latch.lets_in(false, at(5_000)));

        assert!(latch.lets_in(true, at(6_000)));
        assert!(latch.lets_in(true, at(6_001)), "and from then on as before");
    }
}
