//! What an AI may do in each pane, for the page "AI" (docs/SPEC.md, "Was
//! die KI in jedem Pane darf"; owner's decision D7).
//!
//! The window knows its panes, what they are called and which of them are
//! isolated or on a server; the gate says which a seal keeps back, where
//! simple commands run unasked and what the user allowed for a pane. The
//! rows are put together here from both, anew whenever either changes, and
//! nothing of them is kept. The switches at a row do what the keys and the
//! menu of the pane do.

use gpui::Context;
use mimir_proto::control::Level;
use mimir_proto::PaneId;
use rust_i18n::t;

use super::Workspace;
use crate::ai_page::{held_back, AiPageEvent, PaneReach, PaneRow};

impl Workspace {
    /// A row for every open pane, in the order of their numbers, with what
    /// the gate said last. None where AI clients cannot connect in this
    /// run at all.
    pub(super) fn pane_rows(&self) -> Vec<PaneRow> {
        let state = &self.ai_state;
        if state.unavailable.is_some() {
            return Vec::new();
        }
        // Until the owner said how the approvals stand they count as
        // resting: no row says that commands run unasked before it is known.
        let approvals_rest = state
            .presets
            .as_ref()
            .is_none_or(|presets| held_back(presets).is_some());
        let mut panes: Vec<PaneId> = self.panes.keys().copied().collect();
        panes.sort_unstable();
        panes
            .into_iter()
            .map(|pane| PaneRow {
                pane: pane.0,
                name: self.sidebar_label(pane).unwrap_or_default(),
                host: self
                    .pane_hosts
                    .get(&pane)
                    .cloned()
                    .unwrap_or_else(|| self.host.clone()),
                reach: if self.is_server_pane(pane) && !self.is_withheld(pane) {
                    PaneReach::Server
                } else if self.isolated.contains(&pane) {
                    PaneReach::Isolated
                } else if state.isolated_elsewhere.contains(&pane.0) {
                    PaneReach::IsolatedElsewhere
                } else if self.is_withheld(pane) {
                    PaneReach::Withheld
                } else {
                    PaneReach::Reached
                },
                simple: state.simple_commands_unasked.contains(&pane.0),
                unasked: state.auto_mode.contains(&pane.0) && !state.auto_rests,
                approvals_rest,
                permissions: state
                    .pane_permissions
                    .get(&pane.0)
                    .cloned()
                    .unwrap_or_default(),
                highest: state
                    .pane_levels
                    .get(&pane.0)
                    .copied()
                    .unwrap_or(Level::Run),
            })
            .collect()
    }

    /// Tells the page "AI", while it is shown, what holds in the panes now:
    /// one was opened, closed, named or isolated, or the gate said more.
    pub(super) fn tell_pane_rows(&self, cx: &mut Context<Self>) {
        if let Some((page, _)) = &self.ai {
            let rows = self.pane_rows();
            page.update(cx, |page, cx| page.set_panes(rows, cx));
        }
    }

    /// A switch at a pane on the page "AI". `true` if this window does it;
    /// everything else on that page goes to whoever owns the gate.
    pub(super) fn pane_switched_on_page(
        &mut self,
        event: &AiPageEvent,
        cx: &mut Context<Self>,
    ) -> bool {
        match event {
            AiPageEvent::PaneIsolationToggled(pane) => {
                let pane = PaneId(*pane);
                if self.panes.contains_key(&pane) {
                    self.isolate_by_user(pane, !self.isolated.contains(&pane), cx);
                }
                true
            }
            AiPageEvent::PaneSimpleToggled(pane) => {
                self.ask_again_in(PaneId(*pane), cx);
                true
            }
            AiPageEvent::AutoModeAllOff => {
                self.auto_mode_all_off(cx);
                true
            }
            AiPageEvent::OpenToggled => {
                self.toggle_open_mode(cx);
                true
            }
            // Raising a level gives a right: the gate refuses it while the
            // vault is there and not open, and the window says why instead
            // of asking. Everything else is the gate's to decide.
            AiPageEvent::PaneLevelChosen(pane, highest) => {
                let now = self
                    .ai_state
                    .pane_levels
                    .get(pane)
                    .copied()
                    .unwrap_or(Level::Run);
                let waits = self
                    .ai_state
                    .seals
                    .is_some_and(mimir_core::seal::SealState::waits_for_vault);
                let refused = waits && *highest > now;
                if refused {
                    self.note = Some(t!("notice.level_needs_vault", pane = *pane).into_owned());
                    cx.notify();
                }
                refused
            }
            _ => false,
        }
    }

    /// The mark of a pane whose session the user isolated in another window,
    /// as the gate said last; `None` for any other.
    pub(super) fn isolated_elsewhere_tag(&self, pane: PaneId) -> Option<crate::tags::Tag> {
        let is_so = self.ai_state.isolated_elsewhere.contains(&pane.0);
        is_so.then(crate::tags::isolated_elsewhere_tag)
    }
}
