//! The user's one switch, "AI may work" (docs/SPEC.md, "Zwei Arten von
//! Panes: offen und geschlossen"; the owner's word of 31 December 2026: two
//! kinds of panes and one switch).
//!
//! A pane is closed (isolated: no AI client reaches it) or open. While the
//! switch is on, every open pane is in auto mode, those that are there and
//! those that come: commands of AI clients run without a question, all but
//! the hard list, and text and Enter go to an agent that is proven to read
//! the terminal.
//!
//! The switch lives in the core's gate, in memory, for this run. The window
//! only asks for it, as the user ([`WorkspaceEvent::OpenMode`]): with
//! Ctrl+Shift+T, from the menu of a pane and from the head of the page
//! "AI". Switching it on never happens at one key press or click: the bar
//! of `confirm_lift` asks first, with one yes for the switch and for access
//! and every level that is off, each on a line of its own. Switching it off
//! happens at once, whatever the vault says; so does "all off"
//! (Ctrl+Shift+Alt+T), which ends it too.
//!
//! While it is on the window tells the gate of every pane that is there and
//! not isolated ([`WorkspaceEvent::OpenTakes`]); the gate decides whether it
//! becomes an open one and logs it. Each pane is told once, and again when
//! its isolation ended. What the gate says comes back in the state of AI
//! access ([`AiState::open`], [`AiState::auto_mode`]), and only that is
//! shown.
//!
//! The window does not ask where the gate would refuse anyway (a vault that
//! is there and not open, a level that cannot be switched on right now) and
//! says why instead. The gate checks all of it itself all the same.

use gpui::Context;
use mimir_core::access::Widening;
use mimir_core::seal::SealState;
use mimir_proto::control::Level;
use mimir_proto::PaneId;
use rust_i18n::t;

use super::{Workspace, WorkspaceEvent};
use crate::ai_page::{AiPageEvent, AiState};

impl Workspace {
    /// Whether the user's one switch is on, as the gate said last.
    pub fn ai_may_work(&self) -> bool {
        self.ai_state.open
    }

    /// Asks the gate to switch the other way round from what it said last.
    /// Where the gate would refuse, the window says why and asks nothing.
    pub(super) fn toggle_open_mode(&mut self, cx: &mut Context<Self>) {
        if self.ai_state.open {
            // A no: at once, without a question and before anything that
            // could stand in its way is looked at. A bar that asks to
            // switch it on goes with it.
            if self.lift_asks_to_open() {
                self.drop_lift(cx);
            }
            cx.emit(WorkspaceEvent::OpenMode { on: false });
            return;
        }
        if let Some(why) = self.no_open_mode() {
            self.note = Some(why);
            cx.notify();
            return;
        }
        // Asked about are access and the levels that are off as the window
        // knows the state, lowest first, and the switch last.
        let mut list = Vec::new();
        if !self.ai_state.enabled {
            list.push(Widening::AccessOn);
        }
        let off = Level::ALL
            .into_iter()
            .filter(|level| !self.ai_state.levels.allows(*level));
        list.extend(off.map(Widening::LevelOn));
        list.push(Widening::Open);
        self.ask_to_let_work(list, cx);
    }

    /// Why the gate would not switch it on now, in words; `None` where
    /// nothing the window knows stands in the way.
    fn no_open_mode(&self) -> Option<String> {
        if self.ai_state.unavailable.is_some() {
            return Some(t!("notice.open_unavailable").into_owned());
        }
        let waits = self.ai_state.seals.is_some_and(SealState::waits_for_vault);
        if waits {
            return Some(t!("notice.open_needs_vault").into_owned());
        }
        // A level that cannot be switched on right now: the yes would come
        // to nothing for all of the list.
        let held = self.ai_state.levels_wait.and_then(|wait| {
            let off = Level::ALL
                .into_iter()
                .filter(|level| !self.ai_state.levels.allows(*level));
            let mut held = off.filter(|level| wait.levels.allows(*level));
            held.next().map(|level| (level, wait.why))
        });
        held.map(|(level, why)| crate::void_texts::level_waits(level, why))
    }

    /// The user said yes to the bar: what was asked beside the switch is
    /// passed on first, as its own switches pass it on, and the switch
    /// last. The gate takes each only with the ticket the user confirmed.
    pub(super) fn open_confirmed(&mut self, list: &[Widening], cx: &mut Context<Self>) {
        if list.contains(&Widening::AccessOn) {
            cx.emit(WorkspaceEvent::Ai(AiPageEvent::AccessToggled(true)));
        }
        let levels: Vec<Level> = list
            .iter()
            .filter_map(|what| match what {
                Widening::LevelOn(level) => Some(*level),
                _ => None,
            })
            .collect();
        if !levels.is_empty() {
            cx.emit(WorkspaceEvent::Ai(AiPageEvent::LevelsOn(levels)));
        }
        cx.emit(WorkspaceEvent::OpenMode { on: true });
    }

    /// What stands under the list of the bar: what still asks, what the
    /// hooks do, and when the vault ends it. Fixed words and a number of
    /// minutes: nothing a client wrote.
    pub(super) fn open_lift_then(&self) -> String {
        let said = [
            Some(t!("lift.open_then").into_owned()),
            super::auto_mode::vault_lock_words(self.vault_auto_lock, self.ai_state.seals),
        ];
        said.into_iter().flatten().collect::<Vec<_>>().join(" ")
    }

    /// What changed about the switch between the state the window had and
    /// the one the gate says now: the line at the bottom of the window says
    /// it. And while it is on, every pane that is there, not isolated and
    /// not in auto mode yet is told to the gate, once. `true` if the switch
    /// changed.
    pub(super) fn open_mode_changed(
        &mut self,
        before: &AiState,
        now: &AiState,
        cx: &mut Context<Self>,
    ) -> bool {
        let changed = before.open != now.open;
        if changed {
            let said = if now.open {
                t!("notice.open_on")
            } else {
                t!("notice.open_off")
            };
            self.note = Some(said.into_owned());
        }
        self.tell_open_panes(now.open, &now.auto_mode, cx);
        changed
    }

    /// With every round of the agents: a pane the user opened since the
    /// state of AI access was last said is told to the gate as well.
    pub(super) fn open_looks(&mut self, cx: &mut Context<Self>) {
        if !self.ai_state.open {
            return;
        }
        let auto = self.ai_state.auto_mode.clone();
        self.tell_open_panes(true, &auto, cx);
    }

    /// Tells the gate of every pane that is there, not isolated, not in auto
    /// mode (`auto`) and not told yet. Nothing while the switch is off.
    fn tell_open_panes(
        &mut self,
        open: bool,
        auto: &std::collections::BTreeSet<u64>,
        cx: &mut Context<Self>,
    ) {
        if !open {
            self.open_told.clear();
            return;
        }
        // A pane that was isolated is told again when that ended, and the
        // number of a pane that is gone is forgotten.
        let isolated: Vec<u64> = self.isolated.iter().map(|pane| pane.0).collect();
        let mut there: Vec<u64> = self.panes.keys().map(|pane| pane.0).collect();
        // In the order of their numbers, whatever order they are kept in.
        there.sort_unstable();
        self.open_told
            .retain(|pane| !isolated.contains(pane) && there.contains(pane));
        let waiting: Vec<PaneId> = there
            .iter()
            .copied()
            .filter(|pane| {
                !isolated.contains(pane) && !auto.contains(pane) && !self.open_told.contains(pane)
            })
            .map(PaneId)
            .collect();
        for pane in waiting {
            self.open_told.insert(pane.0);
            let site = self.site_of(pane);
            cx.emit(WorkspaceEvent::OpenTakes { pane, site });
        }
    }
}
