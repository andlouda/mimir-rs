//! Hands what the gate says of bar lists and sets of approvals to the pages
//! beside the page "AI" that show them: the page "Hooks", where bar lists are
//! changed, and the page "SSH", where a profile names them.

use gpui::Context;
use mimir_core::seal::SealState;

use super::Workspace;
use crate::hooks_page::BarsView;
use crate::ssh_page::Offered;

impl Workspace {
    pub(super) fn tell_bars(&self, cx: &mut Context<Self>) {
        let state = &self.ai_state;
        if let Some((page, _)) = &self.hooks {
            let view = BarsView {
                // Said only by a gate that runs.
                known: state.unavailable.is_none() && state.seals.is_some(),
                waits: state.seals.is_some_and(SealState::waits_for_vault),
                lists: state.bars.clone(),
                local: state.local_hook.clone(),
                local_bypassing: self.bypassing(None),
            };
            page.update(cx, |page, cx| page.set_bars(view, cx));
        }
        if let Some((page, _)) = &self.ssh {
            let offered = Offered {
                bars: state.bars.clone(),
                sets: state.sets.clone(),
            };
            page.update(cx, |page, cx| page.set_offered(offered, cx));
        }
    }
}
