//! What the checking hook of this machine does, as the user chose it on the
//! page "Hooks" (`docs/SPEC.md`, "Nur sperren auf diesem Rechner";
//! [`crate::bar_sets::LocalMode`]).
//!
//! "Only bar" asks less, so it is a right like the others: switched on only
//! with the vault open where there is one, after its entry in the log, and
//! counting only with its seal. Back to asking is what the user can always
//! do: at the click, the seal first and then the entry
//! ([`Gate::local_hook_asks`]). Without an entry the hook asks.
//!
//! Only the window calls the functions that change anything here: there is
//! no tool for one, and there must never be one.

use super::at_click::Click;
use super::{BarStanding, Gate, SealedKind, Unconfirmed, UserChange};
use crate::audit::AuditEntry;
use crate::bar_sets::{named_in_log, read_bar, read_local, LocalMode, BAR_KIND, LOCAL_MODE_KIND};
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
    let (read, mode) = read_local(store, reading)?;
    if read.counts() {
        return None;
    }
    // The list by its name, as the entry of it says.
    let list = mode.bar_set.map(|id| {
        let entry = Reading::Unsealed.entry(store, BAR_KIND, &id).ok().flatten();
        let name = entry.and_then(|entry| {
            let name = entry.shown_only().get("name")?.as_str()?;
            Some(name.to_owned())
        });
        name.unwrap_or(id)
    });
    Some(Unconfirmed::of(
        SealedKind::LocalHookMode,
        read.id().to_owned(),
        list.unwrap_or_default(),
        read.shown_only(),
    ))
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
    pub fn local_hook_only_bar(&self, list: Option<&str>) -> bool {
        if self.rights_wait_for_vault() {
            return false;
        }
        let Some(store) = self.store() else {
            return false;
        };
        let seen = self.takes_seen();
        let stands = |id: &str| {
            let lists = self.bar_lists();
            let mut known = lists.iter().filter(|known| known.id == id);
            known.any(|known| known.standing == BarStanding::Stands)
        };
        if !list.is_none_or(stands) {
            return false;
        }
        let entry = AuditEntry {
            pane: None,
            allowed_by: list.map(named_in_log),
            ..self.pane_entry(0, LOCAL_ONLY_BAR)
        };
        if self.audit.record(&entry).is_err() {
            return false;
        }
        let mode = LocalMode::only_bar(list);
        let write = || {
            let Ok(id) = Store::new_id() else {
                return false;
            };
            // One entry says it: any other goes first.
            for old in self.local_mode_entries(&store) {
                if !self.delete_with_seal(&store, LOCAL_MODE_KIND, &old) {
                    return false;
                }
            }
            store.put(LOCAL_MODE_KIND, &id, &mode).is_ok()
                && self.sealed_now(LOCAL_MODE_KIND, &id, &mode)
        };
        self.gives(seen, write) == Some(true)
    }

    /// Has the checking hook of this machine ask at dangers again. Done at
    /// the click, whatever the vault says ([`Gate::begin`]). `true` if it
    /// did not before.
    pub fn local_hook_asks(&self) -> bool {
        self.finish(self.begin(UserChange::LocalHookAsks))
    }

    /// The click of [`Gate::local_hook_asks`].
    pub(super) fn end_local_mode(&self, store: &Store, click: &mut Click) {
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
