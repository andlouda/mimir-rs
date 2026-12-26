//! How the user's yes came (`docs/SPEC.md`, "Wie ein Ja kam"; finding H2 of
//! the audit of the control interface and T2 of the threat model, 24
//! December 2026).
//!
//! Mimir cannot tell a key the user pressed from one a program of the
//! desktop session made (XTEST on X11, a virtual keyboard on some Wayland
//! compositors), and neither a click. What it can do is say in the audit
//! log by which way a yes arrived, so that a yes nobody gave can be found:
//! the window tells the gate with the answer, through the [`Shown`] it got
//! with the question, and the second entry of the call names it in
//! `allowed_by`. An answer from an executor that says nothing of the way
//! (a test, an older window) leaves the entry as it was.

use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::Arc;

use super::Shown;

/// The way an answer of the user reached the window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AnswerWay {
    /// The key chord for the answer (Ctrl+Shift+Y, Ctrl+Shift+N).
    Key,
    /// A press of the pointer on the button of the answer.
    Click,
    /// A touch of the hardware key. No question takes one yet; the word
    /// is kept for it (`docs/BLOCKED.md`).
    HardwareKey,
}

impl AnswerWay {
    /// The three ways.
    pub const ALL: [AnswerWay; 3] = [AnswerWay::Key, AnswerWay::Click, AnswerWay::HardwareKey];

    /// The word in `allowed_by` of an audit entry: one of
    /// `crate::audit::YES_WAYS`.
    pub fn word(self) -> &'static str {
        match self {
            AnswerWay::Key => "yes_key",
            AnswerWay::Click => "yes_click",
            AnswerWay::HardwareKey => "yes_hardware_key",
        }
    }

    fn code(self) -> u8 {
        match self {
            AnswerWay::Key => 1,
            AnswerWay::Click => 2,
            AnswerWay::HardwareKey => 3,
        }
    }

    fn of_code(code: u8) -> Option<Self> {
        Self::ALL.into_iter().find(|way| way.code() == code)
    }
}

/// Where the window says how the answer to one question came. The gate
/// keeps one end while the question is with the window.
#[derive(Debug, Clone, Default)]
pub struct How(Arc<AtomicU8>);

impl How {
    fn set(&self, way: AnswerWay) {
        self.0.store(way.code(), Ordering::SeqCst);
    }

    /// What the window said, if it said anything.
    pub fn get(&self) -> Option<AnswerWay> {
        AnswerWay::of_code(self.0.load(Ordering::SeqCst))
    }
}

impl Shown {
    /// The window says how the user's answer came, before it hands the
    /// answer on.
    pub fn answered_by(&self, way: AnswerWay) {
        self.how.set(way);
    }

    /// The end the gate keeps: what the window says through
    /// [`Shown::answered_by`] is read here.
    pub fn how(&self) -> How {
        self.how.clone()
    }
}
