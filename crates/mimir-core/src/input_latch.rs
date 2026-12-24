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
//!
//! **When something was typed is said where it enters the core** ([`Stamp`]),
//! and every latch counts by that, never by when it got to look at it: a key
//! that lay in a queue while the pane stood still is not a new line after a
//! pause (finding R9 of the seventh review).
//!
//! **The user and the clients have holds of their own.** A client that is
//! refused and tries again and again never keeps the user out, and keeps the
//! clients out for [`CLIENTS_HOLD`] at most: each call of a client is whole
//! by itself, and it was told of each refusal. For the user there is no such
//! bound: whoever types on without a pause is in the middle of a line.
//!
//! **While the user's input is held, no client's goes in** (finding R10 of
//! the seventh review): the beginning of the user's line stands in the pane,
//! and an Enter of somebody else would run it. That ends when something the
//! user typed goes in again, and not with time.

use std::time::Duration;

use tokio::time::Instant;

/// How long nothing may have been typed before input is taken again. Longer
/// than the pause between two keys of one word, so that a line that was
/// begun during the stall does not get its end through.
pub(crate) const QUIET: Duration = Duration::from_secs(1);
/// How long clients that try without a pause are refused at most, from the
/// first refusal on.
pub(crate) const CLIENTS_HOLD: Duration = Duration::from_secs(5);

/// Whose input it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum InputSource {
    /// The user's: typed, pasted or dropped in the window.
    User,
    /// A client's of the control interface.
    Client,
}

/// Whose input it is and when it entered the core.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Stamp {
    source: InputSource,
    at: Instant,
}

impl Stamp {
    /// Input that enters the core now. Made there and nowhere behind it.
    pub(crate) fn now(source: InputSource) -> Self {
        Self {
            source,
            at: Instant::now(),
        }
    }
}

impl Stamp {
    /// Whether it was a client that asked.
    pub(crate) fn is_client(&self) -> bool {
        self.source == InputSource::Client
    }
}

/// Input of one source is refused.
#[derive(Debug, Clone, Copy)]
struct Hold {
    /// Since when.
    first: Instant,
    /// When something was refused, or typed and refused, last.
    last: Instant,
}

/// See the module.
#[derive(Debug, Default)]
pub(crate) struct InputLatch {
    user: Option<Hold>,
    clients: Option<Hold>,
}

impl InputLatch {
    /// Whether this input may go in. `drained` says that everything taken
    /// before has left the queue. A `false` is a refusal, and counts as
    /// one.
    pub(crate) fn lets_in(&mut self, drained: bool, stamp: Stamp) -> bool {
        match stamp.source {
            InputSource::User => over(&mut self.user, drained, stamp.at, None),
            InputSource::Client if self.user.is_some() => {
                self.refused_at(stamp.source, stamp.at);
                false
            }
            InputSource::Client => over(&mut self.clients, drained, stamp.at, Some(CLIENTS_HOLD)),
        }
    }

    /// Whether nothing is held: it says what a new latch says.
    pub(crate) fn is_open(&self) -> bool {
        self.user.is_none() && self.clients.is_none()
    }

    /// This input was refused for lack of room, now: whoever typed it could
    /// not know before, so whatever was typed until now belongs to it.
    pub(crate) fn refused(&mut self, stamp: Stamp) {
        self.refused_at(stamp.source, Instant::now());
    }

    fn refused_at(&mut self, source: InputSource, at: Instant) {
        let hold = match source {
            InputSource::User => &mut self.user,
            InputSource::Client => &mut self.clients,
        };
        let held = hold.get_or_insert(Hold {
            first: at,
            last: at,
        });
        held.last = held.last.max(at);
    }
}

/// Whether a hold is over for input of this moment; then it is gone.
/// Otherwise the pause counts from this input on.
fn over(hold: &mut Option<Hold>, drained: bool, at: Instant, most: Option<Duration>) -> bool {
    let Some(held) = hold else {
        return true;
    };
    // Something from before the last refusal has paused for no time.
    let paused = at.saturating_duration_since(held.last) >= QUIET;
    let long_enough = most.is_some_and(|most| at.saturating_duration_since(held.first) >= most);
    if drained && (paused || long_enough) {
        *hold = None;
        return true;
    }
    held.last = held.last.max(at);
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Input that entered so many milliseconds after `start`.
    fn typed(source: InputSource, start: Instant, ms: u64) -> Stamp {
        Stamp {
            source,
            at: start + Duration::from_millis(ms),
        }
    }

    #[tokio::test(start_paused = true)]
    async fn after_a_refusal_nothing_goes_in_until_the_queue_is_empty_and_nobody_types() {
        let start = Instant::now();
        let at = |ms: u64| typed(InputSource::User, start, ms);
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

    /// Finding R9 of the seventh review: the time was taken where the input
    /// was looked at. Fails if `lets_in` asks the clock instead of the
    /// stamp.
    #[tokio::test(start_paused = true)]
    async fn a_key_that_waited_in_a_queue_through_the_stall_is_no_new_line() {
        let start = Instant::now();
        let mut latch = InputLatch::default();
        latch.refused(typed(InputSource::User, start, 0));
        let waited = typed(InputSource::User, start, 100);
        tokio::time::advance(Duration::from_secs(10)).await;
        assert!(!latch.lets_in(true, waited), "typed right after the first");

        // Refused late: what was typed before anybody could know of the
        // refusal goes with it, however long the pause before it.
        let mut latch = InputLatch::default();
        latch.refused(typed(InputSource::User, start, 0));
        assert!(!latch.lets_in(true, typed(InputSource::User, start, 9_500)));
        assert!(latch.lets_in(true, typed(InputSource::User, start, 11_000)));
    }

    /// Finding R9: every refused attempt began the pause anew, for the user
    /// as well. Fails with one hold for both, or without the bound.
    #[tokio::test(start_paused = true)]
    async fn a_client_that_tries_again_and_again_keeps_nobody_out_for_long() {
        let start = Instant::now();
        let mut latch = InputLatch::default();
        latch.refused(typed(InputSource::Client, start, 0));
        let mut let_in = None;
        for ms in (200..10_000).step_by(200) {
            if latch.lets_in(true, typed(InputSource::Client, start, ms)) {
                let_in = Some(ms);
                break;
            }
            assert!(latch.lets_in(true, typed(InputSource::User, start, ms)));
        }
        assert_eq!(let_in, Some(5_000));

        // The user has no such bound: typing on is one line.
        latch.refused(typed(InputSource::User, start, 0));
        for ms in (200..10_000).step_by(200) {
            assert!(!latch.lets_in(true, typed(InputSource::User, start, ms)));
        }
    }

    /// Finding R10 of the seventh review: a second after the refusal an
    /// Enter of a client ran the half line. Fails without the arm for a
    /// client while the user's input is held.
    #[tokio::test(start_paused = true)]
    async fn a_client_waits_until_something_the_user_typed_goes_in_again() {
        let start = Instant::now();
        let mut latch = InputLatch::default();
        latch.refused(typed(InputSource::User, start, 0));
        for ms in [100, 2_000, 60_000, 3_600_000] {
            assert!(!latch.lets_in(true, typed(InputSource::Client, start, ms)));
        }
        assert!(latch.lets_in(true, typed(InputSource::User, start, 3_600_100)));
        assert!(latch.lets_in(true, typed(InputSource::Client, start, 3_602_000)));
    }
}
