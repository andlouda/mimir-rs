//! Auto mode of a pane, switched by the user (docs/SPEC.md, "Automodus
//! eines Panes"): every command an AI client sends there with
//! `run_command` runs without a question, all but the hard list.
//!
//! The switch lives in the core's gate, in memory, for this run. The
//! window only asks for it, as the user, with
//! [`WorkspaceEvent::AutoMode`]: with Ctrl+Shift+T for the active pane and
//! from the menu of a pane. Switching it on never happens at one key press
//! or click: the bar of `confirm_lift` asks first and says what it allows.
//! Switching it off happens at once. What the gate says afterwards comes
//! back in the state of AI access ([`AiState::auto_mode`]), and only that
//! is shown: a mark in the header that never gives way, and a line at the
//! bottom of the window when it changes.
//!
//! The window does not ask where the gate would refuse anyway (an isolated
//! pane, a vault that is there and not open, a pane on an SSH host while
//! the developer mode with its switch SSH is off) and says why instead.
//! The gate checks all of it itself all the same.
//!
//! A pane an AI client opened: the gate says which of them take auto mode
//! over from the pane they were opened beside ([`AiState::auto_inherit`];
//! the window only says "now", the gate decides and logs it) and about
//! which the user is asked once ([`AiState::auto_offer`]).

use gpui::Context;
use mimir_core::access::{PaneSite, Widening};
use mimir_proto::PaneId;
use rust_i18n::t;

use super::{ToggleAutoMode, Workspace, WorkspaceEvent};
use crate::ai_page::AiState;
use crate::tags::{Tag, TagLook};

impl Workspace {
    /// Whether the pane is in auto mode, as the gate said last.
    pub fn in_auto_mode(&self, pane: PaneId) -> bool {
        self.ai_state.auto_mode.contains(&pane.0)
    }

    /// The mark of a pane in auto mode; `None` for any other.
    pub(super) fn auto_mode_tag(&self, pane: PaneId) -> Option<Tag> {
        self.in_auto_mode(pane).then(|| Tag {
            text: t!("tag.auto_mode").into_owned(),
            look: TagLook::Unasked,
        })
    }

    fn site_of(&self, pane: PaneId) -> PaneSite {
        if self.is_local_pane(pane) {
            PaneSite::Local
        } else {
            PaneSite::Ssh
        }
    }

    /// Asks the gate to switch auto mode of a pane the other way round from
    /// what it said last. Where the gate would refuse, the window says why
    /// and asks nothing.
    pub(super) fn toggle_auto_mode_of(&mut self, pane: PaneId, cx: &mut Context<Self>) {
        if !self.panes.contains_key(&pane) {
            return;
        }
        let site = self.site_of(pane);
        if self.in_auto_mode(pane) {
            // A no: at once, without a question.
            cx.emit(WorkspaceEvent::AutoMode {
                pane,
                on: false,
                site,
            });
            return;
        }
        if self.isolated.contains(&pane) {
            self.note = Some(t!("notice.auto_isolated", pane = pane.0).into_owned());
            cx.notify();
            return;
        }
        let waits = self
            .ai_state
            .seals
            .is_some_and(mimir_core::seal::SealState::waits_for_vault);
        if waits {
            self.note = Some(t!("notice.auto_needs_vault", pane = pane.0).into_owned());
            cx.notify();
            return;
        }
        if site == PaneSite::Ssh && !self.ai_state.developer.ssh_free() {
            self.note = Some(t!("notice.auto_needs_developer", pane = pane.0).into_owned());
            cx.notify();
            return;
        }
        let auto = Widening::AutoMode { pane: pane.0 };
        if !self.lift_is_confirmed(&auto) {
            self.ask_to_lift(auto, None, cx);
            return;
        }
        cx.emit(WorkspaceEvent::AutoMode {
            pane,
            on: true,
            site,
        });
    }

    /// Ctrl+Shift+T: the active pane.
    pub(super) fn toggle_auto_mode(
        &mut self,
        _: &ToggleAutoMode,
        _: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(pane) = self.active {
            self.toggle_auto_mode_of(pane, cx);
        }
    }

    /// The user said yes to the bar about auto mode of a pane.
    pub(super) fn auto_mode_confirmed(&mut self, pane: PaneId, cx: &mut Context<Self>) {
        if !self.in_auto_mode(pane) {
            self.toggle_auto_mode_of(pane, cx);
        }
    }

    /// What changed about auto mode between the state the window had and
    /// the one the gate says now: the line at the bottom of the window says
    /// it for a pane that is still there. Then the panes clients opened:
    /// those the gate lets take auto mode over are told to it once, and
    /// about each of the others the user is asked once. `true` if a mark
    /// changed.
    pub(super) fn auto_mode_changed(
        &mut self,
        before: &AiState,
        now: &AiState,
        cx: &mut Context<Self>,
    ) -> bool {
        let changed = before.auto_mode != now.auto_mode;
        if changed {
            for pane in now.auto_mode.symmetric_difference(&before.auto_mode) {
                if !self.panes.contains_key(&PaneId(*pane)) {
                    continue;
                }
                self.note = Some(if now.auto_mode.contains(pane) {
                    t!("notice.auto_on", pane = *pane).into_owned()
                } else {
                    t!("notice.auto_off", pane = *pane).into_owned()
                });
            }
        }
        for pane in &now.auto_inherit {
            if self.auto_settled.insert(*pane) {
                cx.emit(WorkspaceEvent::AutoInherit { pane: PaneId(*pane) });
            }
        }
        // One question at a time: the next pane is asked about when this
        // state comes again.
        let offered = now
            .auto_offer
            .iter()
            .copied()
            .find(|pane| !self.auto_settled.contains(pane));
        if let Some(pane) = offered {
            if self.panes.contains_key(&PaneId(pane)) && self.lifting.is_none() && self.preset_asked.is_none() {
                self.auto_settled.insert(pane);
                cx.emit(WorkspaceEvent::AutoOfferSettled { pane: PaneId(pane) });
                self.ask_to_lift(Widening::AutoMode { pane }, None, cx);
            }
        }
        changed
    }
}
