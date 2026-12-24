//! What the window closes to clients beside the core, and what it hands
//! the gate of a pane (`docs/SPEC.md`, "Isolation: was über ein Terminal
//! hinaus gilt", findings I1, I6, I7 and I8 of the audit of the isolation).
//!
//! - The window has its own copy of the terminal of every pane, and
//!   answers a client's "last output" from it. The core says at which
//!   place of the stream of a pane everything so far is closed to clients
//!   (`Event::PaneClosedToClients`): the window closes its copy there, not
//!   by its own clock ([`Workspace::closed_to_clients`]).
//! - **The title** a program set is content of the pane. One of the time a
//!   pane was isolated, or of before a pane entered a session that is
//!   closed, is not told to a client: it hears "Shell" until the program
//!   sets a title anew ([`Workspace::told_title`]). The user's own view is
//!   not changed.
//! - **An isolated pane** is handed to the gate with its number alone, so
//!   that the gate can count it: the second layer beside the gate's own
//!   ([`Workspace::kept_from_the_gate`]).

use mimir_core::CLOSED_TAIL;
use mimir_proto::control::PaneInfo;
use mimir_proto::{ErrorCode, PaneId};
use rust_i18n::t;

use super::Workspace;

impl Workspace {
    /// The user lifted the isolation of a pane: the title it has now is of
    /// the isolated time. The core closes the terminal once, and once more
    /// after each of the next pieces of output ([`CLOSED_TAIL`]); until it
    /// has said all of these, a title that arrives is one of before.
    pub(super) fn hold_title(&mut self, pane: PaneId) {
        self.titles_held.insert(pane, 1 + CLOSED_TAIL);
    }

    /// The core closed everything the pane holds at this place of its
    /// stream: the window's copy is closed at the same place, and the
    /// title of before is held back.
    pub(super) fn closed_to_clients(&mut self, pane: PaneId, cx: &mut gpui::Context<Self>) {
        if let Some(held) = self.panes.get(&pane) {
            held.view.update(cx, |view, _| view.close_to_clients());
        }
        let awaited = self.titles_held.entry(pane).or_insert(0);
        *awaited = awaited.saturating_sub(1);
    }

    /// The program of a pane set its title. A client is told it again,
    /// unless the core has not yet said every place it closes: then the
    /// title can be one of the output that was on its way.
    pub(super) fn title_was_set(&mut self, pane: PaneId) {
        if self.titles_held.get(&pane) == Some(&0) {
            self.titles_held.remove(&pane);
        }
    }

    /// The title of a pane as a client is told it: what
    /// [`Workspace::pane_label`] says, or what a pane without a title is
    /// called while its title is held back.
    pub(super) fn told_title(&self, pane: PaneId) -> Option<String> {
        if !self.titles_held.contains_key(&pane) {
            return self.pane_label(pane);
        }
        self.panes.get(&pane)?;
        Some(self.described_with_isolation(pane, t!("pane.shell").into_owned()))
    }

    /// The core could not write the mark of a lifted isolation: the pane
    /// is isolated again, as it still is at the gate, and the user is told
    /// why (`crate::isolation_marks`, finding I4 of the audit of the
    /// isolation). A pane that is gone by now is none to isolate.
    pub fn isolation_not_lifted(
        &mut self,
        pane: PaneId,
        code: ErrorCode,
        message: &str,
        cx: &mut gpui::Context<Self>,
    ) {
        if !self.panes.contains_key(&pane) {
            return;
        }
        self.isolate_by_user(pane, true, cx);
        let reason = crate::refusal::reason(code, message);
        let said = t!(
            "notice.isolation_not_lifted",
            pane = pane.0,
            reason = reason
        );
        self.show_notice(said.into_owned(), cx);
    }

    /// The core could not write down that a pane is isolated: the pane is
    /// isolated all the same, and the user is told that the mark holds for
    /// this run alone.
    pub fn isolation_not_written(
        &mut self,
        pane: PaneId,
        code: ErrorCode,
        message: &str,
        cx: &mut gpui::Context<Self>,
    ) {
        if !self.panes.contains_key(&pane) {
            return;
        }
        let reason = crate::refusal::reason(code, message);
        let said = t!(
            "notice.isolation_not_written",
            pane = pane.0,
            reason = reason
        );
        self.show_notice(said.into_owned(), cx);
    }

    /// An isolated pane as the gate is handed it: its number, so that it
    /// can be counted, and nothing else.
    pub(super) fn kept_from_the_gate(pane: PaneId) -> PaneInfo {
        PaneInfo {
            pane: pane.0,
            title: String::new(),
            host: String::new(),
            active: false,
            minimized: false,
            zoomed: false,
            name: None,
            agent: None,
            tmux: false,
            folder: None,
            simple_commands_unasked: false,
        }
    }
}
