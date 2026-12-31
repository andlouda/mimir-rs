//! Simple AI commands without a question, per pane (docs/SPEC.md,
//! "Einfache Befehle ohne Frage, je Pane").
//!
//! Nothing in the window switches it on any more: what it gave, the one
//! switch "AI may work" gives (`open_mode`; the owner's word of 31 December
//! 2026). The gate still keeps it with its session, so it can be on from an
//! earlier run. Then it holds as it did, the pane carries its mark, a line
//! says when it changes, and the page "AI" has the action that ends it
//! ([`Workspace::ask_again_in`]): what was given can always be taken away.

use gpui::Context;
use mimir_proto::PaneId;
use rust_i18n::t;

use super::{Workspace, WorkspaceEvent};
use crate::ai_page::AiState;
use crate::tags::{self, Tag};

impl Workspace {
    /// Whether simple AI commands run unasked in this pane, as the gate
    /// said last.
    pub fn simple_commands_unasked(&self, pane: PaneId) -> bool {
        self.ai_state.simple_commands_unasked.contains(&pane.0)
    }

    /// The mark of a pane whose simple AI commands run unasked; `None` for
    /// one that asks.
    pub(super) fn simple_commands_tag(&self, pane: PaneId) -> Option<Tag> {
        self.simple_commands_unasked(pane).then(tags::unasked_tag)
    }

    /// The user has simple AI commands asked about again in a pane: at once.
    pub(super) fn ask_again_in(&mut self, pane: PaneId, cx: &mut Context<Self>) {
        if self.panes.contains_key(&pane) && self.simple_commands_unasked(pane) {
            let site = self.site_of(pane);
            cx.emit(WorkspaceEvent::SimpleCommands {
                pane,
                on: false,
                site,
            });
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
}
