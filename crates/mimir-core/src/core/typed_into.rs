//! Which panes something was typed into, so that a line the core sends
//! with Enter never follows text that stands in the input of a pane
//! already (`docs/SPEC.md`, "Seite Sitzungen", "Nur in ein Pane, in das
//! noch nichts getippt wurde").
//!
//! The line that resumes a session is sent with Enter. A shell whose user
//! has typed half a line still "waits at its prompt", so that proof does
//! not say that the line is empty: `rm -rf ` typed by the user and then
//! the line of the core would run as one command. The core therefore
//! sends such a line only into a pane that has taken no text at all since
//! it was opened: none of the user, none of a client, none of the core
//! itself (so a line is never sent into the same pane twice either).
//!
//! The decision is taken where the input is handled, in the order of the
//! core's own queue: what the user typed before the line counts, however
//! close the two came. Nothing of what was typed is kept, only that
//! something was.

use std::collections::HashSet;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use mimir_proto::{ErrorCode, PaneId, Request, Response};

use super::error;
use crate::input_latch::Stamp;

/// What is said where the line is not sent because the pane has taken
/// text before. Fixed words; nothing of what was typed.
pub(super) const TYPED_FIRST: &str =
    "something was typed into the pane before: the line was not sent";

#[derive(Default)]
struct Noted {
    /// The panes that have taken text.
    typed: HashSet<PaneId>,
    /// The panes for which a line of the core is on its way that may only
    /// be the first text of its pane.
    first_only: HashSet<PaneId>,
}

/// Shared with the work that left the core to ask a host.
#[derive(Clone, Default)]
pub(super) struct TypedInto(Arc<Mutex<Noted>>);

impl TypedInto {
    fn noted(&self) -> MutexGuard<'_, Noted> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Whether the pane has taken text.
    pub(super) fn holds(&self, pane: PaneId) -> bool {
        self.noted().typed.contains(&pane)
    }

    /// Says that the next input the core types itself into this pane is a
    /// line that may only be the first text there.
    pub(super) fn expect_first(&self, pane: PaneId) {
        self.noted().first_only.insert(pane);
    }

    /// Looks at a request as the core takes it up. Input that may leave
    /// text is noted for its pane. `Some` only for the line announced with
    /// [`TypedInto::expect_first`] when its pane has taken text before:
    /// the answer that refuses it, and the line is not sent.
    pub(super) fn takes(&self, request: &Request, stamp: Stamp) -> Option<Response> {
        let (Request::Input { pane, .. }
        | Request::Paste { pane, .. }
        | Request::PasteAsText { pane, .. }
        | Request::UploadToPane { pane, .. }) = request
        else {
            return None;
        };
        if !stamp.leaves_text() {
            return None;
        }
        let mut noted = self.noted();
        let first_only = stamp.is_on_behalf() && noted.first_only.remove(pane);
        if !noted.typed.insert(*pane) && first_only {
            return Some(error(ErrorCode::Invalid, TYPED_FIRST));
        }
        None
    }

    /// Forgets a pane that is gone.
    pub(super) fn forget(&self, pane: PaneId) {
        let mut noted = self.noted();
        noted.typed.remove(&pane);
        noted.first_only.remove(&pane);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input_latch::InputSource;

    fn input(pane: u64) -> Request {
        Request::Input {
            pane: PaneId(pane),
            bytes: b"x".to_vec(),
        }
    }

    fn refused(answer: Option<Response>) -> bool {
        matches!(
            answer,
            Some(Response::Error {
                code: ErrorCode::Invalid,
                ..
            })
        )
    }

    // Fails if `TypedInto::takes` lets the announced line through although
    // its pane has taken text (drop the `return Some(..)`), or refuses the
    // first text of a pane.
    #[test]
    fn a_line_that_may_only_be_first_is_refused_after_any_text_and_never_sent_twice() {
        let own = || Stamp::now(InputSource::OnBehalf);
        // A fresh pane takes the line.
        let fresh = TypedInto::default();
        fresh.expect_first(PaneId(1));
        assert!(fresh.takes(&input(1), own()).is_none());
        // And no second one.
        fresh.expect_first(PaneId(1));
        assert!(refused(fresh.takes(&input(1), own())));

        // What the user, a client or the core itself typed before.
        for before in [InputSource::User, InputSource::Client, InputSource::OnBehalf] {
            let typed = TypedInto::default();
            assert!(typed.takes(&input(2), Stamp::now(before)).is_none());
            assert!(typed.holds(PaneId(2)));
            typed.expect_first(PaneId(2));
            assert!(refused(typed.takes(&input(2), own())), "{before:?}");
            // Only the announced line is refused: the next input passes.
            assert!(typed.takes(&input(2), own()).is_none());
        }
        // Pasted text counts like typed text.
        let pasted = TypedInto::default();
        let paste = Request::Paste {
            pane: PaneId(3),
            text: "rm -rf ".to_owned(),
            confirmed: false,
        };
        assert!(pasted.takes(&paste, Stamp::now(InputSource::User)).is_none());
        pasted.expect_first(PaneId(3));
        assert!(refused(pasted.takes(&input(3), own())));
    }

    // Fails if `TypedInto::takes` counts what leaves no text
    // (`stamp.leaves_text()` dropped): an answer of the terminal to the
    // shell's own question would close every pane to the line.
    #[test]
    fn an_answer_of_the_terminal_and_a_report_of_the_mouse_are_no_text() {
        let pane = TypedInto::default();
        let report = Request::Input {
            pane: PaneId(4),
            bytes: b"\x1b[<35;10;5M".to_vec(),
        };
        assert!(pane.takes(&input(4), Stamp::now(InputSource::Reply)).is_none());
        assert!(pane.takes(&report, Stamp::now(InputSource::Pointer)).is_none());
        assert!(!pane.holds(PaneId(4)));
        // Another pane's text is not this pane's, and a pane that is gone
        // is forgotten.
        assert!(pane.takes(&input(5), Stamp::now(InputSource::User)).is_none());
        assert!(pane.holds(PaneId(5)) && !pane.holds(PaneId(4)));
        pane.forget(PaneId(5));
        assert!(!pane.holds(PaneId(5)));
    }
}
