//! Talking to the program in a pane in auto mode (`docs/SPEC.md`, "Mit dem
//! Programm im Pane sprechen"): the user lets AI clients send text, keys and
//! Enter to the program in one pane without a question, so that one AI can
//! instruct another.
//!
//! It is a second switch on top of auto mode, and never comes with it:
//!
//! - Only the window switches it on, as the user, with a ticket of its own
//!   the user confirmed ([`Widening::Talking`]), in a pane that is in auto
//!   mode, and after its entry in the log ([`TALKING_ON`]). There is no tool
//!   for it and there must never be one.
//! - It lives in the entry of auto mode of its pane, in memory: whatever
//!   ends auto mode there ends it, and nothing brings it back. A pane that
//!   takes auto mode over does not take this over.
//! - It covers `write_text`, `send_key` and `send_enter` into this pane, and
//!   only while a program stands in the foreground there: the host of the
//!   pane says that its shell does not wait at its prompt. At a prompt, and
//!   where nobody can tell, everything asks as in every pane: a command for
//!   a shell is `run_command`, which the judge reads. So Enter never reaches
//!   a shell unasked (finding H2 of the second review of auto mode stays
//!   closed).
//! - Text with a control character that is no line break asks as ever: an
//!   escape sequence or the marks of a paste are no words.
//! - What it let through is looked at once more right before it is carried
//!   out, by the proof every unasked text is held to (`Gate::unasked`).
//!
//! The gate cannot read what the program does with the text. The hard list
//! of auto mode does not hold there; what does are the hooks of that program
//! where it has any, its own sandbox and the box of the pane.
//!
//! [`Widening::Talking`]: super::super::Widening::Talking

use mimir_proto::control::Tool;
use tokio::time::timeout;

use super::super::at_click::Seen;
use super::super::why_void::VoidReason;
use super::super::{Gate, State, UserChange};

/// What the audit entry says of text, a key or Enter that went into a pane
/// without a question because the user lets clients talk to its program.
pub const PANE_TALKING: &str = "pane_talking";
/// The words of the entries for talking switched on and off. An end that
/// came with the end of auto mode is said by the entry of that end.
pub const TALKING_ON: &str = "auto_talking_on";
pub const TALKING_OFF: &str = "auto_talking_off";

/// What a client is told whose call talking let through and does not any
/// more.
pub(in crate::access) const TALKING_GONE: &str =
    "Nothing was sent: the user's switch for talking to the \
    program in this pane went off, or the shell of the pane waits at its prompt again, before \
    this call was carried out. Call again; Mimir asks the user then. A command for a shell \
    is run_command.";

/// Whether a character of a text steers a terminal or a program instead of
/// being read by it: every control character but the two line breaks a
/// program takes as Enter or as a new line, and the two separators Unicode
/// has for lines and paragraphs.
fn steers(character: char) -> bool {
    match character {
        '\n' | '\r' => false,
        '\u{2028}' | '\u{2029}' => true,
        other => other.is_control(),
    }
}

/// Whether talking can cover this call at all, in whichever pane: Enter, a
/// named key, and text that holds nothing that steers.
pub fn is_talk(tool: &Tool) -> bool {
    match tool {
        Tool::SendEnter { .. } | Tool::SendKey { .. } => true,
        Tool::WriteText { text, .. } => !text.chars().any(steers),
        _ => false,
    }
}

impl State {
    /// Whether the user switched talking on in this pane and nothing ended
    /// it or the auto mode it rests on.
    pub(in crate::access) fn has_talking(&self, pane: u64) -> bool {
        self.auto.on.get(&pane).is_some_and(|auto| auto.talking)
    }

    /// Ends talking in a pane and leaves its auto mode: in memory, at once,
    /// with the entry owed to the log.
    pub(in crate::access) fn end_talking(&mut self, pane: u64) {
        let was_on = self
            .auto
            .on
            .get_mut(&pane)
            .is_some_and(|auto| std::mem::take(&mut auto.talking));
        if was_on {
            self.auto.talking_unlogged.push(pane);
        }
    }
}

impl Gate {
    /// Switches talking in a pane, as the user did in the window. Returns
    /// whether clients may talk to the program of the pane afterwards.
    ///
    /// On only with the user's confirmation ([`Gate::begin_ticketed`]; this
    /// plain way in refuses it), in a pane that is in auto mode, and only
    /// after its entry in the log. Off always holds, at once.
    pub fn set_talking(&self, pane: u64, on: bool) -> bool {
        self.finish(self.begin(UserChange::Talking { pane, on }))
    }

    /// Switches talking on, for a change that was begun when `seen` takings
    /// had been.
    pub(in crate::access) fn switch_talking_on(&self, pane: u64, seen: Seen) -> bool {
        let _turn = self.switching();
        if self.yes_waits_for_vault() {
            return false;
        }
        if self.talking(pane) {
            return true;
        }
        // Never without auto mode, and never where that does not count.
        if !self.auto_mode(pane) {
            self.yes_is_void(VoidReason::PaneNotOpen);
            return false;
        }
        // Not without its entry in the log; the state is not locked while
        // the log is waited for.
        if !self.is_logged(self.audit.record(&self.pane_entry(pane, TALKING_ON))) {
            return false;
        }
        // Looked at again and set in the same look: auto mode may have ended
        // in between, and nothing goes on if the user took anything away
        // since.
        let set = self.gives(seen, |_| {
            let counts = self.auto_mode(pane);
            let mut state = self.state();
            let state = &mut *state;
            let isolated = state.isolated.contains(&pane);
            match state.auto.on.get_mut(&pane) {
                Some(auto) if counts && !isolated => {
                    auto.talking = true;
                    true
                }
                _ => false,
            }
        });
        if set != Some(true) {
            self.yes_is_void(VoidReason::PaneNotOpen);
            self.audit
                .record_or_count(&self.pane_entry(pane, TALKING_OFF));
            return false;
        }
        self.talking(pane)
    }

    /// Whether clients may talk to the program of this pane right now: the
    /// user switched it on, and auto mode of the pane counts.
    pub fn talking(&self, pane: u64) -> bool {
        // Auto mode first: that look ends what a locked vault or a switch
        // that went off ends.
        self.auto_mode(pane) && self.state().has_talking(pane)
    }

    /// Every pane talking is switched on in, for the marks of the window.
    pub fn talking_switched(&self) -> Vec<u64> {
        let state = self.state();
        let panes = state.auto.on.iter();
        panes
            .filter(|(_, auto)| auto.talking)
            .map(|(pane, _)| *pane)
            .collect()
    }

    /// Whether this call goes into its pane without a question because the
    /// user lets clients talk to the program there. All of it has to hold:
    /// the call is talk ([`is_talk`]), the switch of the pane is on, the
    /// standing approvals count, nobody doubts whether another window has
    /// isolated the pane, and the host of the pane says that its shell does
    /// not wait at its prompt. Where the host does not say in time, it
    /// does not hold.
    pub(in crate::access) async fn talking_lets(&self, tool: &Tool) -> bool {
        if !is_talk(tool) {
            return false;
        }
        let Some(pane) = tool.pane() else {
            return false;
        };
        if !self.talking(pane) || !self.standing_counts() || self.state().is_in_doubt(pane) {
            return false;
        }
        let patience = self.state().remotes_patience;
        let waits = timeout(patience, self.executor.shell_waits(pane))
            .await
            .ok()
            .flatten();
        // Asked of the host last, and looked at once more behind it: the
        // user may have said no while the host was asked.
        waits == Some(false) && self.talking(pane) && self.standing_counts()
    }

    /// The entries for talking that was switched off and left auto mode
    /// standing ([`State::end_talking`]). May wait for the log.
    pub(in crate::access) fn log_talking_ends(&self) {
        let ends = std::mem::take(&mut self.state().auto.talking_unlogged);
        for pane in ends {
            self.audit
                .record_or_count(&self.pane_entry(pane, TALKING_OFF));
        }
    }
}
