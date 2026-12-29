//! The level of the record for the panes on this machine, as the user chose
//! it and nobody else (finding SF-3 of the audit of 25 December 2026;
//! `docs/SPEC.md`, "Die Stufe der Aufzeichnung dieses Rechners trägt ein
//! Siegel").
//!
//! The level is an entry of kind [`LEVEL_KIND`]. Until now the newest file
//! of that kind won, whoever wrote it: an agent that put `{"level":"off"}`
//! there with a later time switched the record of what the agents on this
//! machine do off from the next start on, with no sign but a button on the
//! page "Hooks"; `prompts` made Mimir keep the user's prompts and the
//! answers on disk without the user's choice.
//!
//! The entry is sealed like the time of the self-lock
//! (`crate::vault_lock`), with its content kept in the seal:
//!
//! - **Without a vault** entries count as stored: the newest one, as
//!   before.
//! - **A sealed choice wins.** With the vault open the level is that of the
//!   entry that carries its seal; where that entry is gone or says
//!   something else, the level its seal kept.
//! - **An entry nobody sealed changes nothing.** It never switches the
//!   record off and never adds the prompts; where no choice was ever
//!   sealed, the default `actions` holds, the level every set-up begins
//!   with.
//! - **Where the seals cannot be read** (the vault locked since the start,
//!   the index unreadable) the default `actions` holds, until the vault is
//!   open; with the vault locked later in the run, what the seals kept at
//!   their last read holds.
//!
//! Where the store says another level than the one that holds, the page is
//! told ([`Standing::stored`]) and says that the stored level is not the
//! user's.

use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::Arc;

use mimir_proto::RecordLevel;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::data_place::DataPlace;
use crate::record::LEVEL_KIND;
use crate::seal::beside::later_no::LaterNo;
use crate::seal::beside::Waits;
use crate::seal::{Reading, Seals};
use crate::store::{Store, StoreError};

/// The value of the entry.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct LevelValue {
    level: RecordLevel,
}

/// The level that holds, and what the store says where that is something
/// else.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Standing {
    /// The level that holds.
    pub level: RecordLevel,
    /// The level of the newest entry in the store, where it is not the one
    /// that holds: it carries no seal that can be read, so it is not known
    /// to be the user's.
    pub stored: Option<RecordLevel>,
}

impl Standing {
    fn of(level: RecordLevel, newest: Option<RecordLevel>) -> Self {
        Self {
            level,
            stored: newest.filter(|stored| *stored != level),
        }
    }
}

/// The level an entry of the kind names, if it is one.
fn level_of(value: &Value) -> Option<RecordLevel> {
    serde_json::from_value::<LevelValue>(value.clone())
        .ok()
        .map(|value| value.level)
}

/// Of several sealed choices that disagree none is known to be the last:
/// the default holds. One alone is the choice.
fn agreed(mut levels: impl Iterator<Item = RecordLevel>) -> Option<RecordLevel> {
    let first = levels.next()?;
    Some(if levels.all(|level| level == first) {
        first
    } else {
        RecordLevel::default()
    })
}

/// The level as the store and the seals say it (see the head of this
/// module). Each entry is read once, and its level is taken from the very
/// value its seal was checked over.
pub fn standing_in(store: &Store, seals: &Seals) -> Standing {
    let reading = seals.reading();
    let Ok(entries) = reading.entries(store, LEVEL_KIND) else {
        // The kind cannot be listed: nothing is known but the default, and
        // what a seal read before kept.
        return match kept_levels(&reading, seals, &[]) {
            Some(kept) => Standing::of(kept, None),
            None => Standing::default(),
        };
    };
    // The newest entry that reads at all, and the newest that counts.
    let mut newest: Option<(u64, String, RecordLevel)> = None;
    let mut counting: Option<(u64, String, RecordLevel)> = None;
    let mut counted: Vec<String> = Vec::new();
    for read in &entries {
        let Some(level) = level_of(read.shown_only()) else {
            continue;
        };
        let place = (read.modified(), read.id().to_owned(), level);
        let newer = |known: &Option<(u64, String, RecordLevel)>| {
            known.as_ref().is_none_or(|(modified, id, _)| {
                (place.0, place.1.as_str()) > (*modified, id.as_str())
            })
        };
        if newer(&newest) {
            newest = Some(place.clone());
        }
        if read.counts() {
            counted.push(read.id().to_owned());
            if newer(&counting) {
                counting = Some(place);
            }
        }
    }
    let newest = newest.map(|(_, _, level)| level);
    let counting = counting.map(|(_, _, level)| level);
    match reading {
        // No vault: entries count as stored.
        Reading::Unsealed | Reading::Held(_) => Standing::of(newest.unwrap_or_default(), None),
        Reading::Open(_) | Reading::Withheld(_) => {
            // The sealed choice: the entry that carries its seal, else what
            // a seal kept of an entry that is gone or changed. An entry
            // without its seal decides nothing.
            let sealed = counting.or_else(|| kept_levels(&reading, seals, &counted));
            Standing::of(sealed.unwrap_or_default(), newest)
        }
    }
}

/// The level that holds for the place of the entries of a run, each of the
/// three ways it can stand (`crate::data_place`): read with the seals where
/// the store is open, the default where there is no place, and the default
/// as well where the place cannot be used (the choice cannot be read, and
/// neither "off" nor "with prompts" is assumed).
///
/// For whoever needs the level and is not the core's own task, which has
/// it in memory ([`Local`]): nobody reads it from the store alone
/// (`record::local_level_in`), or a planted file decides again (finding
/// SO-5 of the review of 25 December 2026).
pub fn holds_in(place: &DataPlace, seals: &Seals) -> Standing {
    match place {
        DataPlace::Open(store) => standing_in(store, seals),
        DataPlace::NoPlace(_) | DataPlace::Unusable(_) => Standing::default(),
    }
}

/// What the seals kept of the choice for entries other than `counted`:
/// from the index while the vault is open, from its last read in this run
/// while it is locked. `None` where nothing is kept or nothing was read.
fn kept_levels(reading: &Reading, seals: &Seals, counted: &[String]) -> Option<RecordLevel> {
    let kept = match reading {
        Reading::Open(opened) => opened.kept(LEVEL_KIND),
        Reading::Withheld(_) => seals.remembered_of(LEVEL_KIND)?,
        Reading::Unsealed | Reading::Held(_) => return None,
    };
    agreed(
        kept.iter()
            .filter(|(id, _)| !counted.contains(id))
            .filter_map(|(_, kept)| level_of(kept)),
    )
}

/// Why the user's choice was not kept ([`choose`]).
#[derive(Debug)]
pub enum NotChosen {
    /// Another window chose to record less since this one read it: read it
    /// again ([`Local::after_opening`]).
    LessElsewhere,
    /// Another program holds the turn of all windows, and the choice records
    /// more than what is kept.
    NotAlone,
    NotKept(StoreError),
}

/// Keeps what the user chose in the window ([`save`]), its entry and its seal
/// in one turn of all windows. A level that records less than the kept one is
/// written in any case; one that records more only in that turn, and not past a
/// lower one of another window the user has not seen here (`known` is what this
/// one goes by; finding L13 of the review of `2e04a65b..a121c498`). Waits for
/// that turn a moment only: the core's own task calls it.
///
/// While the seals cannot be read nobody can tell what another window sealed,
/// and this choice waits for its own seal anyway: then it is not compared.
pub fn choose(
    store: &Arc<Store>,
    seals: &Seals,
    known: RecordLevel,
    level: RecordLevel,
) -> Result<(), NotChosen> {
    LaterNo::default().turn(Some(store), Waits::Briefly, |alone| {
        seals.look_again();
        let now = standing_in(store, seals).level;
        let told = !matches!(seals.reading(), Reading::Withheld(_));
        if told && now < known && now < level {
            return Err(NotChosen::LessElsewhere);
        }
        if alone.is_none() && level > now {
            return Err(NotChosen::NotAlone);
        }
        save(store, seals, level).map_err(NotChosen::NotKept)
    })
}

/// Keeps the user's choice: in the entry there is, or a new one, sealed as
/// the user's word now while the vault is open, else at its next opening
/// in this run. Every other entry of the kind goes, its seal first, so
/// that nothing old or planted stands beside the choice.
pub fn save(store: &Arc<Store>, seals: &Seals, level: RecordLevel) -> Result<(), StoreError> {
    let listing = store.list::<Value>(LEVEL_KIND).ok();
    let live: Vec<(u64, String)> = listing
        .iter()
        .flat_map(|listing| listing.live())
        .map(|entry| (entry.modified, entry.id.clone()))
        .collect();
    let id = match live.iter().max() {
        Some((_, id)) => id.clone(),
        None => Store::new_id()?,
    };
    let written = LevelValue { level };
    store.put(LEVEL_KIND, &id, &written)?;
    // The others: every other live entry, every damaged file that has the
    // name of an entry, and every entry the index holds a seal for.
    let mut others: Vec<String> = live
        .into_iter()
        .map(|(_, other)| other)
        .filter(|other| *other != id)
        .collect();
    for damaged in listing.iter().flat_map(|listing| &listing.damaged) {
        let stem = damaged.file.file_stem().and_then(|stem| stem.to_str());
        if let Some(other) = stem.filter(|other| *other != id && is_id(other)) {
            others.push(other.to_owned());
        }
    }
    if let Reading::Open(opened) = seals.reading() {
        for sealed in opened.sealed_ids(LEVEL_KIND) {
            if sealed != id && !others.contains(&sealed) {
                others.push(sealed);
            }
        }
    }
    for other in others {
        seals.dropped(LEVEL_KIND, &other);
        let _ = store.delete(LEVEL_KIND, &other);
    }
    // Sealed over what was written, never over what the store holds a
    // moment later.
    let Ok(content) = serde_json::to_value(&written) else {
        return Ok(());
    };
    match seals.reading() {
        Reading::Unsealed | Reading::Held(_) => {}
        Reading::Open(_) => {
            if !seals.seal_written(LEVEL_KIND, &id, &content) {
                seals.after_write(store, LEVEL_KIND, &id, None, Some(&content), true, true);
            }
        }
        Reading::Withheld(_) => {
            seals.after_write(store, LEVEL_KIND, &id, None, Some(&content), true, true);
        }
    }
    Ok(())
}

/// Whether this is the id of an entry: 32 small hexadecimal digits.
fn is_id(id: &str) -> bool {
    id.len() == 32
        && id
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

/// The level that holds in this run, shared by the core and by whatever
/// reads it again after the vault was opened. Read without a lock and
/// without the disk.
#[derive(Debug, Default)]
pub struct Local {
    /// [`encode`]d.
    standing: AtomicU8,
}

/// A standing in one byte: the level in the low two bits, what the store
/// says above them (0 for "the same").
fn encode(standing: Standing) -> u8 {
    let word = |level: RecordLevel| match level {
        RecordLevel::Off => 1_u8,
        RecordLevel::Actions => 2,
        RecordLevel::Prompts => 3,
    };
    word(standing.level) | (standing.stored.map_or(0, word) << 2)
}

fn decode(byte: u8) -> Standing {
    let level = |word: u8| match word {
        1 => Some(RecordLevel::Off),
        2 => Some(RecordLevel::Actions),
        3 => Some(RecordLevel::Prompts),
        _ => None,
    };
    Standing {
        level: level(byte & 0b11).unwrap_or_default(),
        stored: level((byte >> 2) & 0b11),
    }
}

impl Local {
    /// The level at the start of a run: as the store and the seals say, or
    /// the default without a store.
    pub fn at_start(store: Option<&Store>, seals: &Seals) -> Self {
        let local = Self::default();
        local.set(store.map_or_else(Standing::default, |store| standing_in(store, seals)));
        local
    }

    /// The same by the place of the entries ([`holds_in`]).
    pub fn of(place: &DataPlace, seals: &Seals) -> Self {
        let local = Self::default();
        local.read(place, seals);
        local
    }

    /// Reads the level by the place and the seals into this one: for a
    /// level that had to be shared (the default, until then) before the
    /// seals of the run were there.
    pub fn read(&self, place: &DataPlace, seals: &Seals) {
        self.set(holds_in(place, seals));
    }

    /// The level that holds, and what the store says where that differs.
    pub fn get(&self) -> Standing {
        decode(self.standing.load(Ordering::SeqCst))
    }

    fn set(&self, standing: Standing) {
        self.standing.store(encode(standing), Ordering::SeqCst);
    }

    /// The user chose this level in the window in this run: it holds as it
    /// is.
    pub fn chosen(&self, level: RecordLevel) {
        self.set(Standing::of(level, None));
    }

    /// After the vault was opened (or set up): read again with the seals,
    /// which can be read now. A choice the user made in this run while the
    /// vault was locked is sealed by the opening itself and reads as theirs.
    pub fn after_opening(&self, store: Option<&Store>, seals: &Seals) {
        if let Some(store) = store {
            self.set(standing_in(store, seals));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::seal::MemorySeals;

    struct Places {
        _directory: tempfile::TempDir,
        store: Arc<Store>,
        vault: Arc<MemorySeals>,
        seals: Seals,
    }

    fn places(vault: Arc<MemorySeals>) -> Places {
        let directory = tempfile::tempdir().unwrap();
        // A clock that steps with every write: which entry is the newest
        // never depends on how fast the test runs.
        let ticks = std::sync::atomic::AtomicU64::new(1_000);
        let clock = move || ticks.fetch_add(1, Ordering::SeqCst);
        let store = Arc::new(Store::open_with_clock(directory.path(), clock).unwrap());
        let seals = Seals::new(vault.clone());
        Places {
            _directory: directory,
            store,
            vault,
            seals,
        }
    }

    /// What an agent does: a new file of the kind that says this level,
    /// with a later time than everything there.
    fn plant(store: &Store, level: RecordLevel) -> String {
        let id = Store::new_id().unwrap();
        store.put(LEVEL_KIND, &id, &LevelValue { level }).unwrap();
        id
    }

    fn standing(level: RecordLevel, stored: Option<RecordLevel>) -> Standing {
        Standing { level, stored }
    }

    #[test]
    fn a_standing_fits_into_its_byte() {
        for level in RecordLevel::ALL {
            for stored in RecordLevel::ALL.map(Some).into_iter().chain([None]) {
                let one = standing(level, stored);
                assert_eq!(decode(encode(one)), one);
            }
        }
        assert_eq!(Local::default().get(), Standing::default());
    }

    /// SF-3 as it happens: a planted `off`, newer than the user's sealed
    /// choice. Fails where the newest entry wins (`record::local_level_in`
    /// as it was), or where `standing_in` takes an entry without its seal
    /// for the choice.
    #[test]
    fn a_planted_off_does_not_switch_the_record_off_and_the_page_is_told() {
        let places = places(MemorySeals::open());
        save(&places.store, &places.seals, RecordLevel::Actions).unwrap();
        assert_eq!(
            standing_in(&places.store, &places.seals),
            standing(RecordLevel::Actions, None)
        );
        plant(&places.store, RecordLevel::Off);
        assert_eq!(
            standing_in(&places.store, &places.seals),
            standing(RecordLevel::Actions, Some(RecordLevel::Off))
        );
        // The same from the start of the next run, with the vault locked
        // and nothing of the seals read yet, and after it was opened.
        places.vault.lock();
        let again = Seals::new(places.vault.clone());
        let local = Local::at_start(Some(&places.store), &again);
        assert_eq!(
            local.get(),
            standing(RecordLevel::Actions, Some(RecordLevel::Off))
        );
        places.vault.unlock();
        local.after_opening(Some(&places.store), &again);
        assert_eq!(
            local.get(),
            standing(RecordLevel::Actions, Some(RecordLevel::Off))
        );
    }

    /// The other way round: a planted `prompts` keeps no prompt. Fails the
    /// same way.
    #[test]
    fn a_planted_prompts_adds_no_prompts() {
        let places = places(MemorySeals::open());
        // Never chosen: the default holds, sealed by nobody.
        plant(&places.store, RecordLevel::Prompts);
        assert_eq!(
            standing_in(&places.store, &places.seals),
            standing(RecordLevel::Actions, Some(RecordLevel::Prompts))
        );
        // Nor over a sealed `off`.
        save(&places.store, &places.seals, RecordLevel::Off).unwrap();
        assert_eq!(
            standing_in(&places.store, &places.seals),
            standing(RecordLevel::Off, None)
        );
        plant(&places.store, RecordLevel::Prompts);
        assert_eq!(
            standing_in(&places.store, &places.seals),
            standing(RecordLevel::Off, Some(RecordLevel::Prompts))
        );
    }

    /// An entry without its seal decides nothing over a sealed choice,
    /// whichever way it points. Fails where the newest entry wins.
    #[test]
    fn an_unsealed_entry_changes_nothing_over_a_sealed_choice() {
        let places = places(MemorySeals::open());
        save(&places.store, &places.seals, RecordLevel::Off).unwrap();
        plant(&places.store, RecordLevel::Actions);
        assert_eq!(
            standing_in(&places.store, &places.seals),
            standing(RecordLevel::Off, Some(RecordLevel::Actions))
        );
        save(&places.store, &places.seals, RecordLevel::Prompts).unwrap();
        plant(&places.store, RecordLevel::Actions);
        assert_eq!(
            standing_in(&places.store, &places.seals),
            standing(RecordLevel::Prompts, Some(RecordLevel::Actions))
        );
    }

    /// The user's sealed choice holds where its entry is deleted or
    /// rewritten, and while the vault is locked later in the run. Fails
    /// where the kind keeps no content in its seal, or where it is not
    /// among what a run remembers.
    #[test]
    fn the_sealed_choice_holds_where_its_entry_is_gone_or_the_vault_is_locked() {
        let places = places(MemorySeals::open());
        save(&places.store, &places.seals, RecordLevel::Off).unwrap();
        let listing = places.store.list::<Value>(LEVEL_KIND).unwrap();
        let id = listing.live().next().unwrap().id.clone();
        // Rewritten outside the window.
        places
            .store
            .put(
                LEVEL_KIND,
                &id,
                &LevelValue {
                    level: RecordLevel::Prompts,
                },
            )
            .unwrap();
        assert_eq!(
            standing_in(&places.store, &places.seals),
            standing(RecordLevel::Off, Some(RecordLevel::Prompts))
        );
        // Deleted outside the window.
        places.store.delete(LEVEL_KIND, &id).unwrap();
        assert_eq!(
            standing_in(&places.store, &places.seals),
            standing(RecordLevel::Off, None)
        );
        // Locked later in the run: what was last read of the seals holds.
        places.vault.lock();
        assert_eq!(
            standing_in(&places.store, &places.seals),
            standing(RecordLevel::Off, None)
        );
    }

    /// Without a vault entries count as stored, as before seals; and the
    /// user's choice is the one entry of the kind afterwards.
    #[test]
    fn without_a_vault_the_stored_level_holds_and_a_choice_leaves_one_entry() {
        let places = places(MemorySeals::not_set_up());
        assert_eq!(
            standing_in(&places.store, &places.seals),
            Standing::default()
        );
        plant(&places.store, RecordLevel::Off);
        plant(&places.store, RecordLevel::Prompts);
        save(&places.store, &places.seals, RecordLevel::Off).unwrap();
        assert_eq!(
            standing_in(&places.store, &places.seals),
            standing(RecordLevel::Off, None)
        );
        let listing = places.store.list::<Value>(LEVEL_KIND).unwrap();
        assert_eq!(listing.live().count(), 1);
    }

    /// Finding SO-5: whoever reads the level by the place gets the sealed
    /// choice, not the newest file, and the default where the place cannot
    /// be used. Fails where `holds_in` reads the store without its seals.
    #[test]
    fn the_level_by_the_place_is_the_sealed_one() {
        let vault = MemorySeals::open();
        let directory = tempfile::tempdir().unwrap();
        let place = DataPlace::of_embedded(Some(directory.path()));
        let DataPlace::Open(store) = &place else {
            panic!("the store opens");
        };
        let seals = Seals::new(vault);
        save(store, &seals, RecordLevel::Actions).unwrap();
        // Planted with a time far ahead of any clock.
        let planted = serde_json::json!({
            "id": "0123456789abcdef0123456789abcdef",
            "modified": 99_999_999_999_999_u64,
            "device": store.device(),
            "deleted": null,
            "value": {"level": "off"},
        });
        let file = directory
            .path()
            .join(LEVEL_KIND)
            .join("0123456789abcdef0123456789abcdef.json");
        std::fs::write(file, serde_json::to_vec(&planted).unwrap()).unwrap();
        assert_eq!(crate::record::local_level_in(store), RecordLevel::Off);
        assert_eq!(
            holds_in(&place, &seals),
            standing(RecordLevel::Actions, Some(RecordLevel::Off))
        );
        assert_eq!(Local::of(&place, &seals).get().level, RecordLevel::Actions);
        // No place, and a place that cannot be used: the default.
        let none = DataPlace::of_embedded(None);
        assert_eq!(holds_in(&none, &seals), Standing::default());
        let unusable = DataPlace::of_program(None);
        assert_eq!(holds_in(&unusable, &seals), Standing::default());
    }

    /// A choice made while the vault is locked holds for the run, and is
    /// the user's once the vault opened in that run.
    #[test]
    fn a_choice_made_while_the_vault_is_locked_is_sealed_at_its_opening() {
        let places = places(MemorySeals::open());
        // The seals were read once, then the vault locked.
        assert!(matches!(places.seals.reading(), Reading::Open(_)));
        places.vault.lock();
        save(&places.store, &places.seals, RecordLevel::Off).unwrap();
        let local = Local::default();
        local.chosen(RecordLevel::Off);
        assert_eq!(local.get(), standing(RecordLevel::Off, None));
        places.vault.unlock();
        local.after_opening(Some(&places.store), &places.seals);
        assert_eq!(local.get(), standing(RecordLevel::Off, None));
    }
}
