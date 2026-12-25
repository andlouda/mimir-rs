//! The sets of approvals in the gate (`docs/SPEC.md`, "Freigabe-Sets";
//! [`crate::sets`] has their form).
//!
//! # What makes a command run unasked
//!
//! All of it, looked up anew for every call: the judge found a simple command
//! without a danger ([`Gate::permission_for`] asks for sets after everything
//! else); the pane is one a client reaches; a set is on in it; the set counts;
//! one of its rules covers the words. The entry in the log names the set and
//! the rule ([`crate::sets::allowed_by`]).
//!
//! # Which sets are on in a pane
//!
//! The user's own choice for the pane, or, where the user made none, those
//! the SSH profile of its host names (`SshProfile::approval_sets`). A choice
//! is an entry of its own ([`PANE_SETS_KIND`]) for the tmux session the pane
//! shows, like the switch for simple commands; an empty one is a choice, too.
//! It stands in the place of what the profile says and never beside it.
//!
//! # Closed in every doubt
//!
//! Sets, choices and profiles grant, so each counts only with its seal where
//! there is a vault, and nothing is on while the seals cannot be checked, not
//! even the set that comes with Mimir. A choice that is there and does not
//! count, one of an earlier session of the same name, and one whose seal
//! stands while its entry is gone all mean that nothing is on: never that the
//! profile decides again. An entry changed so that it names another session is
//! both at once: nothing is on in the session its seal was made for, nor in
//! the one it names now, and no change made for the other session drops that
//! seal ([`crate::seal::Opened::seals_other_session`]).
//!
//! Only the window calls the functions that change anything here: there is no
//! tool for one, and there must never be one.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use super::{Clicked, Gate, PaneSession, SessionPlace, Taken, Unconfirmed, UserChange};
use crate::audit::is_profile_id;
use crate::seal::{Reading, Verified};
use crate::sets::{
    self, is_set_id, review, ApprovalSet, SetRule, SetValue, MAX_PANE_SETS, MAX_SETS,
    PANE_SETS_KIND, REVIEW, SET_KIND,
};
use crate::store::Store;

mod taken;

/// The words of the log for what the user does with sets
/// (`crate::audit::SET_ACTIONS`, and `crate::audit::PANE_ACTIONS` for a
/// pane). Each entry says which set.
pub const SET_ON: &str = "approval_set_on";
pub const SET_OFF: &str = "approval_set_off";
pub const SET_SAVED: &str = "approval_set_saved";
pub const SET_REMOVED: &str = "approval_set_removed";
pub const SET_IMPORTED: &str = "approval_set_imported";
pub const SET_CONFIRMED: &str = "approval_set_confirmed";

/// A set the question before a command may put a rule into.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SetOffered {
    pub id: String,
    pub name: String,
}

/// A set as the page "AI" lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListedSet {
    pub set: ApprovalSet,
    /// Whether it allows what it says where it is on: not while its seal is
    /// missing or cannot be checked, nor before the user confirmed one that
    /// came from a file.
    pub counts: bool,
}

/// The sets that are on in a pane.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PaneSets {
    /// Their ids, sorted. Only sets that count.
    pub on: BTreeSet<String>,
    /// The SSH profile of its host says so; the user made no choice for the
    /// pane.
    pub by_profile: bool,
}

/// What an entry of kind [`PANE_SETS_KIND`] holds. No secret.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct PaneSetsValue {
    /// `null` for a session on this machine.
    pub(super) profile: Option<String>,
    pub(super) session: String,
    created: u64,
    pub(super) sets: BTreeSet<String>,
}

impl PaneSetsValue {
    fn of(session: &PaneSession, sets: &BTreeSet<String>) -> Self {
        Self {
            profile: session.profile.clone(),
            session: session.session.clone(),
            created: session.created,
            sets: sets.clone(),
        }
    }

    /// Whether it is one Mimir could have written.
    fn is_sound(&self) -> bool {
        self.created > 0
            && self.sets.len() <= MAX_PANE_SETS
            && self.sets.iter().all(|set| is_set_id(set))
            && self.profile.as_deref().is_none_or(is_profile_id)
            && crate::tmux::check_session(&self.session).is_ok()
    }

    fn names(&self, profile: Option<&str>, session: &str) -> bool {
        self.profile.as_deref() == profile && self.session == session
    }

    fn is_for(&self, session: &PaneSession) -> bool {
        self.names(session.profile.as_deref(), &session.session) && self.created == session.created
    }

    /// Whether this choice is one for the same session as `sealed` that
    /// switches nothing on that `sealed` does not: the one comparison by
    /// which a choice read from the disk may take the place of a sealed one
    /// (`super::lowered::is_no_more`).
    pub(super) fn is_no_more_than(&self, sealed: &Self) -> bool {
        self.is_sound()
            && self.profile == sealed.profile
            && self.session == sealed.session
            && self.created == sealed.created
            && self.sets.is_subset(&sealed.sets)
    }
}

/// The choice of the user for a pane, as far as it can be told.
enum Choice {
    /// There is none: the profile of its host says which are on.
    None,
    /// These, and no others.
    These(BTreeSet<String>),
    /// There is one that does not count: nothing is on.
    Broken,
}

/// Every choice in the store and under the seals, read once.
struct Choices {
    /// Each entry that says whose choice it is, and whether it counts.
    stored: Vec<(PaneSetsValue, bool)>,
    /// What a seal keeps of an entry that is gone or does not count.
    gone: Vec<PaneSetsValue>,
    /// An entry does not say whose choice it is, or they cannot be listed:
    /// it could be anybody's.
    blind: bool,
}

impl Choices {
    fn read(store: &Store, reading: &Reading) -> Self {
        let mut choices = Self {
            stored: Vec::new(),
            gone: Vec::new(),
            blind: false,
        };
        let Ok(listing) = store.list::<serde_json::Value>(PANE_SETS_KIND) else {
            choices.blind = true;
            return choices;
        };
        // A file whose name is no id is none that Mimir wrote.
        choices.blind = listing.damaged.iter().any(|damaged| {
            damaged
                .file
                .file_stem()
                .and_then(|stem| stem.to_str())
                .is_some_and(is_profile_id)
        });
        let entries = match reading.entries(store, PANE_SETS_KIND) {
            Ok(entries) => entries,
            Err(_) => {
                choices.blind = true;
                return choices;
            }
        };
        let mut live = BTreeSet::new();
        for read in entries {
            // Only an entry that counts speaks for its seal. One that says
            // something else now may name another session, and the choice for
            // the session of the seal must not vanish behind it.
            if read.counts() {
                live.insert(read.id().to_owned());
            }
            match read.shown_as::<PaneSetsValue>() {
                Some(value) => {
                    let counts = read.counts() && value.is_sound();
                    choices.stored.push((value, counts));
                }
                None => choices.blind = true,
            }
        }
        if let Reading::Open(opened) = reading {
            // A seal that does not say whose choice it keeps: anybody's.
            choices.blind |= opened.broken(PANE_SETS_KIND);
            for (id, value) in opened.kept(PANE_SETS_KIND) {
                if live.contains(&id) {
                    continue;
                }
                match serde_json::from_value(value) {
                    Ok(value) => choices.gone.push(value),
                    Err(_) => choices.blind = true,
                }
            }
        }
        choices
    }

    /// The choice for the pane that shows `place`; `session` is that session
    /// with when it was made, once the host has said it.
    fn of(&self, place: &SessionPlace, session: Option<&PaneSession>) -> Choice {
        if self.blind {
            return Choice::Broken;
        }
        let named = |value: &PaneSetsValue| value.names(place.profile.as_deref(), &place.session);
        // One that does not count claims this session: which of the two is
        // the user's word cannot be told.
        if self
            .stored
            .iter()
            .any(|(value, counts)| !*counts && named(value))
        {
            return Choice::Broken;
        }
        if let Some(session) = session {
            let mut mine = self
                .stored
                .iter()
                .filter(|(value, _)| value.is_for(session));
            if let Some((value, counts)) = mine.next() {
                // Two for one session: Mimir writes one.
                return if *counts && mine.next().is_none() {
                    Choice::These(value.sets.clone())
                } else {
                    Choice::Broken
                };
            }
        }
        if self.stored.iter().any(|(value, _)| named(value)) || self.gone.iter().any(named) {
            Choice::Broken
        } else {
            Choice::None
        }
    }
}

/// The user's sets in the store, sealed or not, by their names, each from
/// one read of its entry with whether it counts under this reading. An entry
/// Mimir could not have written is left out: it allows nothing.
fn stored_sets(store: &Store, reading: &Reading) -> Vec<(ApprovalSet, Verified)> {
    let mut found: Vec<(ApprovalSet, Verified)> = reading
        .entries(store, SET_KIND)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|read| {
            let set = read.shown_as::<SetValue>().filter(SetValue::is_sound)?;
            let id = read.id().to_owned();
            Some((ApprovalSet { id, set }, read))
        })
        .collect();
    found.sort_by(|(a, _), (b, _)| (&a.set.name, &a.id).cmp(&(&b.set.name, &b.id)));
    found
}

/// The sets and the choices for panes that do not carry their seal, for the
/// page "AI". One that came from a file and waits for the user's yes is not
/// among them: the part about sets asks for that.
pub(super) fn unconfirmed_sets(store: &Store, reading: &Reading) -> Vec<Unconfirmed> {
    let listed = stored_sets(store, reading);
    let mut found: Vec<Unconfirmed> = listed
        .clone()
        .into_iter()
        .filter(|(listed, read)| !read.counts() && !listed.set.unconfirmed)
        .map(|(listed, read)| {
            // Everything the seal would vouch for (finding M2 of the third
            // review).
            let rules: Vec<String> = listed.set.rules.iter().map(SetRule::text).collect();
            let described = match listed.set.description.as_str() {
                "" => listed.set.name.clone(),
                description => format!("{} ({description})", listed.set.name),
            };
            Unconfirmed::of(
                super::SealedKind::ApprovalSet,
                listed.id,
                format!("{described}: {}", rules.join(", ")),
                read.shown_only(),
            )
            .compared(reading, SET_KIND)
        })
        .collect();
    found.extend(
        reading
            .entries(store, PANE_SETS_KIND)
            .unwrap_or_default()
            .into_iter()
            .filter(|read| !read.counts())
            .filter_map(|read| {
                // An empty one says what holds without its seal as well:
                // nothing is on.
                let value = read
                    .shown_as::<PaneSetsValue>()
                    .filter(|value| value.is_sound() && !value.sets.is_empty())?;
                let named = |id: &String| {
                    let known = listed.iter().find(|(known, _)| known.id == *id);
                    let name = known.map(|(known, _)| known.set.name.clone());
                    (id.clone(), name)
                };
                let switches_on = super::SwitchesOn {
                    sets: value.sets.iter().map(named).collect(),
                    host: value
                        .profile
                        .as_deref()
                        .map(|profile| super::called(store, profile)),
                };
                let mut waits = Unconfirmed::of(
                    super::SealedKind::PaneSets,
                    read.id().to_owned(),
                    value.session,
                    read.shown_only(),
                );
                waits.switches_on = Some(switches_on);
                Some(waits.compared(reading, PANE_SETS_KIND))
            }),
    );
    found
}

impl Gate {
    /// Every set there is, for the page "AI": the one that comes with Mimir
    /// first, then the user's by their names.
    pub fn sets(&self) -> Vec<ListedSet> {
        let reading = self.seals().reading();
        let withheld = matches!(reading, Reading::Withheld(_));
        let mut listed = vec![ListedSet {
            set: review(),
            counts: !withheld,
        }];
        if let Some(store) = self.store() {
            let stored = stored_sets(&store, &reading);
            let state = self.state();
            listed.extend(stored.into_iter().map(|(set, read)| ListedSet {
                counts: read.counts() && !set.set.unconfirmed && !state.takes_set(&set.id),
                set,
            }));
        }
        listed
    }

    /// The sets that count right now, without the rules the user has just
    /// taken out.
    fn counting_sets(&self) -> Vec<ApprovalSet> {
        let listed = self.sets();
        let state = self.state();
        listed
            .into_iter()
            .filter(|listed| listed.counts)
            .map(|mut listed| {
                let id = listed.set.id.clone();
                listed
                    .set
                    .set
                    .rules
                    .retain(|rule| !state.takes_set_rule(&id, &rule.id));
                listed.set
            })
            .collect()
    }

    /// The sets that are on in each pane right now: only panes a client
    /// reaches, only sets that count. A pane without one is left out.
    pub fn pane_sets(&self) -> BTreeMap<u64, PaneSets> {
        self.pane_sets_among(&self.counting_sets())
    }

    fn pane_sets_among(&self, counting: &[ApprovalSet]) -> BTreeMap<u64, PaneSets> {
        let hidden = self.hidden_panes();
        let mut sets = self.pane_sets_as_written();
        let state = self.state();
        sets.retain(|pane, sets| {
            sets.on.retain(|id| {
                counting.iter().any(|set| set.id == *id) && !state.takes_pane_set(*pane, id)
            });
            !sets.on.is_empty() && !hidden.contains(pane) && !state.closed.contains(pane)
        });
        sets
    }

    /// The sets the user or the profile of the host chose for each pane,
    /// whether such a set exists and counts or not. A pane where nothing can
    /// be on is left out.
    fn pane_sets_as_written(&self) -> BTreeMap<u64, PaneSets> {
        let (own, places, sessions, profiles, store) = {
            let state = self.state();
            (
                state.own_sets.clone(),
                state.places.clone(),
                state.sessions.clone(),
                state.pane_profiles.clone(),
                state.hosts.as_ref().map(|(store, _)| store.clone()),
            )
        };
        let reading = self.seals().reading();
        if matches!(reading, Reading::Withheld(_)) {
            return BTreeMap::new();
        }
        let choices = store.as_ref().map(|store| Choices::read(store, &reading));
        let panes: BTreeSet<u64> = own
            .keys()
            .chain(places.keys())
            .chain(profiles.keys())
            .copied()
            .collect();
        let mut found = BTreeMap::new();
        for pane in panes {
            if let Some(sets) = own.get(&pane) {
                found.insert(
                    pane,
                    PaneSets {
                        on: sets.clone(),
                        by_profile: false,
                    },
                );
                continue;
            }
            let choice = match (&choices, places.get(&pane)) {
                (Some(choices), Some(place)) => choices.of(place, sessions.get(&pane)),
                _ => Choice::None,
            };
            match choice {
                Choice::These(on) => {
                    let by_profile = false;
                    found.insert(pane, PaneSets { on, by_profile });
                }
                Choice::Broken => {}
                Choice::None => {
                    let on = store
                        .as_ref()
                        .zip(profiles.get(&pane))
                        .map(|(store, profile)| profile_sets(store, &reading, profile))
                        .unwrap_or_default();
                    let by_profile = true;
                    found.insert(pane, PaneSets { on, by_profile });
                }
            }
        }
        found
    }

    /// The set and the rule that let this simple command run unasked in this
    /// pane, as the log names them. Asked last, and only for a command a
    /// rule may cover.
    pub(super) fn set_that_covers(&self, pane: u64, words: &[String]) -> Option<String> {
        let counting = self.counting_sets();
        let on = self.pane_sets_among(&counting).remove(&pane)?.on;
        counting
            .iter()
            .filter(|set| on.contains(&set.id))
            .find_map(|set| {
                let rule = set.rule_for(words)?;
                Some(sets::allowed_by(&set.id, &rule.id))
            })
    }

    /// The user's own sets that are on in this pane, for the question before
    /// a command: a rule can go into one of them. None while no right can be
    /// kept.
    pub(super) fn sets_to_offer(&self, pane: u64) -> Vec<SetOffered> {
        if self.rights_wait_for_vault() {
            return Vec::new();
        }
        let counting = self.counting_sets();
        let on = self
            .pane_sets_among(&counting)
            .remove(&pane)
            .map(|sets| sets.on)
            .unwrap_or_default();
        counting
            .into_iter()
            .filter(|set| !set.is_built_in() && on.contains(&set.id))
            .map(|set| SetOffered {
                id: set.id,
                name: set.set.name,
            })
            .collect()
    }

    /// Switches a set on or off in a pane, as the user did on the page "AI".
    /// Returns whether it is on there afterwards. The choice that is written
    /// holds what was on before, with this change.
    ///
    /// Switched on only in a pane a client reaches, for a set that counts,
    /// and only if the log takes the entry for it; while the vault cannot be
    /// opened for seals nothing is on anywhere and nothing goes on. Switched
    /// off at the click, whatever the vault says ([`Gate::begin`]).
    pub fn set_pane_set(&self, pane: u64, set: &str, on: bool) -> bool {
        let set = set.to_owned();
        self.finish(self.begin(UserChange::PaneSet { pane, set, on }))
    }

    /// Switches a set on in a pane, for a change that was begun when `seen`
    /// takings had been ([`Gate::gives`]).
    pub(super) fn switch_pane_set_on(&self, pane: u64, set: &str, seen: u64) -> bool {
        let _turn = self.switching();
        if self.rights_wait_for_vault() {
            return false;
        }
        let counting = self.counting_sets();
        let mut chosen = self
            .pane_sets_as_written()
            .remove(&pane)
            .map(|sets| sets.on)
            .unwrap_or_default();
        // What does not count is not carried on into a sealed choice.
        chosen.retain(|id| counting.iter().any(|known| known.id == *id));
        let was = chosen.contains(set);
        let may = counting.iter().any(|known| known.id == set)
            && !self.hidden_panes().contains(&pane)
            && !self.state().closed.contains(&pane)
            && (was || chosen.len() < MAX_PANE_SETS);
        if !may {
            return false;
        }
        if !was && !self.note_set(SET_ON, Some(pane), set) {
            return false;
        }
        chosen.insert(set.to_owned());
        let kept = self.keep_pane_sets(pane, &chosen, true, Some(seen));
        if !was && !kept {
            let _ = self.note_set(SET_OFF, Some(pane), set);
        }
        kept
    }

    /// Writes the choice for a pane, sealed at once where there is a vault;
    /// for this run only where its session is not known, and where it takes
    /// something away and cannot be written. Called with the turn at the
    /// switches. `given`: it gives something, begun when that many takings
    /// had been ([`Gate::gives`]).
    fn keep_pane_sets(
        &self,
        pane: u64,
        chosen: &BTreeSet<String>,
        grants: bool,
        given: Option<u64>,
    ) -> bool {
        let (session, store) = {
            let state = self.state();
            (
                state.sessions.get(&pane).cloned(),
                state.hosts.as_ref().map(|(store, _)| store.clone()),
            )
        };
        let written = match (session, store) {
            (Some(session), Some(store)) => {
                if self.write_pane_sets(&store, &session, chosen, given) {
                    self.state().own_sets.remove(&pane);
                    return true;
                }
                false
            }
            _ => true,
        };
        if written || !grants {
            self.state().own_sets.insert(pane, chosen.clone());
        }
        written
    }

    /// Writes the choice for a session in the place of any it had. Called
    /// with the turn at the switches.
    fn write_pane_sets(
        &self,
        store: &Store,
        session: &PaneSession,
        chosen: &BTreeSet<String>,
        given: Option<u64>,
    ) -> bool {
        let Ok(id) = Store::new_id() else {
            return false;
        };
        let value = PaneSetsValue::of(session, chosen);
        if !value.is_sound() {
            return false;
        }
        // Whether it is in the store, and whether it carries its seal. Left
        // behind without its seal it does not count, and nothing is on.
        let put = || {
            let stored = store.put(PANE_SETS_KIND, &id, &value).is_ok();
            (
                stored,
                stored && self.sealed_now(PANE_SETS_KIND, &id, &value),
            )
        };
        let (stored, written) = match given {
            // Not if the user took something away since it was begun: then
            // the choice that stands stays as it is.
            Some(seen) => match self.gives(seen, put) {
                Some(put) => put,
                None => return false,
            },
            None => put(),
        };
        // Nothing came in the place of the one before, so that one stays: with
        // it gone the profile would decide again after the next start.
        if !stored {
            return false;
        }
        // Only then the one before: while both are there neither counts, and
        // the profile never decides in between.
        self.end_pane_sets(store, |known, value| {
            known != id && value.names(session.profile.as_deref(), &session.session)
        });
        written
    }

    /// Ends every kept choice `ends` names by its id and what it holds,
    /// sealed or not. An entry whose seal was made for another session goes,
    /// and its seal stays: it keeps the choice for that one. Called with the
    /// turn at the switches.
    pub(super) fn end_pane_sets(&self, store: &Store, ends: impl Fn(&str, &PaneSetsValue) -> bool) {
        let seals = self.seals();
        for read in Reading::Unsealed
            .entries(store, PANE_SETS_KIND)
            .unwrap_or_default()
        {
            if read
                .shown_as::<PaneSetsValue>()
                .is_some_and(|value| ends(read.id(), &value))
            {
                // The entry first: a seal without one keeps everything off.
                let _ = store.delete(PANE_SETS_KIND, read.id());
                seals.dropped_as(PANE_SETS_KIND, read.id(), read.shown_only());
            }
        }
        let mut gone: BTreeSet<String> = BTreeSet::new();
        if let Reading::Open(opened) = seals.reading() {
            gone.extend(
                opened
                    .kept(PANE_SETS_KIND)
                    .into_iter()
                    .filter(|(id, value)| {
                        serde_json::from_value::<PaneSetsValue>(value.clone())
                            .is_ok_and(|value| ends(id, &value))
                    })
                    .map(|(id, _)| id),
            );
        }
        for id in gone {
            let _ = store.delete(PANE_SETS_KIND, &id);
            seals.dropped(PANE_SETS_KIND, &id);
        }
    }

    /// The pane was isolated: nothing that was allowed for it stays. An
    /// empty choice takes the place of what was on, so that the sets of its
    /// profile do not come back with the end of the isolation either. Called
    /// with the turn at the switches.
    pub(super) fn drop_sets_of(&self, pane: u64) {
        let on = self
            .pane_sets_as_written()
            .remove(&pane)
            .map(|sets| sets.on)
            .unwrap_or_default();
        if on.is_empty() && !self.may_have_sets_when_open(pane) {
            return;
        }
        let _ = self.keep_pane_sets(pane, &BTreeSet::new(), false, None);
        for set in on {
            let _ = self.note_set(SET_OFF, Some(pane), &set);
        }
    }

    /// The user takes away the choice for a pane whose entry does not carry
    /// its seal: an empty one stands in its place, sealed, so that taking it
    /// away never brings the sets of the profile back. Where the seal was made
    /// for another session, what it keeps goes back into the store instead:
    /// taking the changed entry away must not end the choice for that one. The
    /// session the entry names gets the empty choice then in an entry of its
    /// own, unless it has one. That switches on again what the seal names, so
    /// it is done only to the entry the page showed (finding M3.1 of the review
    /// of the fixes of 25 December 2026), and the page says it
    /// ([`Unconfirmed::is_of_other_session`]).
    pub(super) fn discard_pane_sets(
        &self,
        store: &Store,
        shown: &Unconfirmed,
        clicked: Clicked,
    ) -> bool {
        let _turn = self.switching();
        let id = shown.id.as_str();
        let Some(said) = super::live_value(store, PANE_SETS_KIND, id) else {
            return false;
        };
        let Ok(value) = serde_json::from_value::<PaneSetsValue>(said.clone()) else {
            return false;
        };
        let none = PaneSetsValue {
            sets: BTreeSet::new(),
            ..value
        };
        if let Some(kept) = self.choice_of_other_session(id, &said) {
            let put_back = || {
                shown.is_still_said(store)
                    && self.keep_off(store, id, &none)
                    && store.put(PANE_SETS_KIND, id, &kept).is_ok()
            };
            return self.gives(clicked.seen, put_back) == Some(true);
        }
        store.put(PANE_SETS_KIND, id, &none).is_ok() && self.sealed_now(PANE_SETS_KIND, id, &none)
    }

    /// Writes and seals this empty choice in an entry of its own, unless one
    /// beside the entry `id` names the session already: two would stand in
    /// each other's way.
    fn keep_off(&self, store: &Store, id: &str, none: &PaneSetsValue) -> bool {
        let has_one = Reading::Unsealed
            .entries(store, PANE_SETS_KIND)
            .unwrap_or_default()
            .iter()
            .filter(|read| read.id() != id)
            .filter_map(Verified::shown_as::<PaneSetsValue>)
            .any(|value| value.names(none.profile.as_deref(), &none.session));
        has_one
            || Store::new_id().is_ok_and(|other| {
                store.put(PANE_SETS_KIND, &other, none).is_ok()
                    && self.sealed_now(PANE_SETS_KIND, &other, none)
            })
    }

    /// What the seal of this entry keeps, where it was made for another
    /// session than the one `said` names.
    fn choice_of_other_session(
        &self,
        id: &str,
        said: &serde_json::Value,
    ) -> Option<serde_json::Value> {
        let Reading::Open(opened) = self.seals().reading() else {
            return None;
        };
        opened
            .seals_other_session(PANE_SETS_KIND, id, said)
            .then(|| opened.kept_of(PANE_SETS_KIND, id))
            .flatten()
    }

    /// Before a choice the user confirms gets the seal of its entry: where
    /// that seal was made for another session, its choice is kept in an entry
    /// of its own first. `false` if it could not be, and then nothing may be
    /// confirmed. Called with the turn at the disk.
    ///
    /// Compared with `content`, which is what gets the seal, and never with
    /// what the file says by now: one that is gone or changed back meanwhile
    /// would say that there is nothing to keep (finding H1.2 of the review of
    /// the fixes of 25 December 2026). A seal that does not say whose choice it
    /// keeps is not replaced either.
    pub(super) fn keep_choice_of_other_session(
        &self,
        store: &Store,
        id: &str,
        content: &serde_json::Value,
    ) -> bool {
        if let Reading::Open(opened) = self.seals().reading() {
            if opened.has_seal(PANE_SETS_KIND, id) && opened.kept_of(PANE_SETS_KIND, id).is_none() {
                return false;
            }
        }
        let Some(kept) = self.choice_of_other_session(id, content) else {
            return true;
        };
        Store::new_id().is_ok_and(|other| {
            store.put(PANE_SETS_KIND, &other, &kept).is_ok()
                && self.sealed_now(PANE_SETS_KIND, &other, &kept)
        })
    }

    /// While the seals cannot be checked nothing is on, and nothing says what
    /// would be: whether the pane may have sets once the vault is open.
    fn may_have_sets_when_open(&self, pane: u64) -> bool {
        if !matches!(self.seals().reading(), Reading::Withheld(_)) {
            return false;
        }
        let (place, profile, store) = {
            let state = self.state();
            (
                state.places.get(&pane).cloned(),
                state.pane_profiles.get(&pane).cloned(),
                state.hosts.as_ref().map(|(store, _)| store.clone()),
            )
        };
        let Some(store) = store else {
            return false;
        };
        let chosen = place.is_some_and(|place| {
            Reading::Unsealed
                .entries(&store, PANE_SETS_KIND)
                .unwrap_or_default()
                .iter()
                .filter_map(Verified::shown_as::<PaneSetsValue>)
                .any(|value| {
                    !value.sets.is_empty() && value.names(place.profile.as_deref(), &place.session)
                })
        });
        chosen
            || profile.is_some_and(|profile| {
                !profile_sets(&store, &Reading::Unsealed, &profile).is_empty()
            })
    }

    /// The session of a pane is known now: a choice for an earlier session of
    /// its name ends, and one the user made before is kept from now on.
    /// Called with the turn at the switches.
    ///
    /// `seen`: how many takings had been when this was begun. The early
    /// choice gives, so it is not written if the user took something away
    /// since, nor with a set the user has just switched off
    /// ([`Gate::gives`]).
    pub(super) fn settle_pane_sets(
        &self,
        pane: u64,
        session: &PaneSession,
        store: &Store,
        isolated: bool,
        seen: u64,
    ) {
        self.end_pane_sets(store, |_, value| {
            value.names(session.profile.as_deref(), &session.session) && !value.is_for(session)
        });
        // The pane is isolated: nothing that was allowed for it stays, as
        // with the switch of simple commands, also where it was isolated
        // before its session was known. An empty choice, so that the sets of
        // its profile do not come back with the end of the isolation
        // (finding L2 of the review of 24 December 2026 of what had landed).
        if isolated {
            self.state().own_sets.remove(&pane);
            let mut empty = false;
            let mut chosen = false;
            for read in Reading::Unsealed
                .entries(store, PANE_SETS_KIND)
                .unwrap_or_default()
            {
                if let Some(value) = read.shown_as::<PaneSetsValue>() {
                    if value.is_for(session) {
                        empty |= value.sets.is_empty();
                        chosen |= !value.sets.is_empty();
                    }
                }
            }
            // On this machine nothing is on without a choice.
            if chosen || (!empty && session.profile.is_some()) {
                let _ = self.write_pane_sets(store, session, &BTreeSet::new(), None);
            }
            return;
        }
        let early = {
            let state = self.state();
            state.own_sets.get(&pane).map(|chosen| {
                chosen
                    .iter()
                    .filter(|set| !state.takes_pane_set(pane, set))
                    .cloned()
                    .collect::<BTreeSet<String>>()
            })
        };
        if let Some(chosen) = early {
            if !self.rights_wait_for_vault()
                && self.write_pane_sets(store, session, &chosen, Some(seen))
            {
                self.state().own_sets.remove(&pane);
            }
        }
    }

    /// Makes a new set of the user's without a rule. Its id, or `None` if
    /// the name is none, there are [`MAX_SETS`], the vault has to be opened
    /// first, or it could not be kept or logged.
    pub fn add_set(&self, clicked: Clicked, name: &str) -> Option<String> {
        self.new_set(clicked, &SetValue::named(name)?, SET_SAVED)
    }

    /// Takes a set from the content of a file. It allows nothing and cannot
    /// be switched on until the user has seen its rules and confirmed it
    /// ([`Gate::confirm_set`]). `None` as for [`Gate::add_set`], and for a
    /// file that is none ([`SetValue::from_file`]).
    pub fn import_set(&self, clicked: Clicked, bytes: &[u8]) -> Option<String> {
        self.new_set(clicked, &SetValue::from_file(bytes)?, SET_IMPORTED)
    }

    fn new_set(&self, clicked: Clicked, set: &SetValue, action: &'static str) -> Option<String> {
        if self.rights_wait_for_vault() {
            return None;
        }
        let store = self.store()?;
        if stored_sets(&store, &Reading::Unsealed).len() >= MAX_SETS {
            return None;
        }
        let id = Store::new_id().ok()?;
        self.write_set(&store, &id, set, action, clicked)
            .then_some(id)
    }

    /// The set in this entry as the content of a file; also of the one that
    /// comes with Mimir. Nothing is written here.
    pub fn export_set(&self, id: &str) -> Option<Vec<u8>> {
        self.sets()
            .into_iter()
            .find(|listed| listed.set.id == id)
            .map(|listed| listed.set.set.to_file())
    }

    /// The user confirmed a set that came from a file, as the page showed it
    /// (`shown`). If its entry says something else by now nothing is done.
    pub fn confirm_set(&self, clicked: Clicked, id: &str, shown: &SetValue) -> bool {
        self.change_set(clicked, id, SET_CONFIRMED, |set| {
            let same = set == shown && set.unconfirmed;
            set.unconfirmed = false;
            same
        })
    }

    /// Puts a rule by its beginning into a set, as the user answered the
    /// question before a command. `true` if it is in there afterwards.
    /// Called where the answer comes in, with nothing queued in between.
    pub fn add_set_rule(&self, id: &str, words: &[String]) -> bool {
        self.add_set_rule_at(self.clicked(), id, words)
    }

    /// The same for an answer that came in at `clicked`, where something was
    /// waited for since.
    pub(super) fn add_set_rule_at(&self, clicked: Clicked, id: &str, words: &[String]) -> bool {
        self.change_set(clicked, id, SET_SAVED, |set| {
            !set.unconfirmed && set.add_beginning(words)
        })
    }

    /// Takes a rule out of a set. A set that waits for the user's yes stays
    /// as its file had it. Done at the click, whatever the vault says
    /// ([`Gate::begin`], [`Gate::lower_set`]).
    pub fn remove_set_rule(&self, id: &str, rule: &str) -> bool {
        self.finish(self.begin(UserChange::SetRuleRemoved {
            set: id.to_owned(),
            rule: rule.to_owned(),
        }))
    }

    /// Removes a set; no pane has it on any more. Done at the click,
    /// whatever the vault says ([`Gate::begin`]): its seal first where the
    /// vault is open.
    pub fn remove_set(&self, id: &str) -> bool {
        self.finish(self.begin(UserChange::SetRemoved(id.to_owned())))
    }

    /// Changes a set the way `change` says and seals what comes of it.
    /// Nothing is done where `change` says no, and over an entry that does
    /// not count: the rest of it would get the seal with the change.
    fn change_set(
        &self,
        clicked: Clicked,
        id: &str,
        action: &'static str,
        change: impl FnOnce(&mut SetValue) -> bool,
    ) -> bool {
        if id == REVIEW || self.rights_wait_for_vault() {
            return false;
        }
        let Some(store) = self.store() else {
            return false;
        };
        // What is read below is written back with the change: not if the
        // user took something away since the click ([`Gate::gives`]).
        let read = match self.seals().reading().entry(&store, SET_KIND, id) {
            Ok(Some(read)) => read,
            _ => return false,
        };
        let Some(mut set) = read.counted_as::<SetValue>().filter(SetValue::is_sound) else {
            return false;
        };
        change(&mut set) && set.is_sound() && self.write_set(&store, id, &set, action, clicked)
    }

    /// Logs, writes and seals a set. No right without its entry in the log,
    /// and none if the user took something away since `clicked`.
    fn write_set(
        &self,
        store: &Arc<Store>,
        id: &str,
        set: &SetValue,
        action: &'static str,
        clicked: Clicked,
    ) -> bool {
        let write = || store.put(SET_KIND, id, set).is_ok() && self.sealed_now(SET_KIND, id, set);
        self.note_set(action, None, id) && self.gives(clicked.seen, write) == Some(true)
    }

    /// Writes an entry of the user's about a set. `false` if the log does
    /// not take it.
    fn note_set(&self, action: &'static str, pane: Option<u64>, set: &str) -> bool {
        let entry = crate::audit::AuditEntry {
            pane,
            allowed_by: Some(sets::named_in_log(set)),
            ..self.pane_entry(0, action)
        };
        self.audit.record(&entry).is_ok()
    }

    /// Writes, for a choice of sets the user confirms on the page "AI", that
    /// each of them goes on: with the pane that shows its session, or
    /// without one where none does. `false` if the log does not take it, or
    /// the choice is none.
    pub(super) fn note_sets_confirmed(&self, content: &serde_json::Value) -> bool {
        self.note_sets_of(content, SET_ON)
    }

    /// Writes that they are off after all: the confirmation was logged, and
    /// then not carried out.
    pub(super) fn note_sets_not_confirmed(&self, content: &serde_json::Value) {
        let _ = self.note_sets_of(content, SET_OFF);
    }

    fn note_sets_of(&self, content: &serde_json::Value, action: &'static str) -> bool {
        let Ok(value) = serde_json::from_value::<PaneSetsValue>(content.clone()) else {
            return false;
        };
        let pane = {
            let state = self.state();
            let mut sessions = state.sessions.iter();
            sessions
                .find(|(_, session)| value.is_for(session))
                .map(|(pane, _)| *pane)
        };
        value
            .sets
            .iter()
            .all(|set| self.note_set(action, pane, set))
    }

    /// The names of the sets that exist and count, with how many rules each
    /// has, and by pane the names of those that are on: what
    /// `Tool::ListPaneRights` tells. Never a rule.
    pub(super) fn sets_for_clients(
        &self,
    ) -> (
        Vec<mimir_proto::control::SetInfo>,
        BTreeMap<u64, Vec<String>>,
    ) {
        let counting = self.counting_sets();
        let on = self
            .pane_sets_among(&counting)
            .into_iter()
            .map(|(pane, sets)| {
                let names = counting
                    .iter()
                    .filter(|set| sets.on.contains(&set.id))
                    .map(|set| set.set.name.clone())
                    .collect();
                (pane, names)
            })
            .collect();
        let known = counting
            .into_iter()
            .map(|set| mimir_proto::control::SetInfo {
                rules: u32::try_from(set.set.rules.len()).unwrap_or(u32::MAX),
                name: set.set.name,
            })
            .collect();
        (known, on)
    }
}

/// The sets the profile of a host switches on in its panes: only of a profile
/// that reaches clients, whose seal covers all of it.
fn profile_sets(store: &Store, reading: &Reading, profile: &str) -> BTreeSet<String> {
    crate::profiles::under_seal(store, reading, profile)
        .filter(|read| read.counts)
        .map(|read| read.profile)
        .filter(|profile| !profile.is_server())
        .map(|profile| {
            profile
                .approval_sets
                .into_iter()
                .filter(|set| is_set_id(set))
                .take(MAX_PANE_SETS)
                .collect()
        })
        .unwrap_or_default()
}

impl super::State {
    fn takes_set(&self, set: &str) -> bool {
        self.taken
            .values()
            .any(|taken| matches!(taken, Taken::Set(gone) if gone == set))
    }

    fn takes_set_rule(&self, set: &str, rule: &str) -> bool {
        self.taken
            .values()
            .any(|taken| matches!(taken, Taken::SetRule(from, gone) if from == set && gone == rule))
    }

    fn takes_pane_set(&self, pane: u64, set: &str) -> bool {
        self.taken
            .values()
            .any(|taken| matches!(taken, Taken::PaneSet(at, gone) if *at == pane && gone == set))
    }
}
