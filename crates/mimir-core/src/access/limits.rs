//! What the user restricted, in the register of the vault beside the entries
//! and seals of before (`docs/SPEC.md`, "Eine Einschränkung endet nur durch
//! deinen Klick"; [`crate::limits`]).
//!
//! Until the entries of before go (steps 5 to 12 of the plan), both hold and
//! the stricter one counts. Every place that restricts writes the entry as it
//! did and says the word to the register beside it; the readings of the
//! highest level and of the sets of a pane ask both. The bar lists and the
//! mode of this machine's hook are kept in the register as well, and nobody
//! reads them there yet.
//!
//! Lifting has one door, [`Gate::gives`]: what the click changed in the
//! seals is changed in the register, and nothing an entry or a seal loses in
//! another way is. Three paths beside it lift nothing the user set: a session
//! of this machine that tmux says is gone ([`Gate::lift_gone`], as its entry
//! goes), the register made anew after a loss, which begins with nothing
//! allowed where nobody knows what stood there, and a session Mimir makes
//! itself after that ([`Gate::session_begun`]).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use mimir_proto::control::Level;
use serde_json::Value;

use super::at_click::Seen;
use super::sets::PaneSetsValue;
use super::{Gate, LevelValue, PaneSession, SessionPlace, PANE_LEVEL_KIND};
use crate::bar_sets::{rules_known_in, BAR_KIND};
use crate::limits::moved::{no_others, shown, switched_on, Choice, Old};
use crate::limits::register::{Moment, Word};
use crate::limits::{Give, Limits, Place, Take};
use crate::seal::limits::InForce;
use crate::seal::{Opened, Reading};
use crate::sets::PANE_SETS_KIND;

pub(super) fn place_of(place: &SessionPlace) -> Place {
    Place {
        profile: place.profile.clone(),
        session: place.session.clone(),
    }
}

fn place_shown(session: &PaneSession) -> Place {
    Place {
        profile: session.profile.clone(),
        session: session.session.clone(),
    }
}

/// What the seals of this open vault keep of the user's restrictions, each
/// read as strictly as it can be meant: the lowest of several levels, no set
/// where two choices stand for one session.
///
/// The mode of the hook is not among it: its seal keeps no content.
pub(crate) fn sealed_limits(opened: &Opened) -> Old {
    let mut old = sealed_levels(&opened.kept(PANE_LEVEL_KIND));
    let mut twice = BTreeSet::new();
    for (_, value) in opened.kept(PANE_SETS_KIND) {
        let Ok(choice) = serde_json::from_value::<PaneSetsValue>(value) else {
            continue;
        };
        let (place, choice) = choice.as_choice();
        if old.choices.insert(place.clone(), choice).is_some() {
            twice.insert(place);
        }
    }
    for place in twice {
        old.choices.insert(place, Choice::default());
    }
    for (id, value) in opened.kept(BAR_KIND) {
        let name = super::bars::name_in(&value, &id);
        old.bars.insert(id, (name, rules_known_in(&value)));
    }
    old
}

/// The same of the levels alone, as a run remembers them while the vault is
/// not open.
pub(crate) fn sealed_levels(kept: &[(String, Value)]) -> Old {
    let mut old = Old::default();
    for (_, value) in kept {
        if let Some(level) = LevelValue::read(value) {
            let place = Place {
                profile: level.profile,
                session: level.session,
            };
            let highest = old.levels.entry(place).or_insert(level.highest);
            *highest = (*highest).min(level.highest);
        }
    }
    old
}

impl Gate {
    /// What the seals keep right now; `None` while the vault is not open.
    pub(super) fn old_limits(&self) -> Option<Old> {
        match self.seals().reading() {
            Reading::Open(opened) => Some(sealed_limits(&opened)),
            _ => None,
        }
    }

    /// Makes the register at the first opening of the vault that finds none,
    /// and takes in at every opening what the seals restrict and it does not:
    /// what was clicked while the vault was locked. Part of
    /// [`Gate::settle_seals`], after the seals are settled.
    pub(super) fn settle_limits(&self) {
        // One step against a click: what one restricts between the look at
        // the seals and the write would be missing in the register.
        let _turn = self.kept_turn();
        let Some(mut old) = self.old_limits() else {
            return;
        };
        let mode = self.local_hook_mode();
        if let Some(mode) = mode.says.filter(|_| mode.counts) {
            old.only_bar = Some(mode.bar_set);
        }
        // It does nothing where the register is made and marked.
        let seals = self.seals();
        let made_before = seals.limits_marked();
        let _ = seals.make_limits(&old);
        self.take_in(&old);
        // What waited beside the vault: a level lowered while it was locked,
        // and all of a vault that ended before this one.
        let shown: BTreeSet<Place> = self.state().places.values().map(place_of).collect();
        seals.limits_absorb(!made_before, &shown);
        // The opening that makes it leaves every file from before as it
        // stands; the notes that are in the register go at a later one.
        if let Some(store) = self.store() {
            self.take_in_level_notes(&store, made_before);
        }
    }

    /// Has the register restrict what the seals of before restrict. Called
    /// with the turn at the disk.
    pub(super) fn restrict_as_before(&self) {
        if let Some(old) = self.old_limits() {
            self.take_in(&old);
        }
    }

    fn take_in(&self, old: &Old) {
        let seals = self.seals();
        if let InForce::Is(kept) = seals.limits() {
            seals.limits_take_in(&old.missing_in(&kept));
        }
    }

    /// Lifts in the register what a click has just lifted in the seals.
    /// `before`: what they kept before it. Called with the turn at the disk,
    /// by [`Gate::gives`] alone.
    pub(super) fn lift_with(&self, before: Option<Old>, clicked: Moment) {
        if let Some((before, now)) = before.zip(self.old_limits()) {
            let _ = self.seals().limits_say(&before.lifted_since(&now), clicked);
        }
    }

    /// Says a word that restricts. One the vault does not take holds by its
    /// entry, as before, and is taken in at the next opening.
    fn restrict(&self, take: Take) {
        let _ = self
            .seals()
            .limits_say(&[Word::Take(take)], Moment::default());
    }

    /// The user lowers the level of a session, or gives it one while its
    /// session was not known.
    pub(super) fn restrict_level(&self, place: &SessionPlace, highest: Level) {
        if highest < Level::Run {
            self.restrict(Take::AtMost(shown(&place_of(place), None), highest));
        }
    }

    /// A note says this of the level of a session: into the register, if it
    /// takes it now.
    pub(super) fn take_in_level(&self, place: &SessionPlace, highest: Level) {
        if highest < Level::Run {
            let take = Take::AtMost(shown(&place_of(place), None), highest);
            self.seals().limits_take_in(&[Word::Take(take)]);
        }
    }

    /// The user raises the level of a session: said inside [`Gate::gives`]
    /// before the entry is written, so that nothing is written where another
    /// window said no meanwhile. `false` then.
    pub(super) fn lift_level(&self, place: &SessionPlace, highest: Level, seen: Seen) -> bool {
        let give = Give::Level(place_of(place), highest);
        self.seals().limits_say(&[Word::Give(give)], seen.elsewhere)
    }

    /// No other sets than these are on in a session.
    pub(super) fn restrict_sets(&self, session: &PaneSession, sets: &BTreeSet<String>) {
        self.restrict(no_others(&place_shown(session), sets));
    }

    /// The same for the session a stored choice names.
    pub(super) fn restrict_sets_of(&self, choice: &PaneSetsValue) {
        let (place, choice) = choice.as_choice();
        self.restrict(no_others(&place, &choice.sets));
    }

    /// A set was switched off in a session, or every set (`None`). `on`: what
    /// was on until then.
    pub(super) fn restrict_set(
        &self,
        session: &PaneSession,
        set: Option<&str>,
        on: &BTreeSet<String>,
    ) {
        let place = place_shown(session);
        let kept = self.kept_registers();
        // What was never on takes no place in the register.
        let bounds_some = |kept: &Arc<Limits>| {
            kept.sets_at_most(&place)
                .is_some_and(|sets| !sets.is_empty())
        };
        if kept.is_empty() || (on.is_empty() && !kept.iter().any(bounds_some)) {
            return;
        }
        self.restrict(match set {
            Some(set) => {
                let mut shown = shown(&place, Some(session.created));
                shown.by_profile.clone_from(on);
                Take::SetOff(shown, set.to_owned())
            }
            None => Take::AllSetsOff(place),
        });
    }

    /// These sets are on in a session by the user's choice and no others,
    /// said inside [`Gate::gives`]. `false` if it may not be said any more.
    pub(super) fn lift_sets(
        &self,
        session: &PaneSession,
        sets: &BTreeSet<String>,
        seen: Seen,
    ) -> bool {
        let place = place_shown(session);
        let choice = Choice {
            made: Some(session.created),
            sets: sets.clone(),
        };
        let mut words: Vec<Word> = switched_on(&place, &choice)
            .into_iter()
            .map(Word::Give)
            .collect();
        words.push(Word::Take(no_others(&place, &choice.sets)));
        self.seals().limits_say(&words, seen.elsewhere)
    }

    /// The user confirmed a choice on the page "AI", inside [`Gate::gives`]:
    /// that is their click for the sets it names. With an open vault the seal
    /// says it, and the register follows ([`Gate::lift_with`]); since a vault
    /// ended the register beside it is told here.
    pub(super) fn lift_confirmed_sets(&self, content: &Value, seen: Seen) -> bool {
        if matches!(self.seals().reading(), Reading::Open(_)) {
            return true;
        }
        let Ok(choice) = serde_json::from_value::<PaneSetsValue>(content.clone()) else {
            return false;
        };
        let (place, choice) = choice.as_choice();
        let words: Vec<Word> = switched_on(&place, &choice)
            .into_iter()
            .map(Word::Give)
            .collect();
        self.seals().limits_say(&words, seen.elsewhere)
    }

    /// The pane of a session is gone: what was switched on there ends.
    pub(super) fn let_go_of(&self, profile: Option<&str>, session: &str) {
        let place = Place {
            profile: profile.map(str::to_owned),
            session: session.to_owned(),
        };
        let kept = self.kept_registers();
        if kept.is_empty() {
            return;
        }
        if kept.iter().any(|kept| kept.sets_at_most(&place).is_some()) {
            self.restrict(Take::LetGo(place));
        }
        self.restrict_as_before();
    }

    /// The user lifts everything that is kept for a session, inside
    /// [`Gate::gives`].
    pub(super) fn lift_session(&self, place: &SessionPlace, seen: Seen) -> bool {
        self.seals()
            .limits_say(&[Word::Give(Give::Lifted(place_of(place)))], seen.elsewhere)
    }

    /// Forgets the sessions of this machine that are gone, as tmux itself
    /// listed those that are there: their entries go with them.
    pub(super) fn lift_gone(&self, local: &[String]) {
        let seals = self.seals();
        let gone: BTreeSet<Place> = self
            .kept_registers()
            .iter()
            .flat_map(|kept| kept.places())
            .filter(|place| place.profile.is_none() && !local.contains(&place.session))
            .cloned()
            .collect();
        let gone: Vec<Word> = gone
            .into_iter()
            .map(|place| Word::Give(Give::Gone(place)))
            .collect();
        let _ = seals.limits_say(&gone, seals.limits_moment());
    }

    /// Mimir made this session itself: after a loss of the register it is
    /// not one of those nobody knows anything of ([`Limits::after_a_loss`]).
    pub(super) fn session_begun(&self, profile: Option<String>, session: String) {
        let seals = self.seals();
        if self.kept_registers().iter().any(|kept| kept.is_rebuilt()) {
            let began = Give::Began(Place { profile, session });
            let _ = seals.limits_say(&[Word::Give(began)], seals.limits_moment());
        }
    }

    /// A rule is in a bar list from now on.
    pub(super) fn restrict_bar(&self, list: &str, name: String, rule: &[String]) {
        self.restrict(Take::Bar {
            list: list.to_owned(),
            name,
            rules: BTreeSet::from([rule.to_vec()]),
        });
    }

    /// The hook of this machine asks from now on.
    pub(super) fn restrict_hook(&self) {
        self.restrict(Take::HookAsks);
    }

    /// The hook of this machine decides nothing but this list, inside
    /// [`Gate::gives`].
    pub(super) fn lift_hook(&self, list: Option<&str>, seen: Seen) -> bool {
        let give = Give::HookOnlyBar(list.map(str::to_owned));
        self.seals().limits_say(&[Word::Give(give)], seen.elsewhere)
    }

    /// Narrows the levels as they are written to what the register allows.
    pub(super) fn narrow_levels(
        &self,
        levels: &mut BTreeMap<u64, Level>,
        places: &BTreeMap<u64, SessionPlace>,
    ) {
        let lost = self.limits_unreadable();
        let kept = self.kept_registers();
        for (pane, place) in places {
            let place = place_of(place);
            let said = kept.iter().filter_map(|kept| kept.level_at_most(&place));
            let most = if lost {
                Level::Read
            } else {
                said.min().unwrap_or(Level::Run)
            };
            let level = levels.entry(*pane).or_insert(most);
            *level = (*level).min(most);
        }
    }

    /// Whether what the user restricted in sessions was lost: then every
    /// session they did not raise since is at the lowest level, and the page
    /// "AI" says why.
    pub fn limits_lost(&self) -> bool {
        self.seals().limits_lost()
    }

    /// Whether the register was made and does not read: no pane has more
    /// than the lowest level then, and no set is on anywhere.
    pub(super) fn limits_unreadable(&self) -> bool {
        self.seals().limits() == InForce::Unreadable
    }

    /// The register of the vault for a reading of many sessions; `None` where
    /// it says nothing.
    pub(super) fn kept_register(&self) -> Option<Arc<Limits>> {
        match self.seals().limits() {
            InForce::Is(kept) => Some(kept),
            InForce::Nothing | InForce::Unreadable => None,
        }
    }

    /// Every register that restricts something now: the one of the vault, and
    /// the one beside it ([`crate::seal::beside`]). A session has what all of
    /// them allow.
    pub(super) fn kept_registers(&self) -> Vec<Arc<Limits>> {
        self.kept_register()
            .into_iter()
            .chain(self.seals().limits_beside())
            .collect()
    }
}

/// What the register leaves of the sets that are on in a session.
pub(super) fn narrow_sets(kept: &Limits, place: &SessionPlace, on: &mut BTreeSet<String>) {
    if let Some(most) = kept.sets_at_most(&place_of(place)) {
        on.retain(|set| most.contains(set));
    }
}

/// Everything the register restricts in a session: the level if it is not the
/// highest, and the sets that can be on, for a session on a host (on this
/// machine none is on without a choice, so there it restricts nothing).
pub(super) fn restricted(
    kept: &Limits,
) -> impl Iterator<Item = (SessionPlace, Option<Level>, Option<&BTreeSet<String>>)> {
    kept.places().filter_map(|place| {
        let highest = kept
            .level_at_most(place)
            .filter(|highest| *highest < Level::Run);
        let sets = kept.sets_chosen(place).filter(|_| place.profile.is_some());
        let shown = SessionPlace {
            profile: place.profile.clone(),
            session: place.session.clone(),
        };
        (highest.is_some() || sets.is_some()).then_some((shown, highest, sets))
    })
}

/// The mode an entry about this machine's hook says, for the word beside its
/// seal.
pub(super) fn list_of_mode(content: &Value) -> Option<Option<String>> {
    serde_json::from_value::<crate::bar_sets::LocalMode>(content.clone())
        .ok()
        .map(|mode| mode.bar_set)
}
