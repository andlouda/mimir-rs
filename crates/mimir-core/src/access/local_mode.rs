//! What the checking hook of this machine does, as the user chose it on the
//! page "Hooks" (`docs/SPEC.md`, "Nur sperren auf diesem Rechner";
//! [`crate::bar_sets::LocalMode`]).
//!
//! "Only bar" asks less, so it is a right like the others: switched on only
//! with the vault open where there is one, after its entry in the log, and
//! counting only with its seal. Whether it is chosen on the page "Hooks" or an
//! entry is confirmed on the page "AI", the list it names has to carry its
//! seal ([`super::named_list`]) and the log gets the same entry. Back to
//! asking is what the user can always do: at the click, the seal first and then the entry
//! ([`Gate::local_hook_asks`]). Without an entry the hook asks.
//!
//! Only the window calls the functions that change anything here: there is
//! no tool for one, and there must never be one.

use super::at_click::Click;
use super::named_list::{ListInForce, NamedList};
use super::{Clicked, Gate, SealedKind, Unconfirmed, UserChange};
use crate::audit::AuditEntry;
use crate::bar_sets::{named_in_log, read_bar, read_local, LocalMode, LOCAL_MODE_KIND};
use crate::seal::Reading;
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

/// The mode without its seal, for the page "AI".
pub(super) fn unconfirmed_local_mode(store: &Store, reading: &Reading) -> Option<Unconfirmed> {
    let (read, _) = read_local(store, reading)?;
    if read.counts() {
        return None;
    }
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
        let Some((read, mode)) = read_local(&store, &seals.reading()) else {
            return LocalHookMode::default();
        };
        let counts = read.counts();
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
        let write = || {
            if !self.still_in_force(&store, in_force) {
                return false;
            }
            let Ok(id) = Store::new_id() else {
                return false;
            };
            if !self.lift_hook(list, clicked.seen) {
                return false;
            }
            // One entry says it: any other goes first.
            for old in self.local_mode_entries(&store) {
                if !self.delete_with_seal(&store, LOCAL_MODE_KIND, &old) {
                    return false;
                }
            }
            store.put(LOCAL_MODE_KIND, &id, &mode).is_ok()
                && self.sealed_now(LOCAL_MODE_KIND, &id, &mode)
        };
        let done = self.gives(clicked.seen, write) == Some(true);
        if !done {
            self.note_only_bar_not_given();
        }
        done
    }

    /// Writes that the hook asks after all, where it does: "only bar" was
    /// logged, and then not written.
    pub(super) fn note_only_bar_not_given(&self) {
        if !self.local_hook_mode().counts {
            let _ = self.note_user(LOCAL_ASKS);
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
        self.audit.record(&entry).is_ok()
    }

    /// The same for an entry the user confirms on the page "AI".
    pub(super) fn note_local_mode_confirmed(&self, content: &serde_json::Value) -> bool {
        serde_json::from_value::<LocalMode>(content.clone())
            .is_ok_and(|mode| self.note_local_only_bar(mode.bar_set.as_deref()))
    }

    /// Has the checking hook of this machine ask at dangers again. Done at
    /// the click, whatever the vault says ([`Gate::begin`]). `true` if it
    /// did not before.
    pub fn local_hook_asks(&self) -> bool {
        self.finish(self.begin(UserChange::LocalHookAsks))
    }

    /// The click of [`Gate::local_hook_asks`].
    pub(super) fn end_local_mode(&self, store: &Store, click: &mut Click) {
        self.restrict_hook();
        for id in self.local_mode_entries(store) {
            self.drop_and_delete(store, LOCAL_MODE_KIND, &id, click);
        }
    }

    /// The log for that click.
    pub(super) fn finish_local_mode(&self, click: &Click) -> bool {
        if click.removed > 0 {
            let _ = self.note_user(LOCAL_ASKS);
        }
        click.removed > 0 && !click.failed && !click.seal_left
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
