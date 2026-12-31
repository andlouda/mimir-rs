//! What a click that takes a right away does at once (`docs/SPEC.md`, "Was
//! der Nutzer am Zugang der KI ändert"; finding R6 of the seventh review,
//! built anew after the review of 24 December 2026).
//!
//! # The problem
//!
//! A change of the user's was begun on the window's thread, in memory, and
//! written down later by the thread that may wait for the audit log. With
//! the log held by a Mimir that was stopped, the end of the program cut that
//! thread off: the page had said "removed", the entry was still there, and
//! the next start gave the right again.
//!
//! # What is done about it
//!
//! Nothing new is kept. The store and the seals stay the only places that
//! say what holds, and the click changes them itself, before
//! [`Gate::begin`] returns and the page says anything:
//!
//! - **The entry** is deleted (a rule, a set, the switch of a pane), which
//!   leaves its deletion mark, or written with less in it (the developer
//!   mode, the sets of a pane, a set without one rule, a lower level). One
//!   write of the store; never the log.
//! - **Its seal**, where the vault is open: dropped before the entry is
//!   deleted, so that a copy of the file put back counts for nothing, or made
//!   anew over what was written. One write of the vault, as the window makes
//!   for the list of sessions.
//! - **While the vault is locked or gone** the entry is written all the same
//!   (finding D7: the user can always take away). That is safe because of
//!   how every reader reads: an entry that is missing gives nothing, and one
//!   that says something else than its seal gives nothing either (a rule
//!   allows nothing, the developer mode is off, no set is on in the pane) or
//!   the lower of the two (a level). The seal follows at the next opening:
//!   in this run by what the seals keep for it
//!   (`crate::seal::Seals::after_write`, `dropped`), in a later run by
//!   [`Gate::settle_seals`].
//!
//! # Why this cannot give anything
//!
//! - A deletion gives nothing.
//! - What is written with less in it is made in memory from what the entry
//!   held, and gets a seal only by the rule of the window's writes: if what
//!   it held before carried its seal, or if what is written grants nothing.
//!   A planted entry, lowered by a click, stays without a seal (finding C1).
//! - Where what the entry held cannot be trusted and less of it would still
//!   grant (the switches of the developer mode), the least there is is
//!   written instead ([`DeveloperMode::LEAST`]; finding D8).
//!
//! # What gives waits, and loses against a later "no"
//!
//! A change that gives a right is written by [`Gate::finish`], after its
//! entry in the log. If the user took something away after it was begun, it
//! is not written at all ([`Gate::gives`]): the later word stands, whatever
//! the order the two reach the disk in (finding C2). That is coarse on
//! purpose. It only shows while the log keeps the finishing thread waiting,
//! and then a right that is not given is the better mistake.
//!
//! # The limit
//!
//! While the vault is locked nothing can be written that a process with
//! access to Mimir's directory could not undo: it can put the file back as
//! it was, and the seal that still stands fits it. That holds until the
//! vault is next opened and the seal goes. With the vault open there is no
//! such moment. `docs/SPEC.md` and the page "AI" say so.

use std::sync::{Arc, MutexGuard, PoisonError};

use mimir_proto::control::Level;
use serde::Serialize;
use serde_json::Value;

use super::{
    gives_when_discarded, read_developer, stored_developer, stored_switches, Begun, DeveloperMode,
    Gate, State, Unconfirmed, UserChange, VoidReason, DEVELOPER_KIND, RULE_KIND, SWITCH_KIND,
};
use crate::audit::is_profile_id;
use crate::limits::register::Moment;
use crate::seal::{HowKept, Reading};
use crate::sets::SET_KIND;
use crate::store::Store;

/// What the click of a change did and found, for the thread that finishes
/// it: that one writes the log, and what this run remembers.
#[derive(Debug, Default)]
pub(super) struct Click {
    /// How many entries it deleted.
    pub(super) removed: usize,
    /// It wrote an entry with less in it.
    pub(super) lowered: bool,
    /// It wrote the choice of sets of the pane.
    pub(super) chose: bool,
    /// Something could not be written or deleted: what was taken holds for
    /// this run as far as the gate remembers it, and the page shows what
    /// the store still says.
    pub(super) failed: bool,
    /// With the vault open, the seal of an entry that was deleted is still
    /// there: the vault did not take the write. Then the change does not
    /// say "removed", although the entry is gone (a seal left behind would
    /// make a copy of the file put back count again; finding L3 of the
    /// third review), and the page "AI" says that a seal is left
    /// ([`Gate::seals_left`]).
    pub(super) seal_left: bool,
    /// The sets that were on in the pane and are off now, for the log.
    pub(super) sets_off: Vec<String>,
    /// The level the pane or the client had, as it was written, before a
    /// change of it.
    pub(super) level_before: Option<Level>,
    /// The level the user saw when they were asked whether to raise it
    /// ([`Gate::begin_ticketed`]): only from there it is raised.
    pub(super) asked_from: Option<Level>,
    /// The switches of the developer mode as the page showed them before a
    /// change of them ([`Gate::developer_switches`]).
    pub(super) developer_before: Option<DeveloperMode>,
    /// How long it holds that the hook of this machine asks again.
    pub(super) hook_kept: Option<HowKept>,
    /// The rights waited for the vault at the click ([`Gate::
    /// rights_wait_for_vault`]): then what was read there is nobody's word,
    /// and the change only takes, also if the vault opens before it is
    /// finished.
    pub(super) waited: bool,
}

/// The moment the user chose something that gives: how many takings had been
/// begun by then. Every function that gives takes one, made with
/// [`Gate::clicked`] on the window's thread before the work is handed to
/// another; a job that made its own when its turn came would count a later
/// "no" as already seen and write over it (finding M1 of the review of 25
/// December 2026).
#[derive(Debug, Clone, Copy)]
#[must_use = "it belongs to the change the user has just chosen"]
pub struct Clicked {
    pub(super) seen: Seen,
}

/// What the user had taken away by some moment: how often in this window,
/// and what this window knew of the others (`crate::limits::register`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Seen {
    pub(super) takes: u64,
    pub(super) elsewhere: Moment,
    /// The same of what other windows took from the clients of the control
    /// interface, which they keep in a file of its own while their vault is
    /// locked (`crate::seal::beside::clients`).
    pub(super) clients: u64,
    /// How often another window said no at all, also to what no register and
    /// no list keeps (`crate::seal::beside::later_no`).
    pub(super) nos: u64,
}

impl Seen {
    /// Whether another window took something away between the two.
    pub(super) fn differs_elsewhere(&self, other: &Self) -> bool {
        let of_others = |seen: &Self| (seen.elsewhere, seen.clients, seen.nos);
        of_others(self) != of_others(other)
    }
}

impl State {
    /// What was taken away until now.
    pub(super) fn seen(&self) -> Seen {
        Seen {
            takes: self.takes,
            elsewhere: self.seals.limits_moment(),
            clients: self.clients_heard,
            nos: self.nos_heard,
        }
    }
}

impl Gate {
    /// The user has just chosen something that gives. Never waits: for the
    /// window's own thread, before anything is queued.
    pub fn clicked(&self) -> Clicked {
        Clicked {
            seen: self.takes_seen(),
        }
    }

    /// The user has just taken away an entry the page "AI" lists. Where that
    /// takes a right it is a taking from now on, so a yes that still waits for
    /// its turn is not written any more, whichever of the two the page sent
    /// first (finding M1.3 of the review of the fixes of 25 December 2026).
    /// Handed to [`Gate::discard`]. For the window's own thread.
    pub fn clicked_away(&self, shown: &Unconfirmed) -> Clicked {
        if gives_when_discarded(shown.kind) {
            return self.clicked();
        }
        self.say_no();
        let seen = self.state().seen();
        Clicked { seen }
    }

    /// The user took something away that is no change of the gate's: they
    /// disconnected the clients, or left a bar with "leave it as it is"
    /// ([`Gate::withdraw_widening`]). Whatever they said yes to before and
    /// that still waits is void (`docs/SPEC.md`, "Was du nach dem Ja
    /// wegnimmst, gilt"). Never waits.
    pub fn taken_away(&self) {
        self.say_no();
    }

    /// The turn at what the store keeps of rights, see the field `kept`.
    pub(super) fn kept_turn(&self) -> MutexGuard<'_, ()> {
        self.kept.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// How many takings were begun so far, for [`Gate::clicked`] alone: what
    /// it says is handed to [`Gate::gives`] with the write.
    fn takes_seen(&self) -> Seen {
        self.seals().limits_look_first();
        self.hear_of_others();
        self.state().seen()
    }

    /// What a change takes away, done on the disk: called by
    /// [`Gate::begin`] for every change, with the turn at the disk, in the turn
    /// of all windows if it could be had ([`Gate::all_windows`]) and after the
    /// gate itself and the other windows know of the change. Notes as well what
    /// the change is compared with later.
    pub(super) fn take_at_click(&self, change: &UserChange) -> Click {
        let mut click = Click::default();
        match change {
            UserChange::PaneLevel { pane, .. } => {
                click.level_before = Some(self.level_as_written(*pane));
            }
            UserChange::ClientLevel { client, .. } => {
                click.level_before = self.client_to_change(client).map(|now| now.highest);
            }
            UserChange::Developer(_) => {
                click.waited = self.rights_wait_for_vault();
                click.developer_before = Some(self.developer_switches());
            }
            _ => {}
        }
        if !change.takes() {
            return click;
        }
        let Some(store) = self.store() else {
            return click;
        };
        match change {
            UserChange::RuleRemoved(id) => self.drop_and_delete(&store, RULE_KIND, id, &mut click),
            UserChange::SetRemoved(id) => {
                // The id of the set that comes with Mimir is none of an
                // entry.
                if is_profile_id(id) {
                    self.drop_and_delete(&store, SET_KIND, id, &mut click);
                } else {
                    click.failed = true;
                }
            }
            UserChange::SetRuleRemoved { set, rule } => {
                self.lower_set(&store, set, rule, &mut click);
            }
            UserChange::SimpleCommands { pane, .. } => {
                self.take_switches_of(&store, *pane, &mut click);
            }
            UserChange::Isolated { pane, .. } => {
                self.take_switches_of(&store, *pane, &mut click);
                self.lower_pane_sets(&store, *pane, None, &mut click);
            }
            UserChange::Developer(mode) => self.lower_developer(&store, *mode, &mut click),
            UserChange::PaneLevel { pane, highest } => {
                self.lower_level(&store, *pane, *highest, &mut click);
            }
            UserChange::PaneSet { pane, set, .. } => {
                self.lower_pane_sets(&store, *pane, Some(set.as_str()), &mut click);
            }
            UserChange::BarRuleAdded { list, rule } => {
                self.lengthen_bar(&store, list, rule, &mut click);
            }
            UserChange::LocalHookAsks => self.end_local_mode(&store, &mut click),
            UserChange::ClientRemoved(client) => {
                if is_profile_id(client) {
                    self.drop_client(&store, client, &mut click);
                } else {
                    click.failed = true;
                }
            }
            // Raising it is the finishing thread's.
            UserChange::ClientLevel { client, highest } => {
                self.lower_client(&store, client, *highest, &mut click);
            }
            // `begin` made one of the mode of a switch.
            // Auto mode has no entry: it ends in memory, when the change
            // is marked.
            UserChange::AutoMode { .. }
            | UserChange::AutoModeAllOff
            | UserChange::Talking { .. }
            | UserChange::DeveloperSwitch(..)
            | UserChange::ClientUnpinned(_)
            | UserChange::PanePlace { .. }
            | UserChange::PaneForgotten(_) => {}
        }
        self.restrict_as_before();
        click
    }

    /// Takes an entry away for good: its seal first, now or at the next
    /// opening of the vault in this run, then the entry, whatever came of
    /// the seal. A seal that stays behind is no reason to leave the right
    /// standing: without its entry it gives nothing, and it goes as soon as
    /// the vault lets it ([`Gate::settle_seals`]).
    pub(super) fn drop_and_delete(
        &self,
        store: &Store,
        kind: &'static str,
        id: &str,
        click: &mut Click,
    ) {
        let seals = self.seals();
        seals.dropped(kind, id);
        if let Reading::Open(opened) = seals.reading() {
            click.seal_left |= opened.has_seal(kind, id);
        }
        match store.delete(kind, id) {
            Ok(true) => click.removed += 1,
            Ok(false) => {}
            Err(_) => click.failed = true,
        }
    }

    /// Writes an entry with less in it than it had (`before`; `None` for an
    /// entry that is new), and has its seal made by the one rule of the
    /// window's writes (`crate::seal::Seals::after_write`), as the user's
    /// own change: sealed if what it held before carried its seal, or if
    /// what is written grants nothing (`grants`); with the vault locked the
    /// same is decided at its next opening in this run. `true` if it was
    /// written.
    ///
    /// `after` is made by the caller in memory from `before`, and never
    /// holds more: that, and the rule above, is all that keeps a click from
    /// sealing what nobody sealed (finding C1 of the review of 24 December
    /// 2026).
    #[allow(clippy::too_many_arguments)]
    pub(super) fn lower_entry<T: Serialize>(
        &self,
        store: &Arc<Store>,
        kind: &str,
        id: &str,
        before: Option<&Value>,
        after: &T,
        grants: bool,
        click: &mut Click,
    ) -> bool {
        let Ok(content) = serde_json::to_value(after) else {
            click.failed = true;
            return false;
        };
        if store.put(kind, id, &content).is_err() {
            click.failed = true;
            return false;
        }
        click.lowered = true;
        self.seals()
            .after_write(store, kind, id, before, Some(&content), grants, true);
        true
    }

    /// The click that has simple commands asked again in a pane, or
    /// isolates it: the switch kept for the session of that name goes, of
    /// whichever session of the name. One that could not be deleted is
    /// ended for this run by the thread that finishes the change
    /// ([`Gate::take_switch`]).
    fn take_switches_of(&self, store: &Store, pane: u64, click: &mut Click) {
        let Some(session) = self.state().sessions.get(&pane).cloned() else {
            return;
        };
        for (kept, read) in stored_switches(store, &Reading::Unsealed) {
            if kept.names(session.profile.as_deref(), &session.session) {
                self.drop_and_delete(store, SWITCH_KIND, read.id(), click);
            }
        }
    }

    /// The click that switches the developer mode or its switch SSH off, or
    /// has the mode go off after every start (a taking like the others: it
    /// is what the next start reads; finding E2 of the third review of 24
    /// December 2026): the stored entry says no more than `mode` afterwards.
    ///
    /// What it is made from: the switches of the entry if it counts under
    /// the seals right now, and they are the user's word then; else
    /// [`DeveloperMode::LEAST`], for the switches of an entry without its
    /// seal are nobody's, and while the vault is locked nobody can tell.
    /// Taking the mode away then takes its switches with it; the user
    /// chooses them anew when switching it on, and each is in the log.
    ///
    /// One entry says what the mode is. Any other entry of the kind goes:
    /// it must not be what a reader finds once this one says less.
    fn lower_developer(&self, store: &Arc<Store>, mode: DeveloperMode, click: &mut Click) {
        let reading = self.seals().reading();
        let Some((read, left)) = read_developer(store, &reading) else {
            return;
        };
        if let Ok(all) = Reading::Unsealed.entries(store, DEVELOPER_KIND) {
            for other in all.iter().filter(|other| other.id() != read.id()) {
                self.drop_and_delete(store, DEVELOPER_KIND, other.id(), click);
            }
        }
        let base = if read.counts() {
            left
        } else {
            DeveloperMode::LEAST
        };
        let after = base.at_most(mode);
        if after != left {
            let before = Some(read.shown_only());
            let _ = self.lower_entry(
                store,
                DEVELOPER_KIND,
                read.id(),
                before,
                &after,
                after.on,
                click,
            );
        }
    }

    /// The click that gives a pane a level below the highest: the store
    /// holds no more than that for its session afterwards. Where the level
    /// raises what the pane had, the entry is a cap that changes nothing
    /// yet; raising is the finishing thread's ([`Gate::finish_pane_level`]).
    fn lower_level(&self, store: &Arc<Store>, pane: u64, highest: Level, click: &mut Click) {
        let Some(place) = self.state().places.get(&pane).cloned() else {
            return;
        };
        if self.level_at_most(store, &place, highest) {
            click.lowered = true;
        } else {
            click.failed = true;
        }
    }

    /// What is left of a change of the developer mode after its click: the
    /// log, what this run remembers, and the write itself where it gives
    /// something. Compared with the switches as the page showed them at the
    /// click ([`Click`]), never with what a file says without its seal.
    ///
    /// While the seals cannot be made only what takes is done: a switch
    /// that was to go on stays off, and the answer is `false`. The same for
    /// a change begun while they could not be made: `before` is what a file
    /// said then, and nothing may be given over it. What holds then, and
    /// what the log says, is what the click left on the disk.
    pub(super) fn finish_developer(&self, mode: DeveloperMode, begun: &Begun) -> bool {
        let before = begun.click.developer_before.unwrap_or_default();
        let waits = begun.click.waited || self.rights_wait_for_vault();
        let store = self.store();
        let target = if waits {
            let left = store
                .as_ref()
                .and_then(|store| stored_developer(store))
                .map_or(mode, |(_, left)| left);
            before.at_most(mode).at_most(left)
        } else {
            mode
        };
        // What gives counts once it is logged and written, or logged alone
        // where nothing can be kept.
        self.state().developer = before.at_most(target);
        // Panes on an SSH host ask again, and stay so when the mode comes
        // back: the user switches them on once more. Also where it comes
        // on: no switch from before it counts then.
        if !(before.ssh_free() && target.ssh_free()) {
            self.end_ssh_switches();
        }
        let switches = [
            (
                before.on,
                target.on,
                "developer_mode_on",
                "developer_mode_off",
            ),
            (
                before.ssh,
                target.ssh,
                "developer_ssh_on",
                "developer_ssh_off",
            ),
            (
                before.off_at_start,
                target.off_at_start,
                "developer_off_at_start_on",
                "developer_off_at_start_off",
            ),
        ];
        let mut logged = true;
        for (was, is, on, off) in switches {
            if was != is {
                logged &= self.note_user(if is { on } else { off });
            }
        }
        if waits {
            // What takes is on the disk since the click; what gives waits
            // for the vault.
            let is_done = before.at_most(mode) == mode;
            if !is_done && !self.yes_waits_for_vault() {
                // It was locked at the click and is open by now.
                self.yes_is_void(VoidReason::VaultLocked);
            }
            return is_done;
        }
        let gives = target.gives_beyond(before);
        let goes_on = || self.state().developer = target;
        let Some(store) = store else {
            // For this run only: no more than one that is kept.
            if gives && !(logged && self.gives(begun.seen, |_| goes_on()).is_some()) {
                return self.developer_not_given(before, target);
            }
            return false;
        };
        // The click wrote it all, with its seal, or it stood there.
        let holds = matches!(
            read_developer(&store, &self.seals().reading()),
            Some((read, stored)) if stored == target && read.counts()
        );
        // No right without its entry in the log.
        if gives && !logged {
            return self.developer_not_given(before, target);
        }
        if holds {
            if gives && self.gives(begun.seen, |_| goes_on()).is_none() {
                return self.developer_not_given(before, target);
            }
            return logged;
        }
        let known = stored_developer(&store).map(|(id, _)| id);
        let Some(id) = known.or_else(|| self.stored(Store::new_id())) else {
            return self.developer_not_given(before, target);
        };
        // Not if the user took something away since this was begun.
        // The user switched it in the window: sealed now where there is a
        // vault (it is open: a locked one was told above). This run has it on
        // only once it has its seal; without one it is off, and the log says so.
        let written = self.gives(begun.seen, |yes| {
            let counts = self.put_yes(yes, &store, DEVELOPER_KIND, &id, &target);
            if counts {
                goes_on();
            }
            counts
        });
        if written == Some(true) {
            return logged;
        }
        self.developer_not_given(before, target)
    }

    /// A change of the developer mode was not written after all: this run
    /// remembers no more than held before it, and the log says of every
    /// switch it said was on that it is off. Always `false`.
    fn developer_not_given(&self, before: DeveloperMode, target: DeveloperMode) -> bool {
        self.state().developer = before.at_most(target);
        if target.on && !before.on {
            self.or_missing(self.note_user("developer_mode_off"));
        }
        if target.ssh && !before.ssh {
            self.or_missing(self.note_user("developer_ssh_off"));
        }
        if before.off_at_start && !target.off_at_start {
            self.or_missing(self.note_user("developer_off_at_start_on"));
        }
        false
    }
}
