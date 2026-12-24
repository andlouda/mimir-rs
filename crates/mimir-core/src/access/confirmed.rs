//! What the user confirmed in the window before it widened what AI clients
//! reach (`docs/SPEC.md`, "Aufheben braucht eine Bestätigung"; finding T2
//! of the threat model, 24 December 2026).
//!
//! Lifting the isolation of a pane and letting simple commands run unasked
//! in one happened at one key press, and Mimir cannot tell a key the user
//! pressed from one a program of the desktop session made. Now the window
//! asks first, and when the user has said yes the log says so and by which
//! way the yes came ([`AnswerWay`]): an entry of the user's, with the pane
//! and one of `crate::audit::YES_WAYS` in `allowed_by`.

use super::{AnswerWay, Gate};
use crate::audit::AuditEntry;

/// What the user confirmed for a pane.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Confirmed {
    /// The isolation of the pane ends: AI clients reach it again.
    IsolationLifted,
    /// Simple commands of AI clients run in the pane without a question.
    SimpleCommandsUnasked,
}

impl Confirmed {
    /// The two things.
    pub const ALL: [Confirmed; 2] = [Confirmed::IsolationLifted, Confirmed::SimpleCommandsUnasked];

    /// The word of its entry, one of `crate::audit::PANE_ACTIONS`.
    pub fn word(self) -> &'static str {
        match self {
            Confirmed::IsolationLifted => "isolation_lifted",
            Confirmed::SimpleCommandsUnasked => "simple_commands_confirmed",
        }
    }
}

impl Gate {
    /// Writes that the user confirmed this for the pane, and how the yes
    /// came. The entry decides nothing: the isolation and the switch are
    /// changed by their own calls, which the window makes after this one.
    /// `false` if the log does not take it; the change is the user's all
    /// the same.
    pub fn note_confirmed(&self, pane: u64, what: Confirmed, way: AnswerWay) -> bool {
        let entry = AuditEntry {
            allowed_by: Some(way.word().to_owned()),
            ..self.pane_entry(pane, what.word())
        };
        self.audit.record(&entry).is_ok()
    }
}
