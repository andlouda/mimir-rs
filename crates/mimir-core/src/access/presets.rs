//! Settings presets in the gate (`docs/SPEC.md`, "Einstellungsvorlagen";
//! [`crate::presets`] has the four of Mimir and the comparison): what holds
//! right now, which preset was chosen last, and the user's own ones.
//!
//! Nothing here applies a preset. That takes what the register of
//! restrictions does not have yet (`docs/VORLAGEN-BAUPLAN.md`, V1 to V5), and
//! half of it would make "everything asks" untrue.
//!
//! An own preset gives nothing by itself. But the user's yes will be about
//! its name and its values, so it counts only with its seal where there is a
//! vault, and without one only as the user wrote it, like every entry that
//! gives a right. One that does not count is never used, not even the part of
//! it that restricts.
//!
//! Only the window calls the functions that change anything here: there is no
//! tool for one, nor one that says which preset is chosen, and there must
//! never be one.

use std::sync::Arc;

use mimir_proto::{RecordLevel, VaultAutoLock};

use super::at_click::Click;
use super::{Clicked, Gate, SealedKind, Unconfirmed};
use crate::audit::{is_profile_id, AuditEntry};
use crate::presets::plan::{Gives, HookEntry, Posture};
use crate::presets::{
    ActiveValue, OwnPreset, Preset, PresetId, Standing, ACTIVE_KIND, MAX_OWN, PRESET_KIND,
};
use crate::seal::{Reading, SealState};
use crate::store::Store;

/// The words of the log for what the user does with their own presets
/// (`crate::audit::PRESET_ACTIONS`). Each entry says which, by its id.
pub const PRESET_SAVED: &str = "preset_saved";
pub const PRESET_REMOVED: &str = "preset_removed";
pub const PRESET_CONFIRMED: &str = "preset_confirmed";

/// What of the posture of this machine is kept by others than the gate, as
/// they say it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Beside {
    /// The level of the record of this machine.
    pub record: RecordLevel,
    /// The time the user chose for the vault to lock itself; `None` without
    /// a vault.
    pub vault_lock: Option<VaultAutoLock>,
    /// The entry of the checking hook in the settings of Claude Code.
    pub hook_entry: HookEntry,
}

/// How an own preset stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OwnStanding {
    Counts(OwnPreset),
    /// Whether it is the user's cannot be told while the vault is locked, or
    /// the seals do not read.
    NotTold(OwnPreset),
    /// Nobody vouches for it: it waits under "to confirm" on the page "AI".
    Unconfirmed(OwnPreset),
    /// It is no preset Mimir could have written. It can only be deleted.
    Damaged,
}

/// An own preset as the page lists it. Its words came from a file: data.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListedPreset {
    pub id: String,
    pub standing: OwnStanding,
}

/// Why a preset was not saved. Nothing changed then.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotSaved {
    /// The name shows nothing.
    NoName,
    /// There are [`MAX_OWN`] already.
    Full,
    /// There is a vault, and it has to be opened first.
    VaultLocked,
    /// A part of what holds cannot be said, and nothing is guessed.
    NotKnown,
    /// What holds is not what the user was shown.
    Changed,
    /// There is no such preset, or it does not count.
    NoSuchPreset,
    /// The log or the store did not take it, or the user took something away
    /// since the click.
    NotKept,
}

/// The preset a new run takes for the chosen one: "Open development" ended
/// with the run before. Read once, when the gate gets its store.
pub(super) fn chosen_at_start(store: &Store) -> Option<PresetId> {
    let listing = store.list::<serde_json::Value>(ACTIVE_KIND).ok()?;
    let newest = listing
        .live()
        .max_by_key(|entry| (entry.modified, entry.id.clone()))?;
    ActiveValue::read(newest.value.as_ref()?).map(PresetId::after_start)
}

/// The own presets that could be one but carry no seal, for the page "AI".
/// One that is damaged is not among them: nobody can say yes to it.
pub(super) fn unconfirmed_presets(store: &Store, reading: &Reading) -> Vec<Unconfirmed> {
    reading
        .entries(store, PRESET_KIND)
        .unwrap_or_default()
        .into_iter()
        .filter(|read| !read.counts())
        .filter_map(|read| {
            let own = OwnPreset::sound_in(read.shown_only())?;
            let waits = Unconfirmed::of(
                SealedKind::Preset,
                read.id().to_owned(),
                own.name,
                read.shown_only(),
            );
            Some(waits.compared(reading, PRESET_KIND))
        })
        .collect()
}

impl Gate {
    /// What holds on this machine, for the comparison with a preset. Reads
    /// the store and the seals: not for every frame.
    pub fn posture(&self, beside: &Beside) -> Posture {
        let state = self.seal_state();
        let readable = state != SealState::Unreadable && !self.data_unusable();
        let gives = match state {
            _ if !readable => Gives::Unreadable,
            SealState::Locked | SealState::Gone => Gives::VaultLocked,
            _ if self.limits_unreadable() => Gives::Unreadable,
            _ => Gives::Possible,
        };
        Posture {
            levels: Some(self.settings().levels),
            // Nothing can have the user's approvals rest yet. Once the
            // register can (V3 of the build plan), it is asked here.
            standing: Some(Standing::Counts),
            developer: readable.then(|| self.developer_switches()),
            hook_asks: self.hook_asks(),
            hook_entry: beside.hook_entry,
            record: beside.record,
            vault_lock: beside.vault_lock,
            gives,
        }
    }

    /// Whether the checking hook of this machine asks at dangers, also once
    /// the vault is open again: while it is locked an entry that says
    /// something else does not count, and would then.
    fn hook_asks(&self) -> bool {
        let mode = self.local_hook_mode();
        mode.says.is_none() || (!mode.counts && !self.rights_wait_for_vault())
    }

    /// The preset the user chose last, as this run has it: "Open development"
    /// of the run before is "Everyday" now. A label that gives nothing and is
    /// never believed: the page compares it with what holds
    /// ([`crate::presets::plan::Plan::deviation`]). `None` as well for one of
    /// the user's own that is gone.
    pub fn chosen_preset(&self) -> Option<PresetId> {
        let chosen = self.state().chosen_preset.clone()?;
        match &chosen {
            PresetId::BuiltIn(_) => Some(chosen),
            PresetId::Own(id) => {
                let is_there = self.own_presets().iter().any(|listed| listed.id == *id);
                is_there.then_some(chosen)
            }
        }
    }

    /// Notes which preset was chosen, for this run and the next start. It
    /// changes nothing else. `false` if it could not be written: then this
    /// run knows it all the same.
    pub fn note_chosen_preset(&self, preset: &PresetId) -> bool {
        self.state().chosen_preset = Some(preset.clone());
        let Some(store) = self.store() else {
            return false;
        };
        let Ok(listing) = store.list::<serde_json::Value>(ACTIVE_KIND) else {
            return false;
        };
        let mut known = listing.live().map(|entry| entry.id.clone());
        let id = match known.next() {
            Some(id) => id,
            None => match Store::new_id() {
                Ok(id) => id,
                Err(_) => return false,
            },
        };
        let written = store
            .put(ACTIVE_KIND, &id, &ActiveValue::of(preset))
            .is_ok();
        // One entry says it.
        for other in known {
            let _ = store.delete(ACTIVE_KIND, &other);
        }
        written
    }

    /// Every preset of the user's by its name, the damaged ones last.
    pub fn own_presets(&self) -> Vec<ListedPreset> {
        let Some(store) = self.store() else {
            return Vec::new();
        };
        let reading = self.seals().reading();
        let withheld = matches!(reading, Reading::Withheld(_));
        let mut found: Vec<ListedPreset> = reading
            .entries(&store, PRESET_KIND)
            .unwrap_or_default()
            .into_iter()
            .map(|read| ListedPreset {
                id: read.id().to_owned(),
                standing: match OwnPreset::sound_in(read.shown_only()) {
                    None => OwnStanding::Damaged,
                    Some(own) if read.counts() => OwnStanding::Counts(own),
                    Some(own) if withheld => OwnStanding::NotTold(own),
                    Some(own) => OwnStanding::Unconfirmed(own),
                },
            })
            .collect();
        found.extend(unread(&store).into_iter().map(|id| ListedPreset {
            id,
            standing: OwnStanding::Damaged,
        }));
        let name = |listed: &ListedPreset| match &listed.standing {
            OwnStanding::Counts(own)
            | OwnStanding::NotTold(own)
            | OwnStanding::Unconfirmed(own) => (false, own.name.clone()),
            OwnStanding::Damaged => (true, String::new()),
        };
        found.sort_by_cached_key(|listed| (name(listed), listed.id.clone()));
        found
    }

    /// The preset of this id for a use: one of Mimir's, or one of the user's
    /// that counts right now.
    pub fn preset_that_counts(&self, id: &PresetId) -> Option<Preset> {
        match id {
            PresetId::BuiltIn(built_in) => Some(built_in.preset()),
            PresetId::Own(id) => self.own_that_counts(id).map(|own| own.holds),
        }
    }

    fn own_that_counts(&self, id: &str) -> Option<OwnPreset> {
        let store = self.store()?;
        let read = self.seals().reading().entry(&store, PRESET_KIND, id);
        OwnPreset::sound_in(read.ok()??.counted()?)
    }

    /// "Save current as …": keeps what holds as a preset under this name. The
    /// gate reads what holds itself; `shown` is what the page showed before,
    /// and if that is something else by now nothing is saved. Its id, or why
    /// not. Not for the window's own thread: it waits for the log.
    pub fn save_preset(
        &self,
        clicked: Clicked,
        name: &str,
        note: &str,
        beside: &Beside,
        shown: &Preset,
    ) -> Result<String, NotSaved> {
        if self.rights_wait_for_vault() {
            return Err(NotSaved::VaultLocked);
        }
        let saved = self.posture(beside).as_preset();
        let holds = saved.ok_or(NotSaved::NotKnown)?.preset;
        if holds != *shown {
            return Err(NotSaved::Changed);
        }
        let own = OwnPreset::named(name, note, holds).ok_or(NotSaved::NoName)?;
        if self.own_presets().len() >= MAX_OWN {
            return Err(NotSaved::Full);
        }
        let id = Store::new_id().map_err(|_| NotSaved::NotKept)?;
        self.write_preset(clicked, &id, &own)?;
        Ok(id)
    }

    /// Gives an own preset that counts another name and note. What it holds
    /// stays.
    pub fn rename_preset(
        &self,
        clicked: Clicked,
        id: &str,
        name: &str,
        note: &str,
    ) -> Result<(), NotSaved> {
        if self.rights_wait_for_vault() {
            return Err(NotSaved::VaultLocked);
        }
        let own = self.own_that_counts(id).ok_or(NotSaved::NoSuchPreset)?;
        let own = OwnPreset::named(name, note, own.holds).ok_or(NotSaved::NoName)?;
        self.write_preset(clicked, id, &own)
    }

    /// Logs, writes and seals an own preset; none without its entry in the
    /// log, and none if the user took something away since `clicked`.
    fn write_preset(&self, clicked: Clicked, id: &str, own: &OwnPreset) -> Result<(), NotSaved> {
        let store = self.store().ok_or(NotSaved::NotKept)?;
        if !self.note_preset(PRESET_SAVED, id) {
            return Err(NotSaved::NotKept);
        }
        let write =
            || store.put(PRESET_KIND, id, own).is_ok() && self.sealed_now(PRESET_KIND, id, own);
        match self.gives(clicked.seen, write) {
            Some(true) => Ok(()),
            _ => Err(NotSaved::NotKept),
        }
    }

    /// Deletes an own preset, also a damaged one, whatever the vault says.
    /// What holds stays as it is. `true` if one was there and is gone.
    ///
    /// It counts as a taking: a yes that still waits may be about this very
    /// preset.
    pub fn remove_preset(&self, id: &str) -> bool {
        let Some(store) = self.store().filter(|_| is_profile_id(id)) else {
            return false;
        };
        let mut click = Click::default();
        {
            let _turn = self.kept_turn();
            self.state().took_away();
            if unread(&store).iter().any(|unread| unread == id) {
                self.seals().dropped(PRESET_KIND, id);
                match store.delete_unread(PRESET_KIND, id) {
                    Ok(()) => click.removed += 1,
                    Err(_) => click.failed = true,
                }
            } else {
                self.drop_and_delete(&store, PRESET_KIND, id, &mut click);
            }
        }
        if click.removed > 0 {
            // It is gone whether the entry can be written or not.
            let _ = self.note_preset(PRESET_REMOVED, id);
        }
        self.ring();
        click.removed > 0 && !click.failed
    }

    /// Writes an entry of the user's about an own preset, by its id and
    /// never by its name. `false` if the log does not take it.
    pub(super) fn note_preset(&self, action: &'static str, id: &str) -> bool {
        let entry = AuditEntry {
            pane: None,
            allowed_by: Some(PresetId::Own(id.to_owned()).named_in_log()),
            ..self.pane_entry(0, action)
        };
        self.audit.record(&entry).is_ok()
    }
}

/// The ids of the files of own presets that are no entries.
fn unread(store: &Arc<Store>) -> Vec<String> {
    let Ok(listing) = store.list::<serde_json::Value>(PRESET_KIND) else {
        return Vec::new();
    };
    let names = listing.damaged.iter().filter_map(|damaged| {
        let id = damaged.file.file_stem()?.to_str()?;
        is_profile_id(id).then(|| id.to_owned())
    });
    names.collect()
}
