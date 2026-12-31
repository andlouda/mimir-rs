//! Auto mode of a pane, switched by the user (docs/SPEC.md, "Automodus
//! eines Panes"): every command an AI client sends there with
//! `run_command` runs without a question, all but the hard list.
//!
//! The switch lives in the core's gate, in memory, for this run. The
//! window only asks for it, as the user, with
//! [`WorkspaceEvent::AutoMode`]: with Ctrl+Shift+T for the active pane and
//! from the menu of a pane. Switching it on never happens at one key press
//! or click: the bar of `confirm_lift` asks first and says what it allows.
//! Switching it off happens at once, whatever the vault says, and so does
//! switching it off everywhere ([`WorkspaceEvent::AutoModeAllOff`]:
//! Ctrl+Shift+Alt+T, the menu, the page "AI"). What the gate says afterwards
//! comes back in the state of AI access ([`AiState::auto_mode`]), and only
//! that is shown: a mark in the header that never gives way, in the sidebar
//! and on the overview, and a line at the bottom of the window when it
//! changes, with the reason where it was not this key ([`AiState::auto_ended`]).
//!
//! The window does not ask where the gate would refuse anyway (an isolated
//! pane, a vault that is there and not open, a pane on an SSH host while
//! the developer mode with its switch SSH is off) and says why instead.
//! The gate checks all of it itself all the same.
//!
//! A pane an AI client opened: the gate says which of them take auto mode
//! over from the pane they come from ([`AiState::auto_inherit`]; the window
//! only says "now", the gate decides and logs it), about which the user is
//! asked once ([`AiState::auto_offer`]), and for which no yes could come to
//! anything ([`AiState::auto_barred`]: a line says why, and no bar comes).

use gpui::Context;
use mimir_core::access::{AutoEnd, PaneSite, Widening};
use mimir_core::seal::SealState;
use mimir_proto::{PaneId, Request, Response, VaultAutoLock, VaultLocking};
use rust_i18n::t;

use super::{EndAllAutoMode, ToggleAutoMode, Workspace, WorkspaceEvent};
use crate::ai_page::AiState;
use crate::tags::Tag;

/// So many panes are said with a sentence each; more in one.
const SAID_EACH: usize = 2;

/// When the vault locks by itself, and that auto mode ends with it; `None`
/// where nobody said yet how it does, and without a vault: the core tells its
/// rule for one also where there is none.
pub(crate) fn vault_lock_words(
    locks: Option<VaultAutoLock>,
    seals: Option<SealState>,
) -> Option<String> {
    let has_none = matches!(
        seals,
        None | Some(SealState::NoVault | SealState::AfterVault | SealState::Gone)
    );
    if has_none {
        return None;
    }
    let said = match locks?.minutes() {
        Some(minutes) => t!("lift.auto_vault_minutes", minutes = minutes),
        None => t!("lift.auto_vault_screen"),
    };
    Some(said.into_owned())
}

impl Workspace {
    /// Whether the pane is in auto mode, as the gate said last.
    pub fn in_auto_mode(&self, pane: PaneId) -> bool {
        self.ai_state.auto_mode.contains(&pane.0)
    }

    /// The mark of a pane in auto mode; `None` for any other. While the
    /// standing approvals rest everything asks there too, and it says so.
    pub(super) fn auto_mode_tag(&self, pane: PaneId) -> Option<Tag> {
        let rests = self.ai_state.auto_rests;
        self.in_auto_mode(pane)
            .then(|| crate::tags::auto_mode_tag(rests))
    }

    /// The one mark of what AI commands may do in a pane without a question:
    /// auto mode says more than the switch for simple commands.
    pub(super) fn unasked_tag(&self, pane: PaneId) -> Option<Tag> {
        self.auto_mode_tag(pane)
            .or_else(|| self.simple_commands_tag(pane))
    }

    /// What the bar says before auto mode goes on: that a client opened the
    /// pane, where one did; what it lets through and what it keeps; and when
    /// the vault locks by itself, for auto mode of every pane ends with that
    /// (finding M4 of the second review). Fixed words, a pane number and a
    /// number of minutes: nothing a client wrote.
    pub(super) fn auto_lift_words(&self, pane: PaneId) -> String {
        let by_a_client = self
            .auto_settled
            .contains(&pane.0)
            .then(|| t!("lift.auto_opened_by_client", pane = pane.0).into_owned());
        let what = if self.is_local_pane(pane) {
            t!("lift.auto_local", pane = pane.0)
        } else {
            t!("lift.auto_host", pane = pane.0)
        };
        let said = [
            by_a_client,
            Some(what.into_owned()),
            vault_lock_words(self.vault_auto_lock, self.ai_state.seals),
        ];
        said.into_iter().flatten().collect::<Vec<_>>().join(" ")
    }

    /// The core said how the vault locks itself: the bar and the page "AI"
    /// say it before the user relies on auto mode.
    pub(super) fn vault_locks_by_itself(&mut self, locking: &VaultLocking, cx: &mut Context<Self>) {
        // The time that holds, where it is not the one that was chosen.
        let holds = locking
            .held_instead
            .as_ref()
            .map_or(locking.auto_lock, |held| held.auto_lock);
        if self.vault_auto_lock == Some(holds) {
            return;
        }
        self.vault_auto_lock = Some(holds);
        if let Some((page, _)) = &self.ai {
            page.update(cx, |page, cx| page.set_vault_locks(Some(holds), cx));
        }
        cx.notify();
    }

    /// The vault has just been opened, or there is one and nobody asked yet:
    /// the core is asked how it locks itself, before the user can switch auto
    /// mode on.
    fn ask_how_the_vault_locks(&mut self, before: &AiState, now: &AiState, cx: &mut Context<Self>) {
        let is_open = |state: &AiState| matches!(state.seals, Some(SealState::Open { .. }));
        if !is_open(now) || is_open(before) {
            return;
        }
        let asked = self.client.send(Request::VaultLocking {});
        cx.spawn(async move |this, cx| {
            if let Response::VaultLocking { locking } = asked.await {
                let _ = this.update(cx, |this, cx| this.vault_locks_by_itself(&locking, cx));
            }
        })
        .detach();
    }

    pub(super) fn site_of(&self, pane: PaneId) -> PaneSite {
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
            // A no: at once, without a question and before anything that
            // could stand in its way is looked at.
            cx.emit(WorkspaceEvent::AutoMode {
                pane,
                on: false,
                site,
            });
            return;
        }
        if let Some(why) = self.no_auto_mode_for(pane) {
            self.note = Some(why);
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

    /// Why the gate would not put this pane into auto mode now, in words;
    /// `None` where nothing the window knows stands in the way.
    fn no_auto_mode_for(&self, pane: PaneId) -> Option<String> {
        if self.isolated.contains(&pane) {
            return Some(t!("notice.auto_isolated", pane = pane.0).into_owned());
        }
        let waits = self
            .ai_state
            .seals
            .is_some_and(mimir_core::seal::SealState::waits_for_vault);
        if waits {
            return Some(t!("notice.auto_needs_vault", pane = pane.0).into_owned());
        }
        // The user's one switch names the panes on SSH hosts itself.
        let is_barred = self.site_of(pane) == PaneSite::Ssh
            && !self.ai_state.developer.ssh_free()
            && !self.ai_state.open;
        is_barred.then(|| t!("notice.auto_needs_developer", pane = pane.0).into_owned())
    }

    /// Ctrl+Shift+T: the user's one switch, "AI may work", for every pane
    /// that is not isolated (`open_mode`). There is no auto mode of a single
    /// pane to choose any more (the owner's word of 31 December 2026); the
    /// key keeps its place and its name.
    pub(super) fn toggle_auto_mode(
        &mut self,
        _: &ToggleAutoMode,
        _: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) {
        self.toggle_open_mode(cx);
    }

    /// Ctrl+Shift+Alt+T: every pane, at once and without a question.
    pub(super) fn end_all_auto_mode(
        &mut self,
        _: &EndAllAutoMode,
        _: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) {
        self.auto_mode_all_off(cx);
    }

    /// The same from the menu of a pane and from the page "AI". The gate is
    /// told whatever the window knows: a no is never held back.
    pub(super) fn auto_mode_all_off(&mut self, cx: &mut Context<Self>) {
        if self.ai_state.auto_mode.is_empty() {
            self.note = Some(t!("notice.auto_none").into_owned());
            cx.notify();
        }
        // A bar that asks to switch it on goes with it.
        let asks_for_it = matches!(self.lift_asked(), Some(Widening::AutoMode { .. }))
            || self.lift_asks_to_open();
        if asks_for_it {
            self.drop_lift(cx);
        }
        cx.emit(WorkspaceEvent::AutoModeAllOff);
    }

    /// The user said yes to the bar about auto mode of a pane.
    pub(super) fn auto_mode_confirmed(&mut self, pane: PaneId, cx: &mut Context<Self>) {
        if !self.in_auto_mode(pane) {
            self.toggle_auto_mode_of(pane, cx);
        }
    }

    /// What changed about auto mode between the state the window had and
    /// the one the gate says now: the line at the bottom of the window says
    /// it for the panes that are still there. Then the panes clients opened:
    /// those the gate lets take auto mode over are told to it once, and
    /// about each of the others the user is asked once, or told once why
    /// not. `true` if a mark changed.
    pub(super) fn auto_mode_changed(
        &mut self,
        before: &AiState,
        now: &AiState,
        cx: &mut Context<Self>,
    ) -> bool {
        self.ask_how_the_vault_locks(before, now, cx);
        let changed = before.auto_mode != now.auto_mode || before.auto_rests != now.auto_rests;
        if let Some(said) = self.auto_mode_words(before, now) {
            self.note = Some(said);
        }
        for pane in &now.auto_inherit {
            if self.auto_settled.insert(*pane) {
                cx.emit(WorkspaceEvent::AutoInherit {
                    pane: PaneId(*pane),
                });
            }
        }
        for pane in &now.auto_barred {
            if self.panes.contains_key(&PaneId(*pane)) && self.auto_settled.insert(*pane) {
                cx.emit(WorkspaceEvent::AutoOfferSettled {
                    pane: PaneId(*pane),
                });
                self.note = Some(t!("notice.auto_opened_barred", pane = *pane).into_owned());
                cx.notify();
            }
        }
        // One question at a time: the next pane is asked about when this
        // state comes again.
        // While the user's one switch is on, a pane on this machine needs no
        // question of its own: it is told to the gate like every other
        // (`open_mode`). One on an SSH host that a client opened is still
        // asked about once.
        let offered = now.auto_offer.iter().copied().find(|pane| {
            let is_open_anyway = now.open && self.is_local_pane(PaneId(*pane));
            !is_open_anyway && !self.auto_settled.contains(pane)
        });
        let is_free = self.lifting.is_none() && self.preset_asked.is_none();
        if let Some(pane) = offered.filter(|_| is_free) {
            if self.panes.contains_key(&PaneId(pane)) {
                self.auto_settled.insert(pane);
                cx.emit(WorkspaceEvent::AutoOfferSettled { pane: PaneId(pane) });
                // Never a bar whose yes could only come to nothing.
                match self.no_auto_mode_for(PaneId(pane)) {
                    Some(why) => {
                        self.note = Some(why);
                        cx.notify();
                    }
                    None => self.ask_to_lift(Widening::AutoMode { pane }, None, cx),
                }
            }
        }
        changed
    }

    /// The line for what went on or off, with why it ended where it was not
    /// the user's own key.
    fn auto_mode_words(&self, before: &AiState, now: &AiState) -> Option<String> {
        let is_there = |pane: &&u64| self.panes.contains_key(&PaneId(**pane));
        let on: Vec<u64> = now
            .auto_mode
            .difference(&before.auto_mode)
            .filter(is_there)
            .copied()
            .collect();
        let off: Vec<u64> = before
            .auto_mode
            .difference(&now.auto_mode)
            .filter(is_there)
            .copied()
            .collect();
        if off.len() > SAID_EACH {
            let panes: Vec<String> = off.iter().map(u64::to_string).collect();
            return Some(t!("notice.auto_off_many", panes = panes.join(", ")).into_owned());
        }
        let ended = off.into_iter().map(|pane| {
            match now.auto_ended.get(&pane) {
                Some(AutoEnd::Vault) => t!("notice.auto_off_vault", pane = pane),
                Some(AutoEnd::Ssh) => t!("notice.auto_off_ssh", pane = pane),
                Some(AutoEnd::Client) => t!("notice.auto_off_client", pane = pane),
                Some(AutoEnd::Origin(from)) => {
                    t!("notice.auto_off_origin", pane = pane, from = *from)
                }
                _ => t!("notice.auto_off", pane = pane),
            }
            .into_owned()
        });
        let begun = on
            .into_iter()
            .map(|pane| t!("notice.auto_on", pane = pane).into_owned());
        let said: Vec<String> = ended.chain(begun).collect();
        (!said.is_empty()).then(|| said.join(" "))
    }
}
