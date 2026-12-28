//! What follows from the core's answer when the window told it that a
//! pane is isolated or no longer is (`docs/SPEC.md`, "Isolation: was über
//! ein Terminal hinaus gilt", finding I4 of the audit of the isolation).
//!
//! The window told the core (`Request::SealRecord`) and did not read the
//! answer: a mark that could not be written was nobody's business, the
//! gate had opened the pane already, and a client read the record of the
//! isolated time. Now:
//!
//! - **Isolating** holds at once, at the gate and in the window. If the
//!   mark is not written, the user is told ([`Outcome::NotWritten`]).
//! - **Lifting** reaches the gate only once the core has written the mark
//!   ([`Outcome::Open`]). If it has not, the pane stays isolated at the
//!   gate, the window isolates it again and says why
//!   ([`Outcome::NotLifted`]).
//! - **The later word holds.** The answers come back in any order; one to
//!   a word the user has taken back since changes nothing
//!   ([`Outcome::Overtaken`], [`Turns`]).

use std::collections::HashMap;

use mimir_proto::{ErrorCode, PaneId, Response};

/// Counts what the user said about the isolation of each pane, so that an
/// answer can tell whether it is to the latest word.
#[derive(Debug, Default)]
pub struct Turns(HashMap<PaneId, u64>);

impl Turns {
    /// The user said something about this pane: the turn of that word.
    pub fn next(&mut self, pane: PaneId) -> u64 {
        let turn = self.0.entry(pane).or_insert(0);
        *turn += 1;
        *turn
    }

    /// Whether nothing was said about the pane since this turn.
    pub fn is_latest(&self, pane: PaneId, turn: u64) -> bool {
        self.0.get(&pane) == Some(&turn)
    }
}

/// What the window does with the core's answer to a mark.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// The isolation was lifted and its mark is written: the gate is told
    /// that the pane is open.
    Open,
    /// The pane was isolated and its mark is written, or the user has said
    /// something else since: nothing to do.
    Overtaken,
    /// The isolation was to be lifted and the mark is not written: the
    /// pane stays isolated, and the user is told why.
    NotLifted { code: ErrorCode, message: String },
    /// The pane is isolated and the mark is not written: the user is told.
    NotWritten { code: ErrorCode, message: String },
}

/// `isolated` is what the user said, `latest` whether they have said
/// nothing about the pane since, `response` the core's answer to
/// `Request::SealRecord`. Anything but `Response::Done` is a mark that is
/// not written.
pub fn outcome(isolated: bool, latest: bool, response: &Response) -> Outcome {
    if !latest {
        return Outcome::Overtaken;
    }
    let (code, message) = match response {
        Response::Done => {
            return if isolated {
                Outcome::Overtaken
            } else {
                Outcome::Open
            };
        }
        Response::Error { code, message } => (*code, message.clone()),
        // No answer the core gives to a mark.
        _ => (
            ErrorCode::Unavailable,
            "the core did not say that the mark is written".to_owned(),
        ),
    };
    if isolated {
        Outcome::NotWritten { code, message }
    } else {
        Outcome::NotLifted { code, message }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn failed() -> Response {
        Response::Error {
            code: ErrorCode::Unavailable,
            message: "the seal could not be written".to_owned(),
        }
    }

    /// Fails if a lifting opens the pane on any answer but "done" (the
    /// answer not read, as before), or if an answer to a word the user took
    /// back opens it.
    #[test]
    fn only_a_mark_that_is_written_and_still_meant_opens_a_pane() {
        assert_eq!(outcome(false, true, &Response::Done), Outcome::Open);
        assert!(matches!(
            outcome(false, true, &failed()),
            Outcome::NotLifted {
                code: ErrorCode::Unavailable,
                ..
            }
        ));
        // The core stopped, or answered something else: not written.
        let other = Response::Panes { panes: Vec::new() };
        assert!(matches!(
            outcome(false, true, &other),
            Outcome::NotLifted { .. }
        ));
        // Lifted, and isolated again before the core answered.
        assert_eq!(outcome(false, false, &Response::Done), Outcome::Overtaken);
        assert_eq!(outcome(false, false, &failed()), Outcome::Overtaken);
    }

    #[test]
    fn an_isolation_holds_at_once_and_says_when_its_mark_is_not_written() {
        assert_eq!(outcome(true, true, &Response::Done), Outcome::Overtaken);
        assert!(matches!(
            outcome(true, true, &failed()),
            Outcome::NotWritten { .. }
        ));
    }

    /// Fails if an answer is matched to the pane alone and not to the word
    /// it answers.
    #[test]
    fn the_latest_word_about_a_pane_is_the_one_that_counts() {
        let mut turns = Turns::default();
        let lifted = turns.next(PaneId(3));
        assert!(turns.is_latest(PaneId(3), lifted));
        let isolated_again = turns.next(PaneId(3));
        assert!(!turns.is_latest(PaneId(3), lifted));
        assert!(turns.is_latest(PaneId(3), isolated_again));
        // Another pane has its own count.
        let other = turns.next(PaneId(4));
        assert!(turns.is_latest(PaneId(4), other));
        assert!(turns.is_latest(PaneId(3), isolated_again));
        assert!(!turns.is_latest(PaneId(5), 0));
    }
}
