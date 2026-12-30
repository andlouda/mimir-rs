//! What the checking hook of this machine does, as the user chose it on the
//! page "Hooks" (`docs/SPEC.md`, "Nur sperren auf diesem Rechner";
//! [`crate::bar_sets::LocalMode`]).
//!
//! "Only bar" asks less, so it is a right like the others: switched on only
//! with the vault open where there is one, after its entry in the log, and
//! counting only with its seal. Whether it is chosen on the page "Hooks" or an
//! entry is confirmed on the page "AI", the list it names has to carry its
//! seal ([`super::named_list`]) and the log gets the same entry. Back to
//! asking is what the user can always do: at the click, the register first, then the
//! seal and the entry ([`Gate::local_hook_asks`]). Without an entry the hook asks, and
//! so it does where a register of what the user restricted does not allow the same
//! ([`crate::bar_sets::local_mode_holds`]; `docs/SPEC.md`, "Der prüfende Hook dieses
//! Rechners"): such an entry waits on the page "AI" like one without its seal.
//!
//! Only the window calls the functions that change anything here: there is
//! no tool for one, and there must never be one.

use super::at_click::Click;
use super::named_list::{ListInForce, NamedList};
use super::{Clicked, Gate, SealedKind, Unconfirmed, UserChange, Yes};
use crate::audit::AuditEntry;
use crate::bar_sets::{
    local_entries, local_mode_holds, named_in_log, read_bar, read_local, LocalMode, LOCAL_MODE_KIND,
};
use crate::limits::Take;
use crate::seal::{HowKept, Reading, Seals};
use crate::store::Store;

/// The words of the log for this choice (`crate::audit::BAR_ACTIONS`).
pub const LOCAL_ONLY_BAR: &str = "local_hook_only_bar";
pub const LOCAL_ASKS: &str = "local_hook_asks";

/// The mode of the checking hook of this machine, for the page "Hooks".
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LocalHookMode {
    /// What the entry says; `None`: the usual mode, asking at dangers.
    pub says: Option<LocalMode>,
    /// Whether it counts. Where it does not, the hook asks.
    pub counts: bool,
    /// The rules it bars by while it counts; else empty.
    pub bar: Vec<Vec<String>>,
}

/// The mode without its seal, or one a register does not allow, for the page
/// "AI".
pub(super) fn unconfirmed_local_mode(
    store: &Store,
    reading: &Reading,
    seals: &Seals,
) -> Option<Unconfirmed> {
    let local = read_local(store, reading)?;
    if local_mode_holds(seals, &local) {
        return None;
    }
    let read = local.read;
    // The list by its name, or by its id: only the one of Mimir has none.
    let list = NamedList::in_content(store, reading, read.shown_only());
    let name = list.as_ref().map(|(list, _)| list.name.clone());
    let waits = Unconfirmed::of(
        SealedKind::LocalHookMode,
        read.id().to_owned(),
        name.unwrap_or_default(),
        read.shown_only(),
    );
    Some(waits.naming(list))
}

impl Gate {
    /// What the checking hook of this machine does.
    pub fn local_hook_mode(&self) -> LocalHookMode {
        let Some(store) = self.store() else {
            return LocalHookMode::default();
        };
        let seals = self.seals();
        let Some(local) = read_local(&store, &seals.reading()) else {
            return LocalHookMode::default();
        };
        let counts = local_mode_holds(&seals, &local);
        let mode = local.mode;
        LocalHookMode {
            bar: if counts {
                read_bar(&store, &seals, mode.bar_set.as_deref())
            } else {
                Vec::new()
            },
            says: Some(mode),
            counts,
        }
    }

    /// Has the checking hook of this machine decide nothing but this bar
    /// list, or with `None` the one of Mimir. `false`, and nothing written,
    /// while the vault has to be opened first, for a list that does not
    /// carry its seal, and if the log does not take it.
    pub fn local_hook_only_bar(&self, clicked: Clicked, list: Option<&str>) -> bool {
        self.list_at_click(list)
            .is_some_and(|list| self.local_hook_only_bar_by(clicked, &list))
    }

    /// The same by a list as it stood at the click ([`Gate::list_at_click`]):
    /// if it says something else by now, nothing is done.
    pub fn local_hook_only_bar_by(&self, clicked: Clicked, in_force: &ListInForce) -> bool {
        if self.rights_wait_for_vault() {
            return false;
        }
        let Some(store) = self.store() else {
            return false;
        };
        let list = in_force.id();
        if !self.still_in_force(&store, in_force) || !self.note_local_only_bar(list) {
            return false;
        }
        let mode = LocalMode::only_bar(list);
        let write = |yes: Yes<'_>| {
            if !self.still_in_force(&store, in_force) {
                return false;
            }
            let Ok(id) = Store::new_id() else {
                return false;
            };
            // One entry says it: any other goes once this one counts, so a yes
            // that comes to nothing, or breaks off, leaves the one of before.
            // The register comes last: until then it allows what it allowed.
            let others = self.local_mode_entries(&store);
            if !self.put_yes(yes, &store, LOCAL_MODE_KIND, &id, &mode) {
                return false;
            }
            // The yes is written: these go whatever comes now. A "no" to it
            // deletes every entry of the kind itself.
            let is_alone = self.end_local_modes(&store, &others);
            if is_alone && self.lift_hook_or_unseal(&id, list, yes) {
                return true;
            }
            // Nothing of a yes that is none stays.
            let _ = store.delete(LOCAL_MODE_KIND, &id);
            let _ = self.seals().take_back(LOCAL_MODE_KIND, &id);
            false
        };
        let done = self.gives(clicked.seen, write) == Some(true);
        if !done {
            self.note_only_bar_not_given();
        }
        done
    }

    /// The last step of a yes to "only bar", once its entry `id` has its seal:
    /// the register allows it. If that cannot be, the seal goes again, and the
    /// register holds back whatever of it was lifted.
    pub(super) fn lift_hook_or_unseal(&self, id: &str, list: Option<&str>, yes: Yes<'_>) -> bool {
        if self.lift_hook(list, yes) {
            return true;
        }
        let _ = self.restrict_hook();
        self.seals().dropped(LOCAL_MODE_KIND, id);
        false
    }

    /// Writes that the hook asks after all, where it does: "only bar" was
    /// logged, and then not written.
    pub(super) fn note_only_bar_not_given(&self) {
        if !self.local_hook_mode().counts {
            self.or_missing(self.note_user(LOCAL_ASKS));
        }
    }

    /// Writes that the hook of this machine decides nothing but this list
    /// from now on. `false` if the log does not take it, and then it does
    /// not.
    fn note_local_only_bar(&self, list: Option<&str>) -> bool {
        let entry = AuditEntry {
            pane: None,
            allowed_by: list.map(named_in_log),
            ..self.pane_entry(0, LOCAL_ONLY_BAR)
        };
        self.is_logged(self.audit.record(&entry))
    }

    /// The same for an entry the user confirms on the page "AI".
    pub(super) fn note_local_mode_confirmed(&self, content: &serde_json::Value) -> bool {
        serde_json::from_value::<LocalMode>(content.clone())
            .is_ok_and(|mode| self.note_local_only_bar(mode.bar_set.as_deref()))
    }

    /// Has the checking hook of this machine ask at dangers again. Done at
    /// the click, whatever the vault says ([`Gate::begin`]). It asks from then
    /// on, also where it did before: the answer is how long that holds.
    pub fn local_hook_asks(&self) -> HowKept {
        let begun = self.begin(UserChange::LocalHookAsks);
        // Without a store there is nothing that could keep it.
        let kept = begun.click.hook_kept.unwrap_or(HowKept::ThisRunOnly);
        self.finish(begun);
        kept
    }

    /// The click of [`Gate::local_hook_asks`].
    pub(super) fn end_local_mode(&self, store: &Store, click: &mut Click) {
        let kept = self.restrict_hook();
        for id in self.local_mode_entries(store) {
            self.drop_and_delete(store, LOCAL_MODE_KIND, &id, click);
        }
        // An entry that cannot go would have the hook only bar again: then the
        // register says it, also where there is no vault.
        click.hook_kept = Some(if click.failed {
            self.seals().limits_take(&[Take::HookAsks])
        } else {
            kept
        });
    }

    /// The log for that click.
    pub(super) fn finish_local_mode(&self, click: &Click) -> bool {
        if click.removed > 0 {
            self.or_missing(self.note_user(LOCAL_ASKS));
        }
        click.removed > 0 && !click.failed && !click.seal_left
    }

    /// Ends these entries of the kind, with their seals. The entry first: one
    /// without its seal could be read in the place of one that stays. `false` if
    /// something of one is left.
    fn end_local_modes(&self, store: &Store, ids: &[String]) -> bool {
        ids.iter().all(|id| {
            store.delete(LOCAL_MODE_KIND, id).is_ok() && self.seals().unseal(LOCAL_MODE_KIND, id)
        })
    }

    /// The user confirms the entry `id` on the page "AI", inside
    /// [`Gate::gives`]: `seal` makes its seal. It is the one word about the hook
    /// from then on, so any other entry goes, as with the choice on the page
    /// "Hooks"; the register last, and if that may not be lifted any more the
    /// seal goes again.
    pub(super) fn confirm_local_mode(
        &self,
        yes: Yes<'_>,
        store: &Store,
        id: &str,
        list: Option<&str>,
        seal: impl FnOnce() -> bool,
    ) -> bool {
        let mut others = self.local_mode_entries(store);
        others.retain(|other| other != id);
        if !seal() {
            return false;
        }
        if self.end_local_modes(store, &others) {
            return self.lift_hook_or_unseal(id, list, yes);
        }
        self.seals().dropped(LOCAL_MODE_KIND, id);
        false
    }

    /// The entries that go where several count, for [`Gate::settle_drafts`],
    /// and whether they are in dispute. A yes broke off before it ended the
    /// older one, or somebody put one back.
    ///
    /// - **They do not say the same:** all of them. Nobody can tell which is the
    ///   user's last word: the register is lifted last, so it may still name the
    ///   list of before, and the time in an entry is anybody's to write (finding
    ///   C-1 of the review of `w-gv4b`).
    /// - **They say the very same:** all but the newest.
    pub(super) fn second_local_modes(&self, store: &Store) -> (Vec<String>, bool) {
        let mut counting = local_entries(store, &self.seals().reading());
        counting.retain(|(read, _)| read.counts());
        let is_disputed = counting.iter().any(|(_, mode)| *mode != counting[0].1);
        let stay = usize::from(!is_disputed);
        let go = counting.iter().skip(stay);
        let ids: Vec<String> = go.map(|(read, _)| read.id().to_owned()).collect();
        (ids, is_disputed)
    }

    /// Ends those. In a dispute the hook asks from then on, by the register
    /// first: with that an entry of before counts for nothing, whoever puts it
    /// back with its seal. `true` if one is over by this. Only in the turn of all
    /// windows.
    pub(super) fn settle_local_modes(&self, store: &Store) -> bool {
        let (ids, is_disputed) = self.second_local_modes(store);
        if is_disputed {
            let _ = self.seals().limits_take(&[Take::HookAsks]);
        }
        for id in &ids {
            let _ = self.end_local_modes(store, std::slice::from_ref(id));
        }
        is_disputed && !self.second_local_modes(store).1
    }

    /// Writes that the hook asks, once a dispute is over: the last word of the
    /// log about it is one of those that went.
    pub(super) fn note_local_mode_settled(&self) {
        self.or_missing(self.note_user(LOCAL_ASKS));
    }

    /// The ids of every live entry of the kind, whatever it says.
    fn local_mode_entries(&self, store: &Store) -> Vec<String> {
        Reading::Unsealed
            .entries(store, LOCAL_MODE_KIND)
            .unwrap_or_default()
            .iter()
            .map(|read| read.id().to_owned())
            .collect()
    }
}
