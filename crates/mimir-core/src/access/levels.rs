//! The highest level of a pane (`docs/SPEC.md`, "Höchste Stufe je Pane"):
//! where it is known from, and the user's clicks that lower and raise it.
//!
//! With a vault the register alone says it ([`crate::limits`]; step 5 of
//! `target/m2/restrict/BUILD-PLAN.md`). A file can only add to it: an entry
//! of [`PANE_LEVEL_KIND`] beside the register is a note that makes the level
//! lower, whoever wrote it, until it is taken in or the user takes it away.
//! What an entry of before the register says, and its seal, stays on the
//! disk until the user raises that very session, and decides nothing.
//! Without a vault the entries are all there is.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use mimir_proto::control::Level;
use serde::Serialize;

use super::at_click::Seen;
use super::limits::{place_of, says_once_given};
use super::{live_value, Begun, Gate, Taken, UserChange, Yes, PANE_LEVEL_KIND};
use crate::audit::is_profile_id;
use crate::limits::Limits;
use crate::seal::limits::{InForce, Registers};
use crate::seal::{self, Reading, Seals};
use crate::store::Store;

/// The session a pane shows, by the profile of its host (`None` on this
/// machine) and its name: what the highest level of a pane is kept for
/// ([`Gate::set_pane_place`]). Without when it was made, which the host says
/// and only later: a new session under the name keeps the lower level.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct SessionPlace {
    pub(super) profile: Option<String>,
    pub(super) session: String,
}

impl SessionPlace {
    /// `None` for a name Mimir gives no session: it could not be read back.
    pub(super) fn sound(profile: Option<String>, session: String) -> Option<Self> {
        let sound = profile.as_deref().is_none_or(is_profile_id)
            && crate::tmux::check_session(&session).is_ok();
        sound.then_some(Self { profile, session })
    }
}

/// What an entry of kind [`PANE_LEVEL_KIND`] holds. No secret.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct LevelValue {
    /// `null` for a session on this machine.
    pub(super) profile: Option<String>,
    pub(super) session: String,
    /// The number of the highest level, 1 to 4.
    pub(super) highest: Level,
}

impl LevelValue {
    pub(super) fn of(place: &SessionPlace, highest: Level) -> Self {
        Self {
            profile: place.profile.clone(),
            session: place.session.clone(),
            highest,
        }
    }

    /// The level an entry holds. Read leniently, for it only takes rights
    /// away: a session that can be told with a level that cannot has level
    /// 1. `None` if it cannot be told which session it is for.
    pub(super) fn read(value: &serde_json::Value) -> Option<Self> {
        let profile = match value.get("profile") {
            None | Some(serde_json::Value::Null) => None,
            Some(serde_json::Value::String(id)) if is_profile_id(id) => Some(id.clone()),
            Some(_) => return None,
        };
        let session = value.get("session")?.as_str()?;
        crate::tmux::check_session(session).ok()?;
        let highest = value
            .get("highest")
            .and_then(|level| serde_json::from_value(level.clone()).ok())
            .unwrap_or(Level::Read);
        Some(Self {
            profile,
            session: session.to_owned(),
            highest,
        })
    }

    /// Whether this is the very level the register says of the session.
    pub(super) fn is_said_by(&self, register: &Limits) -> bool {
        let place = SessionPlace {
            profile: self.profile.clone(),
            session: self.session.clone(),
        };
        register.level_at_most(&place_of(&place)) == Some(self.highest)
    }

    pub(super) fn is_for(&self, place: &SessionPlace) -> bool {
        self.profile == place.profile && self.session == place.session
    }
}

/// What is known of the levels of panes ([`read_levels`]).
pub(super) struct LevelReading {
    /// The registers say the level the user chose, and an entry can only
    /// make it lower. One that does not read is asked by whoever decides
    /// ([`Registers::most`]).
    pub(super) registers: Registers,
    /// Every level an entry says, and while there is no register each one a
    /// seal of before keeps.
    pub(super) known: Vec<LevelValue>,
    /// The ids of entries that do not say whose level they hold, and that
    /// no seal says it of.
    unreadable: Vec<String>,
    /// The entries cannot be listed at all.
    blind: bool,
    /// Neither the register nor the seals were read in this run: a level that
    /// was given cannot be told.
    untold: bool,
}

impl LevelReading {
    /// The highest level of a pane that shows this session. `older`: the
    /// session may be from before this run, so it may have had a level.
    /// What cannot be told is level 1, never more.
    fn highest(&self, place: &SessionPlace, older: bool) -> Level {
        if self.blind || !self.unreadable.is_empty() || (self.untold && older) {
            return Level::Read;
        }
        self.known_for(place).unwrap_or(Level::Run)
    }

    /// The lowest level that is known for this session.
    pub(super) fn known_for(&self, place: &SessionPlace) -> Option<Level> {
        self.known
            .iter()
            .filter(|level| level.is_for(place))
            .map(|level| level.highest)
            .chain(self.registers.said(&place_of(place)))
            .min()
    }
}

/// The one reading of the levels of panes. With a vault the register says
/// them ([`crate::limits`]), and what an entry says beside it is a note: it
/// can only make a level lower. Without one the entries say them.
///
/// A seal over an entry says nothing here any more, except before the first
/// opening has made the register.
pub(super) fn read_levels(store: &Store, seals: &Seals) -> LevelReading {
    let registers = seals.registers();
    let reading = seals.reading();
    // The entries whose words a seal of before keeps: one of them that does
    // not say whose it is any more holds nobody back, its level is known.
    let sealed = match &reading {
        Reading::Open(opened) => Some(opened.kept(PANE_LEVEL_KIND)),
        Reading::Unsealed | Reading::Held(_) => Some(Vec::new()),
        Reading::Withheld(_) => seals.remembered_of(PANE_LEVEL_KIND),
    };
    let untold = registers.vault == InForce::Nothing && !registers.told;
    let sealed = sealed.unwrap_or_default();
    let is_sealed = |id: &str| sealed.iter().any(|(known, _)| known == id);
    let mut known = Vec::new();
    let mut unreadable = Vec::new();
    let mut blind = false;
    match store.list::<serde_json::Value>(PANE_LEVEL_KIND) {
        Ok(listing) => {
            for entry in listing.live() {
                match entry.value.as_ref().and_then(LevelValue::read) {
                    Some(level) => known.push(level),
                    None if is_sealed(&entry.id) => {}
                    None => unreadable.push(entry.id.clone()),
                }
            }
            for damaged in &listing.damaged {
                // A file whose name is no id is none that Mimir wrote.
                let id = damaged.file.file_stem().and_then(|stem| stem.to_str());
                if let Some(id) = id.filter(|id| is_profile_id(id) && !is_sealed(id)) {
                    unreadable.push(id.to_owned());
                }
            }
        }
        Err(_) => blind = true,
    }
    if !matches!(registers.vault, InForce::Is(_)) {
        let sealed = sealed.iter();
        known.extend(sealed.filter_map(|(_, value)| LevelValue::read(value)));
    }
    LevelReading {
        registers,
        known,
        unreadable,
        blind,
        untold,
    }
}

/// What the audit log calls the user giving a pane this highest level
/// (`crate::audit::PANE_ACTIONS`).
fn level_word(highest: Level) -> &'static str {
    match highest {
        Level::Read => "pane_level_read",
        Level::Navigate => "pane_level_navigate",
        Level::Write => "pane_level_write",
        Level::Run => "pane_level_all",
    }
}

/// A higher level the user gives the session of a pane.
#[derive(Clone, Copy)]
struct Raise<'a> {
    pane: u64,
    place: &'a SessionPlace,
    /// The level they saw it at.
    from: Level,
    highest: Level,
    seen: Seen,
}

impl Gate {
    /// Notes which session a pane shows, by the profile of its host (`None`
    /// on this machine) and its name, as soon as the window knows it. From
    /// now on the highest level kept for that session is the pane's: a pane
    /// that comes back is never without it, not even until the host has
    /// said when the session was made ([`Gate::set_pane_session`]).
    ///
    /// Only the window calls this, before the pane is reported to anybody.
    pub fn set_pane_place(&self, pane: u64, profile: Option<String>, session: String) {
        let Some(place) = SessionPlace::sound(profile, session) else {
            return;
        };
        let _turn = self.switching();
        let (early, store) = {
            let mut state = self.state();
            if state.closed.contains(&pane) {
                return;
            }
            state.places.insert(pane, place.clone());
            (
                state.own_levels.get(&pane).copied(),
                state.hosts.as_ref().map(|(store, _)| store.clone()),
            )
        };
        // Given before the session was known: kept from now on, and never
        // in the place of a lower one the session has already.
        if let (Some(early), Some(store)) = (early, store) {
            let _kept = self.kept_turn();
            if self.level_at_most(&store, &place, early) {
                self.state().own_levels.remove(&pane);
            }
        }
    }

    /// The panes with a highest level of their own that is lower than
    /// [`Level::Run`], as it holds right now. Every other pane has what the
    /// switches of the levels say; so has none of these more than that.
    ///
    /// A level the user has just lowered holds, also while that is not
    /// written down yet ([`Gate::begin`]).
    pub fn pane_levels(&self) -> BTreeMap<u64, Level> {
        let mut levels = self.pane_levels_as_written();
        for taken in self.state().taken.values() {
            if let Taken::Level(pane, highest) = taken {
                let level = levels.entry(*pane).or_insert(*highest);
                *level = (*level).min(*highest);
            }
        }
        levels.retain(|_, level| *level < Level::Run);
        levels
    }

    pub(super) fn level_as_written(&self, pane: u64) -> Level {
        self.pane_levels_as_written()
            .get(&pane)
            .copied()
            .unwrap_or(Level::Run)
    }

    fn pane_levels_as_written(&self) -> BTreeMap<u64, Level> {
        let (mut levels, places, sessions, store) = {
            let state = self.state();
            (
                state.own_levels.clone(),
                state.places.clone(),
                state.sessions.clone(),
                state.hosts.as_ref().map(|(store, _)| store.clone()),
            )
        };
        // One look at the registers for all of it.
        let store = store.filter(|_| !places.is_empty());
        let reading = store.map(|store| read_levels(&store, &self.seals()));
        let alone = reading.is_none().then(|| self.seals().registers());
        for (pane, place) in places {
            let highest = match (&reading, &alone) {
                (Some(reading), _) => {
                    let older = sessions
                        .get(&pane)
                        .is_none_or(|session| session.created.saturating_mul(1_000) < self.began);
                    let most = reading.registers.most(&place_of(&place));
                    reading.highest(&place, older).min(most)
                }
                (None, Some(registers)) => registers.most(&place_of(&place)),
                (None, None) => Level::Run,
            };
            let level = levels.entry(pane).or_insert(highest);
            *level = (*level).min(highest);
        }
        levels.retain(|_, level| *level < Level::Run);
        levels
    }

    /// The highest level a client may use in this pane, whatever the
    /// switches of the levels say; [`Level::Run`] where the pane has none of
    /// its own.
    pub fn pane_level(&self, pane: u64) -> Level {
        // The levels that are kept cannot be read (`place`).
        if self.caps_every_pane() {
            return Level::Read;
        }
        self.pane_levels().get(&pane).copied().unwrap_or(Level::Run)
    }

    /// Gives a pane this highest level, as the user chose it on the page
    /// "AI"; [`Level::Run`] takes its own level away. `true` if the pane has
    /// exactly this level afterwards. Holds from the next check on, also
    /// for a call whose question stands. Only the window calls this: there
    /// is no tool for it, and there must never be one.
    ///
    /// Lowering always holds, also while the vault is locked (a note keeps it
    /// until the next opening) and where nothing can be written (then for
    /// this run). Raising gives a right: while the vault
    /// cannot be opened for seals ([`Gate::rights_wait_for_vault`]) nothing
    /// changes, and none is raised without its entry in the log.
    pub fn set_pane_level(&self, pane: u64, highest: Level) -> bool {
        self.finish(self.begin(UserChange::PaneLevel { pane, highest }))
    }

    /// What is left of a change of the level of a pane after its click:
    /// the log, and the write itself where it raises the level. What the
    /// pane had before is what the click found ([`Click`]): lowered, it is
    /// on the disk already.
    pub(super) fn finish_pane_level(&self, pane: u64, highest: Level, begun: &Begun) -> bool {
        let _turn = self.switching();
        let before = begun.click.level_before.unwrap_or(Level::Run);
        let raises = highest > before;
        if raises && self.rights_wait_for_vault() {
            return false;
        }
        let (closed, place, store) = {
            let state = self.state();
            (
                state.closed.contains(&pane),
                state.places.get(&pane).cloned(),
                state.hosts.as_ref().map(|(store, _)| store.clone()),
            )
        };
        if closed {
            return false;
        }
        if raises
            && self
                .audit
                .record(&self.pane_entry(pane, level_word(highest)))
                .is_err()
        {
            return false;
        }
        let kept_on_disk = place.is_some() && store.is_some();
        let kept = match (place, store) {
            // Raising gives: written only if the user took nothing away
            // since ([`Gate::gives`]), and from the level they saw.
            (Some(place), Some(store)) if raises => {
                let raise = Raise {
                    pane,
                    place: &place,
                    from: begun.click.asked_from.unwrap_or(before),
                    highest,
                    seen: begun.seen,
                };
                self.settle_unreadable_levels(&store, &raise)
                    .is_some_and(|from| self.raise_level(&store, &Raise { from, ..raise }))
            }
            // The highest level, and it had no other: nothing is kept.
            (Some(_), Some(_)) if highest == Level::Run => true,
            // Lowered, or as it was: the click wrote it, and here only
            // what it could not.
            (Some(place), Some(store)) => {
                let _kept = self.kept_turn();
                self.level_at_most(&store, &place, highest)
            }
            // For this run only.
            _ => false,
        };
        let remember = || {
            let mut state = self.state();
            if kept || highest == Level::Run {
                state.own_levels.remove(&pane);
            } else {
                state.own_levels.insert(pane, highest);
            }
        };
        if !raises || kept {
            remember();
        } else if !kept_on_disk {
            // Raised for this run only: no more than one that is kept, if
            // the user took anything away since. One that should have been
            // kept and was not is no raise at all: what this run remembers
            // of the pane stays.
            let _ = self.gives(begun.seen, |_| remember());
        }
        let now = self.level_as_written(pane);
        // What holds is what the log says last.
        let unsaid = if raises {
            now != highest
        } else {
            now != before
        };
        if unsaid {
            self.note_level(pane, now);
        }
        now == highest
    }

    /// The ids of the entries of the level of this session, and of the seals
    /// a Mimir before the register made over them.
    fn level_ids(&self, store: &Store, place: &SessionPlace) -> Vec<String> {
        self.level_ids_where(store, |level| level.is_for(place))
    }

    /// Takes entries away that name this session while their seal was made
    /// for another one: the user raises the level of this session, and what
    /// the seal keeps for the other holds on. Called where a level is given.
    pub(super) fn free_from_other_levels(&self, store: &Store, place: &SessionPlace) {
        let Reading::Open(opened) = self.seals().reading() else {
            return;
        };
        let Ok(listing) = store.list::<serde_json::Value>(PANE_LEVEL_KIND) else {
            return;
        };
        for entry in listing.live() {
            let of_other = entry.value.as_ref().is_some_and(|value| {
                LevelValue::read(value).is_some_and(|level| level.is_for(place))
                    && opened.seals_other_session(PANE_LEVEL_KIND, &entry.id, value)
            });
            if of_other {
                let _ = store.delete(PANE_LEVEL_KIND, &entry.id);
            }
        }
    }

    /// The ids of the entries and seals of the levels `wanted` names. An
    /// entry whose seal was made for another session is not among them: what
    /// is done to these ids is done to their seals.
    pub(super) fn level_ids_where(
        &self,
        store: &Store,
        wanted: impl Fn(&LevelValue) -> bool,
    ) -> Vec<String> {
        let seals = self.seals();
        let mut found: Vec<(String, serde_json::Value)> = store
            .list::<serde_json::Value>(PANE_LEVEL_KIND)
            .map(|listing| {
                listing
                    .live()
                    .filter_map(|entry| Some((entry.id.clone(), entry.value.clone()?)))
                    .collect()
            })
            .unwrap_or_default();
        let kept = match seals.reading() {
            Reading::Open(opened) => opened.kept(PANE_LEVEL_KIND),
            _ => seals.remembered_of(PANE_LEVEL_KIND).unwrap_or_default(),
        };
        found.retain(|(id, value)| {
            !kept.iter().any(|(known, sealed)| {
                known == id && !seal::same_session(PANE_LEVEL_KIND, sealed, value)
            })
        });
        found.extend(kept);
        let mut ids: Vec<String> = found
            .into_iter()
            .filter(|(_, value)| LevelValue::read(value).is_some_and(|level| wanted(&level)))
            .map(|(id, _)| id)
            .collect();
        ids.sort();
        ids.dedup();
        ids
    }

    /// Makes sure that this session has no more than `highest`. Never raises
    /// what holds, so it needs no word of the log and no open vault. `false`
    /// if it is kept nowhere: then only this run knows it.
    ///
    /// With an open vault the register keeps it, and no entry is needed.
    /// Where the vault does not take it (locked, refused, or no room for one
    /// more session) an entry does, as a note that the next opening takes in
    /// ([`Gate::take_in_level_notes`]). Locked or refused, the register beside
    /// the vault says it as well ([`crate::seal::beside`]): whoever takes one
    /// of the two away lifts nothing. Without a vault the entry is all there
    /// is, unless one ended here. Called with the turn at the disk ([`Gate::kept_turn`]).
    pub(super) fn level_at_most(
        &self,
        store: &Arc<Store>,
        place: &SessionPlace,
        highest: Level,
    ) -> bool {
        self.restrict_level(place, highest);
        if self.register_has(place, highest) {
            return true;
        }
        let ids = self.level_ids(store, place);
        let lower_already = ids.iter().any(|id| {
            live_value(store, PANE_LEVEL_KIND, id)
                .as_ref()
                .and_then(LevelValue::read)
                .is_some_and(|level| level.is_for(place) && level.highest <= highest)
        });
        // Kept lower by something that is no entry: a seal of before whose
        // file is gone must not get this level written over it (finding E3 of
        // the review of 24 December 2026).
        let lower_holds = read_levels(store, &self.seals())
            .known_for(place)
            .is_some_and(|known| known < highest);
        if lower_already || lower_holds {
            return true;
        }
        let id = match ids.first().cloned().map_or_else(Store::new_id, Ok) {
            Ok(id) => id,
            Err(_) => return false,
        };
        let value = LevelValue::of(place, highest);
        if store.put(PANE_LEVEL_KIND, &id, &value).is_err() {
            // An open vault keeps it without its entry, until the register is
            // made from its seals.
            return self.kept_by_entries()
                && matches!(self.seals().reading(), Reading::Open(_))
                && self.seal_no(PANE_LEVEL_KIND, &id, &value);
        }
        if self.kept_by_entries() {
            let _ = self.sealed_now_or_at_opening(store, PANE_LEVEL_KIND, &id, &value);
        }
        for other in ids.iter().filter(|other| **other != id) {
            self.end_level(store, other);
        }
        true
    }

    /// Whether the entries are where a level is kept: without a vault, and
    /// while an open one has no register yet, until the first settling has
    /// made it ([`Gate::settle_seals`]) or because the vault takes no write.
    /// So it is as well while a locked vault never said in this run whether
    /// there is one: the opening knows, and makes the seal only if there is
    /// none. An entry the user's click writes then gets its seal, or the note that
    /// stands for one without a vault; what the seals say is what the register
    /// is made from.
    fn kept_by_entries(&self) -> bool {
        self.seals().limits() == InForce::Nothing
    }

    /// Whether the register of an open vault itself says that this session
    /// has no more than `highest`.
    fn register_has(&self, place: &SessionPlace, highest: Level) -> bool {
        let seals = self.seals();
        matches!(seals.reading(), Reading::Open(_))
            && matches!(seals.limits(), InForce::Is(kept)
                if kept
                    .level_at_most(&place_of(place))
                    .is_some_and(|kept| kept <= highest))
    }

    /// Gives a session a higher level than it had, as the user clicked it:
    /// every entry and seal of before that says less goes, or says the new
    /// level where there is no vault, and the register is lifted. `false` if it
    /// is not so afterwards, also because the user took something away since
    /// ([`Gate::gives`]) or the level is not the one they saw any more; then
    /// what held holds on. Called with the turn at the switches.
    ///
    /// The register comes last: until then it holds the session down, also if
    /// the run breaks off.
    fn raise_level(&self, store: &Arc<Store>, raise: &Raise<'_>) -> bool {
        let Raise { place, highest, .. } = *raise;
        self.gives_whole(raise.seen, |yes| {
            if self.level_as_written(raise.pane) != raise.from {
                return false;
            }
            let before = read_levels(store, &self.seals()).known_for(place);
            let ids = self.level_ids(store, place);
            let were: Vec<(String, serde_json::Value)> = ids
                .iter()
                .filter_map(|id| Some((id.clone(), live_value(store, PANE_LEVEL_KIND, id)?)))
                .collect();
            // The entry that is to say it, where the register will not: there
            // is none, or it has no room for one more session.
            let by_register = self.register_would_say(place, highest);
            let own = if highest == Level::Run || by_register {
                None
            } else {
                let id = ids.first().cloned().map_or_else(Store::new_id, Ok);
                let raised = serde_json::to_value(LevelValue::of(place, highest));
                match (id, raised) {
                    (Ok(id), Ok(raised)) => Some((id, raised)),
                    _ => return false,
                }
            };
            let entries_say_it = || {
                let written = own.as_ref().is_none_or(|(id, raised)| {
                    if self.kept_by_entries() {
                        self.put_yes(yes, store, PANE_LEVEL_KIND, id, raised)
                    } else {
                        self.place_yes(yes, store, PANE_LEVEL_KIND, id, raised)
                    }
                });
                // The seal first, so that a level never ends while its seal
                // stands.
                let own = own.as_ref().map(|(id, _)| id);
                let mut others = ids.iter().filter(|id| Some(*id) != own);
                written
                    && others.all(|id| {
                        self.seals().unseal(PANE_LEVEL_KIND, id)
                            && self.end_yes(yes, store, PANE_LEVEL_KIND, id)
                    })
            };
            let done = entries_say_it()
                && self.lift_level(place, highest, yes)
                && (!by_register || highest == Level::Run || self.register_has(place, highest));
            if done {
                self.free_from_other_levels(store, place);
                return true;
            }
            self.put_levels_back(store, &were, own.as_ref());
            // The registers as well, so that nobody lifts it by taking a file.
            if let Some(before) = before.filter(|_| !were.is_empty() || own.is_some()) {
                self.restrict_level(place, before);
            }
            false
        })
    }

    /// Whether the register of an open vault will say `highest` of this session
    /// once that is given: not where it has no room for one more.
    fn register_would_say(&self, place: &SessionPlace, highest: Level) -> bool {
        let seals = self.seals();
        let InForce::Is(kept) = seals.limits() else {
            return false;
        };
        matches!(seals.reading(), Reading::Open(_)) && says_once_given(&kept, place, highest)
    }

    /// A raise was not done after all: the entries it changed are there again
    /// as they were, and the one it made (`own`, with what it wrote there) goes.
    /// One that says something else by now is a "no" that came since, or was
    /// never changed, and is left alone.
    fn put_levels_back(
        &self,
        store: &Arc<Store>,
        were: &[(String, serde_json::Value)],
        own: Option<&(String, serde_json::Value)>,
    ) {
        let is_raised = |id: &String, there: &Option<serde_json::Value>| {
            own.is_some_and(|(own, raised)| own == id && there.as_ref() == Some(raised))
        };
        if let Some((own, _)) = own.filter(|(own, _)| were.iter().all(|(id, _)| id != own)) {
            let there = live_value(store, PANE_LEVEL_KIND, own);
            if there.is_none() || is_raised(own, &there) {
                self.end_level(store, own);
            }
        }
        for (id, value) in were {
            let there = live_value(store, PANE_LEVEL_KIND, id);
            if there.is_some() && !is_raised(id, &there) {
                continue;
            }
            if store.put(PANE_LEVEL_KIND, id, value).is_ok() && self.kept_by_entries() {
                let _ = self.seal_no(PANE_LEVEL_KIND, id, value);
            }
        }
    }

    /// Takes the notes of levels into the register, at every opening of the
    /// vault: what the user clicked while it was locked, and what any file
    /// says that names a session the register or an open pane knows. Another
    /// one holds as a note and is listed on the page "AI": planted files must
    /// not fill the register. With `tidy` a note that is in it goes, unless a
    /// seal of before stands for it: those stay as they are.
    pub(super) fn take_in_level_notes(&self, store: &Store, tidy: bool) {
        let seals = self.seals();
        let (InForce::Is(kept), Reading::Open(opened)) = (seals.limits(), seals.reading()) else {
            return;
        };
        let open: BTreeSet<SessionPlace> = self.state().places.values().cloned().collect();
        let sealed = opened.sealed_ids(PANE_LEVEL_KIND);
        let Ok(listing) = store.list::<serde_json::Value>(PANE_LEVEL_KIND) else {
            return;
        };
        for entry in listing.live() {
            let Some(level) = entry.value.as_ref().and_then(LevelValue::read) else {
                continue;
            };
            let place = SessionPlace {
                profile: level.profile,
                session: level.session,
            };
            if !open.contains(&place) && !kept.names(&place_of(&place)) {
                continue;
            }
            self.take_in_level(&place, level.highest, !tidy);
            let taken = level.highest == Level::Run || self.register_has(&place, level.highest);
            if tidy && taken && !sealed.contains(&entry.id) {
                let _ = store.delete(PANE_LEVEL_KIND, &entry.id);
            }
        }
    }

    /// The user confirms on the page "AI" what a note says: it is their word
    /// from now on, in the register, or under a seal while there is none yet.
    /// `false` if the vault does not take it, and then the note holds on.
    pub(super) fn confirm_level_note(
        &self,
        store: &Store,
        id: &str,
        content: &serde_json::Value,
    ) -> bool {
        if self.kept_by_entries() {
            return self.seals().seal_written(PANE_LEVEL_KIND, id, content);
        }
        let Some(level) = LevelValue::read(content) else {
            return false;
        };
        let place = SessionPlace {
            profile: level.profile,
            session: level.session,
        };
        self.restrict_level(&place, level.highest);
        (level.highest == Level::Run || self.register_has(&place, level.highest))
            && store.delete(PANE_LEVEL_KIND, id).is_ok()
    }

    /// Ends one entry of [`PANE_LEVEL_KIND`] whose pane or session is gone:
    /// its seal goes now or at the next opening of the vault in this run.
    pub(super) fn end_level(&self, store: &Store, id: &str) {
        let seals = self.seals();
        // Locked since the start, only the entry says whose level it is:
        // whether its seal says the same is looked at when the vault opens.
        let untold = matches!(seals.reading(), Reading::Withheld(_))
            && seals.remembered_of(PANE_LEVEL_KIND).is_none();
        match live_value(store, PANE_LEVEL_KIND, id).filter(|_| untold) {
            Some(said) => seals.dropped_as(PANE_LEVEL_KIND, id, &said),
            None => seals.dropped(PANE_LEVEL_KIND, id),
        }
        // One that stays keeps a session of that name at a lower level.
        let _ = store.delete(PANE_LEVEL_KIND, id);
    }

    /// Ends every level `ends` names. Called with the turn at the switches.
    pub(super) fn end_levels(&self, store: &Store, ends: impl Fn(&LevelValue) -> bool) {
        for id in self.level_ids_where(store, ends) {
            self.end_level(store, &id);
        }
    }

    /// While an entry does not say whose level it holds, every pane with a
    /// known session is at level 1 ([`LevelReading::highest`]). When the
    /// user raises one of them, such entries go, and each open pane without a
    /// level that reads gets level 1 as its own, the raised one as well until
    /// its raise is done: the user raises one pane and never the others with it.
    /// The level the raise goes on from; `None` if that could not be done, if
    /// the level is not the one they saw any more, or if the user took something
    /// away since: such an entry holds back every session, not only those that
    /// are open.
    fn settle_unreadable_levels(&self, store: &Arc<Store>, raise: &Raise<'_>) -> Option<Level> {
        let reading = read_levels(store, &self.seals());
        if reading.blind {
            return None;
        }
        if reading.unreadable.is_empty() {
            return Some(raise.from);
        }
        let open: BTreeSet<SessionPlace> = self
            .state()
            .places
            .values()
            .filter(|place| reading.known_for(place).is_none())
            .cloned()
            .collect();
        let settle = || {
            let mut open = open.iter();
            self.level_as_written(raise.pane) == raise.from
                && open.all(|place| self.level_at_most(store, place, Level::Read))
                && reading.unreadable.iter().all(|id| {
                    self.seals().unseal(PANE_LEVEL_KIND, id)
                        && store.delete(PANE_LEVEL_KIND, id).is_ok()
                })
        };
        let settled = |_: Yes<'_>| settle().then(|| self.level_as_written(raise.pane));
        self.gives(raise.seen, settled).flatten()
    }

    /// Writes the highest level a pane has now into the log. It holds
    /// whether the entry can be written or not.
    fn note_level(&self, pane: u64, highest: Level) {
        let _ = self
            .audit
            .record(&self.pane_entry(pane, level_word(highest)));
    }
}
