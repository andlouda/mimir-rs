//! "No" and "no answer" take the same time (`docs/SPEC.md`,
//! "Rückbestätigung", "Ein Nein kommt zur selben Zeit wie keine Antwort";
//! finding L4 of the audit of the control interface, 24 December 2026).
//!
//! Both are `not_confirmed` with the same sentence, so that a client does
//! not learn whether the user is at the machine. But a refusal came at
//! once, a question nobody answered after the user's time, and one the
//! window never showed after the time in the queue: the clock told what
//! the code hid. Where the program switches this on
//! ([`Gate::hold_refusals`]), every `not_confirmed` of a question that was
//! put reaches the client at the one moment the latest of them could:
//! [`QUEUE_PATIENCE`] and the user's time after the question was put. The
//! log has its entry at once; only the answer to the client waits. It
//! costs the client's time, and a client that does not want to wait may
//! leave: the call is over either way.
//!
//! A yes is not held. That the user said yes tells that they are there,
//! and nothing can hide it: the client sees the command run.

use tokio::time::Instant;

use super::{Gate, QUEUE_PATIENCE};

impl Gate {
    /// From now on a `not_confirmed` reaches a client only when a question
    /// that nobody saw would have ended. The program calls this for the
    /// gate it runs; a gate made for a test answers at once unless the
    /// test says otherwise.
    pub fn hold_refusals(&self) {
        self.state().holds_refusals = true;
    }

    /// Whether a refusal of the user is held back ([`Gate::hold_refusals`]).
    pub fn holds_refusals(&self) -> bool {
        self.state().holds_refusals
    }

    /// Waits until the moment a question put at `put` would have ended at
    /// the latest, if refusals are held. The time in which the same
    /// question is not put again counts from then: otherwise a client that
    /// asks again right after the answer would learn from "just refused"
    /// how long ago the user really said no.
    pub(super) async fn hold_the_no(&self, put: Instant, question: Option<u64>) {
        let (holds, patience) = {
            let state = self.state();
            (state.holds_refusals, state.patience)
        };
        if !holds {
            return;
        }
        tokio::time::sleep_until(put + QUEUE_PATIENCE.saturating_add(patience)).await;
        if let Some(question) = question {
            self.remember_refused(question);
        }
    }
}
