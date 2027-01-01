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
//!
//! **What nobody typed stands alone** (finding C8 of the review of 24
//! December 2026): what the core types on the user's yes (the command that
//! installs tmux, the path of an upload), what the terminal answers to a
//! question of the program, and the reports of the mouse. Each is whole in
//! one piece, so one that finds no room leaves no line with a hole: it
//! holds nobody out. Each waits while the user's input is held, like a
//! client's, for it would land behind the beginning of the user's line. And
//! none of them ends that hold: the mouse moving over a pane is not the
//! user typing there again.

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
    /// What the core types into a pane because the user said yes to it in
    /// the window: nobody typed it key by key.
    OnBehalf,
    /// What the terminal answers to a question of the program.
    Reply,
    /// A report of the mouse to a program that asked for them.
    Pointer,
}

impl InputSource {
    /// What the window sends as input of the user's: a report of the mouse
    /// is told apart from what was typed, by its form. Nothing a key press
    /// sends has that form, and pasted text does not come this way.
    pub(crate) fn of_window(bytes: &[u8]) -> Self {
        if is_mouse_report(bytes) {
            InputSource::Pointer
        } else {
            InputSource::User
        }
    }

    /// Whether it is whole in one piece and nobody's line: see the module.
    fn stands_alone(self) -> bool {
        matches!(
            self,
            InputSource::OnBehalf | InputSource::Reply | InputSource::Pointer
        )
    }
}

/// Whether these bytes are exactly one report of the mouse, in one of the
/// forms `mimir_term::mouse::encode_mouse` sends: `ESC [ < code ; column ;
/// row M` (or `m`), or `ESC [ M` and three values, each one byte or one
/// character in UTF-8.
fn is_mouse_report(bytes: &[u8]) -> bool {
    let Some(rest) = bytes.strip_prefix(b"\x1b[") else {
        return false;
    };
    match rest.split_first() {
        Some((b'<', sgr)) => {
            let Some((last, numbers)) = sgr.split_last() else {
                return false;
            };
            let mut parts = numbers.split(|byte| *byte == b';');
            let digits = |part: &[u8]| !part.is_empty() && part.iter().all(u8::is_ascii_digit);
            matches!(last, b'M' | b'm')
                && parts.by_ref().take(3).filter(|part| digits(part)).count() == 3
                && parts.next().is_none()
        }
        Some((b'M', values)) => match std::str::from_utf8(values) {
            Ok(text) => text.chars().count() == 3,
            Err(_) => values.len() == 3,
        },
        _ => false,
    }
}

/// Whose input it is and when it entered the core.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Stamp {
    source: InputSource,
    at: Instant,
    /// The input is a line of the core's that it sends with Enter, and
    /// that may only be the first text of its pane ([`FirstLine`]).
    first: Option<FirstLine>,
    /// A client asked for it, and the user said yes to this very input
    /// ([`Stamp::agreed`]).
    agreed: bool,
}

/// What a line that the core sends with Enter carries with it to the
/// place where the core takes it up (`core/typed_into.rs`): that very
/// input is judged there, in the order of the core's queue, and no other
/// input can be taken for it (finding R3-L1 of the review of 25 December
/// 2026). Only [`Stamp::first_line`] makes one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct FirstLine {
    /// The line starts a session that resumes isolated: it goes only into
    /// a pane the core was told is isolated, and is still told so when it
    /// takes the line up (finding R5-M2 of the review of the earlier
    /// sessions).
    pub(crate) must_be_isolated: bool,
}

impl Stamp {
    /// Input that enters the core now. Made there and nowhere behind it.
    pub(crate) fn now(source: InputSource) -> Self {
        Self {
            source,
            at: Instant::now(),
            first: None,
            agreed: false,
        }
    }

    /// The stamp of a line the core types itself on the user's word and
    /// sends with Enter: it stands alone like everything the core types
    /// ([`InputSource::OnBehalf`]), and it says of itself that it may only
    /// be the first text of its pane.
    pub(crate) fn first_line(first: FirstLine) -> Self {
        Self {
            source: InputSource::OnBehalf,
            at: Instant::now(),
            first: Some(first),
            agreed: false,
        }
    }

    /// The stamp of input of a client that the user has just said yes to. It
    /// is a client's still, for every hold; it only says whose word it has.
    pub(crate) fn agreed() -> Self {
        Self {
            agreed: true,
            ..Self::now(InputSource::Client)
        }
    }

    /// Whether the user pressed this themselves or said yes to it. What a
    /// client put in on its own, a command that ran unasked among it, is not.
    pub(crate) fn has_the_users_word(&self) -> bool {
        self.agreed || self.source == InputSource::User
    }

    /// What it carries if it stamps such a line.
    pub(crate) fn first(&self) -> Option<FirstLine> {
        self.first
    }
}

impl Stamp {
    /// Whether it was a client that asked.
    pub(crate) fn is_client(&self) -> bool {
        self.source == InputSource::Client
    }

    /// Whether what it stamps may leave text in the input line of a
    /// program: what the user or a client typed or pasted, and what the
    /// core types on the user's word. An answer of the terminal and a
    /// report of the mouse are no text of anybody's.
    pub(crate) fn leaves_text(&self) -> bool {
        matches!(
            self.source,
            InputSource::User | InputSource::Client | InputSource::OnBehalf
        )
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
            // Waits for the user's line, ends no hold and begins none.
            source if source.stands_alone() => self.user.is_none(),
            InputSource::User => over(&mut self.user, drained, stamp.at, None),
            InputSource::Client if self.user.is_some() => {
                self.refused_at(stamp.source, stamp.at);
                false
            }
            InputSource::Client => over(&mut self.clients, drained, stamp.at, Some(CLIENTS_HOLD)),
            // Unreachable: every other source stands alone.
            InputSource::OnBehalf | InputSource::Reply | InputSource::Pointer => false,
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
            // Whole in one piece: no line is left with a hole.
            InputSource::OnBehalf | InputSource::Reply | InputSource::Pointer => return,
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
mod alone_tests;

#[cfg(test)]
mod tests {
    use super::*;

    /// Input that entered so many milliseconds after `start`.
    fn typed(source: InputSource, start: Instant, ms: u64) -> Stamp {
        Stamp {
            source,
            at: start + Duration::from_millis(ms),
            first: None,
            agreed: false,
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
