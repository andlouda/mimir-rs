//! What the user restricted in a session no open pane shows (`docs/SPEC.md`,
//! "Eine Einschränkung endet nur durch deinen Klick"): the page "AI" lists
//! it, and one action lifts it.
//!
//! A highest level and a choice of sets outlive their pane (decision 18 of 25
//! December 2026). For a session on a host nobody can say for certain that it
//! is gone, so nothing ends them there but the user, and without a pane there
//! was nothing to click on: they stayed for good, and each took one of the
//! places for seals (finding M-4 of the review of 26 December 2026).

use std::collections::{BTreeMap, BTreeSet};

use mimir_proto::control::Level;

use super::levels::{read_levels, LevelValue, SessionPlace};
use super::limits::restricted;
use super::sets::PaneSetsValue;
use super::{called, live_value, Clicked, Gate, VoidReason, PANE_LEVEL_KIND};
use crate::audit::AuditEntry;
use crate::seal::Reading;
use crate::sets::{PANE_SETS_KIND, SET_KIND};
use crate::store::Store;

/// The word of the log for a restriction the user lifted on the page "AI".
pub const LIMITS_LIFTED: &str = "session_limits_lifted";

/// What holds for one session without an open pane.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeptLimit {
    /// The profile of its host; `None` on this machine.
    pub profile: Option<String>,
    /// What that profile is called, or its id where there is none any more.
    /// Read from a file: data.
    pub host: Option<String>,
    /// The name of the session. Data.
    pub session: String,
    /// The highest level, if the user chose one.
    pub highest: Option<Level>,
    /// The sets that are on by the user's choice, each by its id with its
    /// name; `None` if they made no choice there.
    pub sets: Option<Vec<(String, Option<String>)>>,
}

impl KeptLimit {
    fn place(&self) -> SessionPlace {
        SessionPlace {
            profile: self.profile.clone(),
            session: self.session.clone(),
        }
    }
}

/// The choice of sets for each session. One that does not count, and two for
/// one session, switch nothing on.
fn choices(store: &Store, reading: &Reading) -> BTreeMap<SessionPlace, BTreeSet<String>> {
    let mut found: BTreeMap<SessionPlace, BTreeSet<String>> = BTreeMap::new();
    let mut add = |value: PaneSetsValue, counts: bool| {
        let place = SessionPlace {
            profile: value.profile,
            session: value.session,
        };
        let sets = if counts { value.sets } else { BTreeSet::new() };
        found
            .entry(place)
            .and_modify(BTreeSet::clear)
            .or_insert(sets);
    };
    let mut live = BTreeSet::new();
    for read in reading.entries(store, PANE_SETS_KIND).unwrap_or_default() {
        if let Some(value) = read.shown_as::<PaneSetsValue>() {
            if read.counts() {
                live.insert(read.id().to_owned());
            }
            add(value, read.counts());
        }
    }
    if let Reading::Open(opened) = reading {
        for (id, value) in opened.kept(PANE_SETS_KIND) {
            if let (false, Ok(value)) = (live.contains(&id), serde_json::from_value(value)) {
                add(value, false);
            }
        }
    }
    found
}

impl Gate {
    /// Every session no open pane shows that has a highest level or a choice
    /// of sets, sorted. Empty while the seals cannot be checked: nothing
    /// could be lifted then.
    pub fn kept_limits(&self) -> Vec<KeptLimit> {
        let Some(store) = self.store() else {
            return Vec::new();
        };
        let seals = self.seals();
        let reading = seals.reading();
        if matches!(reading, Reading::Withheld(_)) {
            return Vec::new();
        }
        let open: BTreeSet<SessionPlace> = self.state().places.values().cloned().collect();
        let mut found: BTreeMap<SessionPlace, (Option<Level>, Option<BTreeSet<String>>)> =
            BTreeMap::new();
        for level in read_levels(&store, &seals).known {
            let place = SessionPlace {
                profile: level.profile,
                session: level.session,
            };
            let highest = &mut found.entry(place).or_default().0;
            *highest = Some(highest.map_or(level.highest, |known| known.min(level.highest)));
        }
        for (place, sets) in choices(&store, &reading) {
            found.entry(place).or_default().1 = Some(sets);
        }
        // What the register keeps of it holds beside the entries.
        for kept in self.kept_registers() {
            for (place, highest, sets) in restricted(&kept) {
                let known = found.entry(place).or_default();
                known.0 = known.0.into_iter().chain(highest).min();
                known.1 = match (known.1.take(), sets) {
                    (Some(chosen), Some(most)) => {
                        Some(chosen.intersection(most).cloned().collect())
                    }
                    (None, Some(most)) => Some(most.clone()),
                    (chosen, None) => chosen,
                };
            }
        }
        let named = |id: String| {
            let name = live_value(&store, SET_KIND, &id)
                .and_then(|set| Some(set.get("name")?.as_str()?.to_owned()));
            (id, name)
        };
        found
            .into_iter()
            .filter(|(place, _)| !open.contains(place))
            .map(|(place, (highest, sets))| KeptLimit {
                host: place.profile.as_deref().map(|id| called(&store, id)),
                profile: place.profile,
                session: place.session,
                highest,
                sets: sets.map(|sets| sets.into_iter().map(named).collect()),
            })
            .collect()
    }

    /// Lifts what is kept for a session as the page showed it: its highest
    /// level and its choice of sets, with their seals. That gives, so it is
    /// logged first, needs the vault open where there is one, and is done
    /// only while exactly this is still kept, no pane shows the session, and
    /// the user took nothing away since `clicked`. Only the window calls
    /// this; there is no tool for it. `false` if something of it is left.
    pub fn lift_kept_limit(&self, clicked: Clicked, shown: &KeptLimit) -> bool {
        let Some(store) = self.store() else {
            return self.no_yes(VoidReason::NoPlace);
        };
        if self.yes_waits_for_vault() {
            return false;
        }
        let _turn = self.switching();
        let still = || self.kept_limits().contains(shown) || self.no_yes(VoidReason::Changed);
        if !still() {
            return false;
        }
        let entry = AuditEntry {
            profile: shown.profile.clone(),
            pane: None,
            ..self.pane_entry(0, LIMITS_LIFTED)
        };
        if !self.is_logged(self.audit.record(&entry)) {
            return false;
        }
        let place = shown.place();
        // The register last: it holds the session down until then, also where
        // the run breaks off.
        let lifted = self.gives_whole(clicked.seen, |yes| {
            if !still() {
                return false;
            }
            let entries = || {
                let seals = self.seals();
                let levels = read_levels(&store, &seals);
                let sets = choices(&store, &seals.reading()).remove(&place);
                (levels, sets)
            };
            let (levels, sets) = entries();
            let highest = levels.known_for(&place);
            // Only what is there now ends, and no word of a "no" that comes
            // meanwhile without the turn.
            let of_this_session = |sets: &PaneSetsValue| {
                sets.profile == place.profile && sets.session == place.session
            };
            let ended = self.choice_ids(&store, of_this_session);
            for id in self.levels_sealed_for_others(&store, &place) {
                let _ = store.delete(PANE_LEVEL_KIND, &id);
            }
            let ids: Vec<String> =
                self.level_ids_where(&store, |level: &LevelValue| level.is_for(&place));
            for id in ids {
                self.end_level(&store, &id);
            }
            self.end_pane_sets(&store, |id, sets| {
                ended.contains(id) && of_this_session(sets)
            });
            let (left, left_sets) = entries();
            let is_gone =
                left_sets.is_none() && !left.known.iter().any(|level| level.is_for(&place));
            if is_gone && self.lift_session(&place, yes) {
                return !self.kept_limits().iter().any(|kept| kept.place() == place);
            }
            // Not done: whatever went is in the register, as strict as it was.
            if let Some(highest) = highest {
                self.restrict_level(&place, highest);
            }
            if let Some(sets) = &sets {
                self.restrict_sets_at(&place, sets);
            }
            false
        });
        if !lifted {
            // Where nothing before it said why: an entry or its seal is left.
            self.seal_is_missing();
        }
        self.ring();
        lifted
    }
}
