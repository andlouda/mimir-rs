//! What lets text and Enter of a client go to an agent, for as long as it
//! holds (`docs/SPEC.md`, "Text und Enter an einen Agenten", "Ein Nein hält
//! auch an, was schon unterwegs ist"; finding M3 of the review of `w-open`).
//!
//! Between the text and its Enter lie seconds: the agent has to read, and a
//! host has to answer. A "yes, it may" that was looked up before that says
//! nothing about the moment the Enter goes in. So the gate gives such a call
//! this permit, and ends it where the user takes back what it rests on, in
//! the same step ([`TalkPermit::end`]). The core looks at it right before
//! each write.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

/// One call's permit. Whoever has a copy sees its end; it never holds again.
#[derive(Debug, Clone)]
pub struct TalkPermit(Arc<AtomicBool>);

impl TalkPermit {
    /// One that holds.
    pub fn new() -> Self {
        Self(Arc::new(AtomicBool::new(true)))
    }

    /// From now on nothing more goes in on it.
    pub fn end(&self) {
        self.0.store(false, Ordering::SeqCst);
    }

    /// Whether something may go in on it right now.
    pub fn holds(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }

    /// Whether anybody else still has a copy: the call is not over.
    pub(crate) fn is_carried(&self) -> bool {
        Arc::strong_count(&self.0) > 1
    }
}

impl Default for TalkPermit {
    fn default() -> Self {
        Self::new()
    }
}
