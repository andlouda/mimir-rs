//! Settings presets in the gate (`docs/SPEC.md`, "Einstellungsvorlagen";
//! [`crate::presets`] has the four of Mimir and the comparison): what holds
//! right now, which preset was chosen last, and the user's own ones. Applying
//! one is in `super::apply_preset`.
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

use super::at_click::Click;
use super::{Clicked, Gate, SealedKind, Unconfirmed};
use crate::audit::{is_profile_id, AuditEntry};
use crate::presets::plan::{Gives, HookEntry, Posture};
use crate::presets::{ActiveValue, OwnPreset, Preset, PresetId, ACTIVE_KIND, MAX_OWN, PRESET_KIND};
use crate::record_level;
use crate::seal::{Reading, SealState};
use crate::store::Store;
use crate::vault_lock;

/// The words of the log for what the user does with their own presets
/// (`crate::audit::PRESET_ACTIONS`). Each entry says which, by its id.
pub const PRESET_SAVED: &str = "preset_saved";
pub const PRESET_REMOVED: &str = "preset_removed";
pub const PRESET_CONFIRMED: &str = "preset_confirmed";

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

/// The entry of the chosen preset by its id, where that preset opens the
/// developer mode and the log has not heard yet that it ended with its run. Of
/// one of the user's own what the file says, sealed or not: it only decides
/// about a line in the log.
pub(super) fn unsaid_end(store: &Store) -> Option<(String, PresetId)> {
    let listing = store.list::<serde_json::Value>(ACTIVE_KIND).ok()?;
    let newest = listing
        .live()
        .max_by_key(|entry| (entry.modified, entry.id.clone()))?;
    let value = newest.value.as_ref()?;
    let chosen = ActiveValue::read(value).filter(|_| ActiveValue::end_is_unsaid(value))?;
    let opens_mode = match &chosen {
        PresetId::BuiltIn(built_in) => built_in.preset().developer.is_on(),
        PresetId::Own(id) => {
            let entry = store.get::<serde_json::Value>(PRESET_KIND, id).ok()??;
            OwnPreset::sound_in(entry.value.as_ref()?)?
                .holds
                .developer
                .is_on()
        }
    };
    opens_mode.then(|| (newest.id.clone(), chosen))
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
    /// the store and the seals: not for the window's own thread. What stands
    /// in the settings of Claude Code the caller has to say: `hook_entry`.
    pub fn posture(&self, hook_entry: HookEntry) -> Posture {
        let state = self.seal_state();
        let (store, seals) = (self.store(), self.seals());
        let look = self.look_at_machine();
        let readable = state != SealState::Unreadable && !self.data_unusable();
        let gives = match state {
            _ if !readable => Gives::Unreadable,
            SealState::Locked | SealState::Gone => Gives::VaultLocked,
            _ if self.limits_unreadable() => Gives::Unreadable,
            _ => Gives::Possible,
        };
        Posture {
            levels: Some(self.settings_by(&look).levels),
            standing: look.standing_said(),
            developer: readable.then(|| self.developer_switches()),
            hook_asks: self.hook_asks(),
            hook_entry,
            record: store.as_deref().map_or_else(Default::default, |store| {
                record_level::standing_in(store, &seals).level
            }),
            // Without a vault there is nothing that could lock.
            vault_lock: (store.as_deref())
                .filter(|_| !state.unsealed())
                .map(|store| vault_lock::setting_in(store, &seals).chosen),
            gives,
        }
    }

    /// Whether the checking hook of this machine asks at dangers, also once
    /// the vault is open again: while it is locked an entry that says
    /// something else does not count, and would then.
    pub(super) fn hook_asks(&self) -> bool {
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
        hook_entry: HookEntry,
        shown: &Preset,
    ) -> Result<String, NotSaved> {
        if self.rights_wait_for_vault() {
            return Err(NotSaved::VaultLocked);
        }
        let saved = self.posture(hook_entry).as_preset();
        let holds = saved.ok_or(NotSaved::NotKnown)?.preset;
        if holds != *shown {
            return Err(NotSaved::Changed);
        }
        let own = OwnPreset::named(name, note, holds).ok_or(NotSaved::NoName)?;
        if self.own_presets().len() >= MAX_OWN {
            return Err(NotSaved::Full);
        }
        let id = Store::new_id().map_err(|_| NotSaved::NotKept)?;
        self.write_preset(clicked, &id, &own, None)?;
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
        let store = self.store().ok_or(NotSaved::NoSuchPreset)?;
        let from = self.counting(&store, PRESET_KIND, id);
        let from = from.ok_or(NotSaved::NoSuchPreset)?;
        let own = OwnPreset::sound_in(&from).ok_or(NotSaved::NoSuchPreset)?;
        let own = OwnPreset::named(name, note, own.holds).ok_or(NotSaved::NoName)?;
        self.write_preset(clicked, id, &own, Some(&from))
    }

    /// Logs, writes and seals an own preset; none without its entry in the
    /// log, and none if the user took something away since `clicked`, or if the
    /// one it was made from (`from`; `None` for a new one) says something else
    /// by now or is gone.
    fn write_preset(
        &self,
        clicked: Clicked,
        id: &str,
        own: &OwnPreset,
        from: Option<&serde_json::Value>,
    ) -> Result<(), NotSaved> {
        let store = self.store().ok_or(NotSaved::NotKept)?;
        if !self.note_preset(PRESET_SAVED, id) {
            return Err(NotSaved::NotKept);
        }
        let written = self.gives(clicked.seen, |yes| {
            from.is_none_or(|from| self.still_says(&store, PRESET_KIND, id, from))
                && self.put_yes(yes, &store, PRESET_KIND, id, own)
        });
        match written {
            Some(true) => Ok(()),
            _ => Err(NotSaved::NotKept),
        }
    }

    /// Deletes an own preset, also a damaged one, whatever the vault says.
    /// What holds stays as it is. `true` if one was there and is gone.
    ///
    /// It counts as a taking: a yes that still waits may be about this very
    /// preset. It waits for no other window: none can put a preset it is
    /// writing in its place any more ([`Gate::tell`]).
    pub fn remove_preset(&self, id: &str) -> bool {
        let Some(store) = self.store().filter(|_| is_profile_id(id)) else {
            return false;
        };
        let mut click = Click::default();
        {
            self.say_no();
            let _turn = self.kept_turn();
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
            self.or_missing(self.note_preset(PRESET_REMOVED, id));
        }
        self.ring();
        click.removed > 0 && !click.failed
    }

    /// Writes an entry of the user's about an own preset, by its id and
    /// never by its name. `false` if the log does not take it.
    pub(super) fn note_preset(&self, action: &'static str, id: &str) -> bool {
        self.note_preset_of(action, &PresetId::Own(id.to_owned()))
    }

    /// The same for any preset.
    pub(super) fn note_preset_of(&self, action: &'static str, preset: &PresetId) -> bool {
        let entry = AuditEntry {
            pane: None,
            allowed_by: Some(preset.named_in_log()),
            ..self.pane_entry(0, action)
        };
        self.is_logged(self.audit.record(&entry))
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
