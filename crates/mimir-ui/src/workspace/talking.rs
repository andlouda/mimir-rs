//! Talking to the program of a pane in auto mode, switched by the user
//! (docs/SPEC.md, "Mit dem Programm im Pane sprechen"): AI clients send
//! text, keys and Enter to that program without a question, so that one AI
//! can instruct another.
//!
//! The switch lives in the core's gate, on the entry of auto mode of the
//! pane, in memory. The window only asks for it, as the user, with
//! [`WorkspaceEvent::Talking`]: with Ctrl+Shift+Alt+Y for the active pane
//! and from the menu of a pane. Switching it on never happens at one key
//! press or click: the bar of `confirm_lift` asks first and says, in fixed
//! words, that Mimir cannot read what the program does with the text and
//! that the fixed list of auto mode does not hold there. Switching it off
//! happens at once. What the gate says afterwards comes back in the state of
//! AI access ([`AiState::auto_talking`]), and only that is shown: the mark
//! of the pane says it wherever it says auto mode.
//!
//! The window does not ask where the gate would refuse anyway (a pane that
//! is not in auto mode) and says why instead. The gate checks it itself all
//! the same.

use gpui::Context;
use mimir_core::access::Widening;
use mimir_proto::PaneId;
use rust_i18n::t;

use super::{ToggleTalking, Workspace, WorkspaceEvent};
use crate::ai_page::AiState;
use crate::tags::Tag;

impl Workspace {
    /// Whether clients may talk to the program of the pane, as the gate said
    /// last. Never without its auto mode.
    pub fn in_talking(&self, pane: PaneId) -> bool {
        self.in_auto_mode(pane) && self.ai_state.auto_talking.contains(&pane.0)
    }

    /// The mark of a pane in auto mode whose program clients may talk to;
    /// `None` for any other. While the standing approvals rest everything
    /// asks there too, and the mark of auto mode says that instead.
    pub(super) fn talking_tag(&self, pane: PaneId) -> Option<Tag> {
        let counts = self.in_talking(pane) && !self.ai_state.auto_rests;
        counts.then(crate::tags::talking_tag)
    }

    /// What the bar says before talking goes on: what goes through, that
    /// Mimir cannot read what the program makes of it, that the fixed list
    /// does not hold there, and whether the pane runs on this machine.
    /// Fixed words and a pane number: nothing a client or a program wrote.
    pub(super) fn talking_lift_words(&self, pane: PaneId) -> String {
        let where_it_runs = if self.is_local_pane(pane) {
            t!("lift.talking_local")
        } else {
            t!("lift.talking_host")
        };
        [t!("lift.talking", pane = pane.0), where_it_runs].join(" ")
    }

    /// Asks the gate to switch talking in a pane the other way round from
    /// what it said last. Where the gate would refuse, the window says why
    /// and asks nothing.
    pub(super) fn toggle_talking_of(&mut self, pane: PaneId, cx: &mut Context<Self>) {
        if !self.panes.contains_key(&pane) {
            return;
        }
        if self.ai_state.auto_talking.contains(&pane.0) {
            // A no: at once, without a question.
            cx.emit(WorkspaceEvent::Talking { pane, on: false });
            return;
        }
        if !self.in_auto_mode(pane) {
            self.note = Some(t!("notice.talking_needs_auto", pane = pane.0).into_owned());
            cx.notify();
            return;
        }
        let talking = Widening::Talking { pane: pane.0 };
        if !self.lift_is_confirmed(&talking) {
            self.ask_to_lift(talking, None, cx);
            return;
        }
        cx.emit(WorkspaceEvent::Talking { pane, on: true });
    }

    /// Ctrl+Shift+Alt+Y: the active pane.
    pub(super) fn toggle_talking(
        &mut self,
        _: &ToggleTalking,
        _: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(pane) = self.active {
            self.toggle_talking_of(pane, cx);
        }
    }

    /// The user said yes to the bar about talking in a pane.
    pub(super) fn talking_confirmed(&mut self, pane: PaneId, cx: &mut Context<Self>) {
        if !self.in_talking(pane) {
            self.toggle_talking_of(pane, cx);
        }
    }

    /// What changed about talking between the state the window had and the
    /// one the gate says now: the line at the bottom of the window says it
    /// for the panes that are still there, where auto mode did not end with
    /// it (that has its own line). A bar that asks for it goes where its
    /// pane left auto mode. `true` if a mark changed.
    pub(super) fn talking_changed(
        &mut self,
        before: &AiState,
        now: &AiState,
        cx: &mut Context<Self>,
    ) -> bool {
        if let Some(Widening::Talking { pane }) = self.lift_asked() {
            if !now.auto_mode.contains(&pane) {
                self.drop_lift(cx);
            }
        }
        if before.auto_talking == now.auto_talking {
            return false;
        }
        let is_there = |pane: &&u64| self.panes.contains_key(&PaneId(**pane));
        let on = now.auto_talking.difference(&before.auto_talking);
        let off = before.auto_talking.difference(&now.auto_talking);
        let begun = on
            .filter(is_there)
            .map(|pane| t!("notice.talking_on", pane = *pane).into_owned());
        let ended = off
            .filter(is_there)
            .filter(|pane| now.auto_mode.contains(*pane))
            .map(|pane| t!("notice.talking_off", pane = *pane).into_owned());
        let said: Vec<String> = ended.chain(begun).collect();
        if !said.is_empty() {
            self.note = Some(said.join(" "));
        }
        true
    }
}
