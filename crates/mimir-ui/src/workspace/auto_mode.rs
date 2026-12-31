//! Auto mode of the panes as the window shows it (docs/SPEC.md, "Automodus
//! eines Panes"): every command an AI client sends there with
//! `run_command` runs without a question, all but the hard list.
//!
//! It lives in the core's gate, in memory, for this run, and the user has
//! one switch for it in every pane that is not isolated (`open_mode`). There
//! is no question and no key for a single pane. Off everywhere happens at
//! once, whatever the vault says ([`WorkspaceEvent::AutoModeAllOff`]:
//! Ctrl+Shift+Alt+T, the menu, the page "AI"). What the gate says afterwards
//! comes back in the state of AI access ([`AiState::auto_mode`]), and only
//! that is shown: a mark in the header that never gives way, in the sidebar
//! and on the overview, and a line at the bottom of the window when it
//! changes, with the reason where it was not this key ([`AiState::auto_ended`]).
//!
//! Of the panes an AI client opened the gate says which take auto mode over
//! from the pane they come from ([`AiState::auto_inherit`]; the window only
//! says "now", the gate decides and logs it).

use gpui::Context;
use mimir_core::access::{AutoEnd, PaneSite};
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
        if self.lift_asks_to_open() {
            self.drop_lift(cx);
        }
        cx.emit(WorkspaceEvent::AutoModeAllOff);
    }

    /// What changed about auto mode between the state the window had and
    /// the one the gate says now: the line at the bottom of the window says
    /// it for the panes that are still there. Then the panes clients opened:
    /// those the gate lets take auto mode over are told to it once. About no
    /// pane the user is asked (`docs/SPEC.md`, "Keine eigene Frage je Pane
    /// mehr"). `true` if a mark changed.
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
