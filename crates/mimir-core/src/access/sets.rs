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

use super::{
    Clicked, Gate, PaneSession, SessionPlace, Taken, Unconfirmed, UserChange, Void, VoidReason, Yes,
};
use crate::audit::is_profile_id;
use crate::seal::{Reading, Verified};
use crate::sets::{
    self, is_set_id, review, ApprovalSet, SetRule, SetValue, MAX_PANE_SETS, MAX_SETS,
    PANE_SETS_KIND, REVIEW, SET_KIND,
};
use crate::store::Store;

mod pane_sets;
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

    /// The session it names and what it chooses there.
    pub(super) fn as_choice(&self) -> (crate::limits::Place, crate::limits::moved::Choice) {
        let place = crate::limits::Place {
            profile: self.profile.clone(),
            session: self.session.clone(),
        };
        let choice = crate::limits::moved::Choice {
            made: Some(self.created),
            sets: self.sets.clone(),
        };
        (place, choice)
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
            // A seal for this very session without its entry: what stands
            // beside it is older ([`Gate::write_pane_sets`]).
            if self.gone.iter().any(|value| value.is_for(session)) {
                return Choice::Broken;
            }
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
    found.extend(unread_choices(store));
    found
}

/// The entries of [`PANE_SETS_KIND`] that do not say whose choice they hold
/// ([`Choices::read`] calls them blind): while one is there no set is on in
/// any pane, so the page lists it and the user can take it away (finding M5
/// of the second review of 25 December 2026). A file that does not read has
/// no content to show.
fn unread_choices(store: &Store) -> Vec<Unconfirmed> {
    let Ok(listing) = store.list::<serde_json::Value>(PANE_SETS_KIND) else {
        // Not one of them can be listed: said as well, by the name of the
        // directory. There is nothing to delete, and [`Gate::unread_stays`]
        // says why.
        let all = PANE_SETS_KIND.to_owned();
        return vec![Unconfirmed::of(
            super::SealedKind::PaneSetsUnread,
            all.clone(),
            all,
            &serde_json::Value::Null,
        )];
    };
    let damaged = listing.damaged.iter().filter_map(|damaged| {
        let id = damaged.file.file_stem()?.to_str()?;
        is_profile_id(id).then(|| (id.to_owned(), serde_json::Value::Null))
    });
    let malformed = listing.live().filter_map(|entry| {
        let value = entry.value.clone()?;
        serde_json::from_value::<PaneSetsValue>(value.clone())
            .is_err()
            .then(|| (entry.id.clone(), value))
    });
    damaged
        .chain(malformed)
        .map(|(id, value)| {
            Unconfirmed::of(super::SealedKind::PaneSetsUnread, id.clone(), id, &value)
        })
        .collect()
}

impl Gate {
    /// The file or directory of a choice of sets that does not read, and why,
    /// if it is there still after the user wanted it gone
    /// ([`Gate::discard`]): the window names it, so that they can take it
    /// away by hand (finding M-2 of the review of 26 December 2026). The
    /// reason is empty where the file reads and says no choice.
    pub fn unread_stays(&self, shown: &Unconfirmed) -> Option<(std::path::PathBuf, String)> {
        let store = self.store()?;
        if shown.kind != super::SealedKind::PaneSetsUnread
            || self.listed(shown.kind, &shown.id).is_none()
        {
            return None;
        }
        let directory = self.state().hosts.as_ref()?.1.join(PANE_SETS_KIND);
        let file = directory.join(format!("{}.json", shown.id));
        match store.list::<serde_json::Value>(PANE_SETS_KIND) {
            Err(error) => Some((directory, error.to_string())),
            Ok(listing) => {
                let damaged = listing.damaged.into_iter().find(|known| known.file == file);
                let reason = damaged.map(|damaged| damaged.reason).unwrap_or_default();
                Some((file, reason))
            }
        }
    }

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
        self.write_set(&store, &id, set, action, clicked, None)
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
            if set.unconfirmed {
                return self.no_yes(VoidReason::Changed);
            }
            set.add_beginning(words) || self.no_yes(VoidReason::SetFull)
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
        if id == REVIEW || self.yes_waits_for_vault() {
            return false;
        }
        let Some(store) = self.store() else {
            return self.no_yes(VoidReason::NoPlace);
        };
        // What is read below is written back with the change: not if the
        // user took something away since the click ([`Gate::gives`]).
        let read = match self.seals().reading().entry(&store, SET_KIND, id) {
            Ok(Some(read)) => read,
            Ok(None) => return self.no_yes(VoidReason::Changed),
            Err(error) => return self.no_yes(Void::of_store(&error)),
        };
        let Some(mut set) = read.counted_as::<SetValue>().filter(SetValue::is_sound) else {
            return self.no_yes(VoidReason::Changed);
        };
        change(&mut set)
            && set.is_sound()
            && self.write_set(&store, id, &set, action, clicked, read.counted())
    }

    /// Logs, writes and seals a set. No right without its entry in the log,
    /// and none if the user took something away since `clicked`, or if what it
    /// was made from (`from`; `None` for a new one) says something else by now.
    fn write_set(
        &self,
        store: &Arc<Store>,
        id: &str,
        set: &SetValue,
        action: &'static str,
        clicked: Clicked,
        from: Option<&serde_json::Value>,
    ) -> bool {
        let written = |yes: Yes<'_>| {
            from.is_none_or(|from| self.still_says(store, SET_KIND, id, from))
                && self.put_yes(yes, store, SET_KIND, id, set)
        };
        self.note_set(action, None, id) && self.gives(clicked.seen, written) == Some(true)
    }

    /// Writes an entry of the user's about a set. `false` if the log does
    /// not take it.
    fn note_set(&self, action: &'static str, pane: Option<u64>, set: &str) -> bool {
        let entry = crate::audit::AuditEntry {
            pane,
            allowed_by: Some(sets::named_in_log(set)),
            ..self.pane_entry(0, action)
        };
        self.is_logged(self.audit.record(&entry))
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
        self.or_missing(self.note_sets_of(content, SET_OFF));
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
pub(super) fn profile_sets(store: &Store, reading: &Reading, profile: &str) -> BTreeSet<String> {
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
