//! Simple AI commands without a question, set per pane by the user
//! (docs/SPEC.md, "Einfache Befehle ohne Frage, je Pane").
//!
//! The switch lives in the core's gate. The window only asks for it, as
//! the user, with [`WorkspaceEvent::SimpleCommands`]: from the context menu
//! of a pane, with Ctrl+Shift+X for the active pane and from the overview
//! for the row with the cursor. What the gate says afterwards comes back
//! in the state of AI access ([`AiState::simple_commands_unasked`]), and
//! only that is shown: a mark in the header, in the sidebar and on the
//! overview, and a line at the bottom of the window when it changes.
//!
//! The window does not ask where the gate would refuse anyway: for an
//! isolated pane, while the vault is there and not open (the switch is an
//! entry with a seal, owner's decision D7), and for a pane on an SSH host
//! while the developer mode with its switch SSH is off. It says why
//! instead. The gate checks all of it itself all the same.

use gpui::Context;
use mimir_core::access::PaneSite;
use mimir_proto::PaneId;
use rust_i18n::t;

use super::{ToggleSimpleCommands, Workspace, WorkspaceEvent};
use crate::ai_page::AiState;
use crate::tags::{Tag, TagLook};

impl Workspace {
    /// Whether simple AI commands run unasked in this pane, as the gate
    /// said last.
    pub fn simple_commands_unasked(&self, pane: PaneId) -> bool {
        self.ai_state.simple_commands_unasked.contains(&pane.0)
    }

    /// The mark of a pane whose simple AI commands run unasked; `None` for
    /// one that asks.
    pub(super) fn simple_commands_tag(&self, pane: PaneId) -> Option<Tag> {
        self.simple_commands_unasked(pane).then(|| Tag {
            text: t!("tag.simple_unasked").into_owned(),
            look: TagLook::Unasked,
        })
    }

    /// Asks the gate to switch simple AI commands in a pane the other way
    /// round from what it said last. Where the gate would refuse, the window
    /// says why and asks nothing.
    pub(super) fn toggle_simple_commands_of(&mut self, pane: PaneId, cx: &mut Context<Self>) {
        if !self.panes.contains_key(&pane) {
            return;
        }
        let on = !self.simple_commands_unasked(pane);
        if on && self.isolated.contains(&pane) {
            self.note = Some(t!("notice.simple_isolated", pane = pane.0).into_owned());
            cx.notify();
            return;
        }
        // The switch counts only with its seal: without the open vault it
        // could not get one.
        let waits = self
            .ai_state
            .seals
            .is_some_and(mimir_core::seal::SealState::waits_for_vault);
        if on && waits {
            self.note = Some(t!("notice.simple_needs_vault", pane = pane.0).into_owned());
            cx.notify();
            return;
        }
        let site = if self.is_local_pane(pane) {
            PaneSite::Local
        } else {
            PaneSite::Ssh
        };
        if on && site == PaneSite::Ssh && !self.ai_state.developer.ssh_free() {
            self.note = Some(t!("notice.simple_needs_developer", pane = pane.0).into_owned());
            cx.notify();
            return;
        }
        // Letting commands run unasked never happens at one key press or
        // click: the user confirms it first (`confirm_lift`). Asking again
        // does.
        let unasked = mimir_core::access::Widening::SimpleCommandsUnasked { pane: pane.0 };
        if on && !self.lift_is_confirmed(&unasked) {
            self.ask_to_lift(unasked, None, cx);
            return;
        }
        cx.emit(WorkspaceEvent::SimpleCommands { pane, on, site });
    }

    /// Ctrl+Shift+X: the active pane.
    pub(super) fn toggle_simple_commands(
        &mut self,
        _: &ToggleSimpleCommands,
        _: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(pane) = self.active {
            self.toggle_simple_commands_of(pane, cx);
        }
    }

    /// What changed about simple AI commands between the state the window
    /// had and the one the gate says now: the line at the bottom of the
    /// window says it for each pane that is still there, the one that
    /// changed last. `true` if anything changed.
    pub(super) fn simple_commands_changed(&mut self, before: &AiState, now: &AiState) -> bool {
        if before.simple_commands_unasked == now.simple_commands_unasked {
            return false;
        }
        let mut said = None;
        for pane in now
            .simple_commands_unasked
            .symmetric_difference(&before.simple_commands_unasked)
        {
            if !self.panes.contains_key(&PaneId(*pane)) {
                continue;
            }
            said = Some(if now.simple_commands_unasked.contains(pane) {
                t!("notice.simple_on", pane = *pane).into_owned()
            } else {
                t!("notice.simple_off", pane = *pane).into_owned()
            });
        }
        if said.is_some() {
            self.note = said;
        }
        true
    }

    /// Tells the view of every pane whether its simple AI commands run
    /// unasked, for the words of its context menu.
    pub(super) fn tell_simple_commands(&self, cx: &mut Context<Self>) {
        for (pane, held) in &self.panes {
            let unasked = self.simple_commands_unasked(*pane);
            held.view
                .update(cx, |view, cx| view.set_simple_commands_unasked(unasked, cx));
        }
    }
}
