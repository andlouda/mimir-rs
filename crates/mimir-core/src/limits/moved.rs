//! What the entries and seals of before say the user restricted, as the
//! register takes it over (`docs/SPEC.md`, "Eine Einschränkung endet nur
//! durch deinen Klick"; step 4 of `target/m2/restrict/BUILD-PLAN.md`).
//!
//! Until those entries go, both are there: whoever asks gets the stricter of
//! the two, the entries of before are written as ever, and the register
//! follows them by words:
//!
//! - what they restrict and the register does not is taken in, whenever the
//!   vault opens and at every click ([`Old::missing_in`]);
//! - what a click of the user's lifted in them is lifted in the register by
//!   that click ([`Old::lifted_since`]), and by nothing else: an entry or a
//!   seal that is gone lifts nothing.
//!
//! [`Old`] is read from the seals alone (`crate::access::sealed_limits`):
//! what a file says without its seal holds as it did, and never gets in here
//! (finding D5: planted entries must not fill the register).

use std::collections::{BTreeMap, BTreeSet};

use mimir_judge::bar::MAX_BARS;
use mimir_proto::control::Level;

use super::register::Word;
use super::{BarList, Give, Hook, Limits, Place, Rule, Session, Shown, Take};
use super::{MAX_BAR_LISTS, MAX_SESSIONS};

/// A choice of sets for one session.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Choice {
    /// When the session it was made for was made; `None` where that cannot
    /// be told, and then nothing is on by it.
    pub(crate) made: Option<u64>,
    pub(crate) sets: BTreeSet<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Old {
    pub(crate) levels: BTreeMap<Place, Level>,
    pub(crate) choices: BTreeMap<Place, Choice>,
    /// Name and rules of each list, by its id.
    pub(crate) bars: BTreeMap<String, (String, BTreeSet<Rule>)>,
    /// `None`: the hook of this machine asks, or nobody told.
    pub(crate) only_bar: Option<Option<String>>,
}

impl Old {
    /// The register to begin with. What there is no room for stays with its
    /// entries: sessions beyond [`MAX_SESSIONS`], those with the highest
    /// level first, and lists longer than one may be.
    pub(crate) fn as_limits(&self) -> Limits {
        let places: BTreeSet<&Place> = self.levels.keys().chain(self.choices.keys()).collect();
        let mut sessions: Vec<(&Place, Session)> = places
            .into_iter()
            .map(|place| {
                let choice = self.choices.get(place);
                let kept = Session {
                    made: choice.and_then(|choice| choice.made),
                    highest: self.levels.get(place).copied(),
                    sets: choice.map(|choice| choice.sets.clone()),
                    known: false,
                };
                (place, kept)
            })
            .collect();
        sessions.sort_by_key(|(_, kept)| kept.highest.unwrap_or(Level::Run));
        Limits {
            rebuilt: false,
            hook: self.only_bar.clone().map_or(Hook::Asks, Hook::OnlyBar),
            sessions: sessions
                .into_iter()
                .take(MAX_SESSIONS)
                .map(|(place, kept)| (place.clone(), kept))
                .collect(),
            bars: self
                .bars
                .iter()
                .filter(|(_, (_, rules))| rules.len() <= MAX_BARS)
                .take(MAX_BAR_LISTS)
                .map(|(id, (name, rules))| {
                    let list = BarList {
                        name: name.clone(),
                        rules: rules.clone(),
                    };
                    (id.clone(), list)
                })
                .collect(),
        }
    }

    /// The same without a word on any level.
    pub(crate) fn without_levels(mut self) -> Self {
        self.levels.clear();
        self
    }

    /// Leaves the longest bar list out; `false` if there is none.
    pub(crate) fn drop_longest_bar(&mut self) -> bool {
        let longest = self
            .bars
            .iter()
            .max_by_key(|(_, (_, rules))| rules.iter().flatten().map(String::len).sum::<usize>())
            .map(|(id, _)| id.clone());
        longest.is_some_and(|id| self.bars.remove(&id).is_some())
    }

    /// Whether the register says everything of this that it can hold. It may
    /// have more bar rules: those of another window.
    pub(crate) fn is_kept_in(&self, kept: &Limits) -> bool {
        let wanted = self.as_limits();
        wanted.sessions == kept.sessions
            && wanted.hook == kept.hook
            && wanted.bars.iter().all(|(id, list)| {
                kept.bars
                    .get(id)
                    .is_some_and(|kept| kept.rules.is_superset(&list.rules))
            })
    }

    /// The words that take in what this restricts and the register does not.
    /// Never one that lifts.
    pub(crate) fn missing_in(&self, kept: &Limits) -> Vec<Word> {
        let mut words = Vec::new();
        for (place, highest) in &self.levels {
            if *highest < kept.level_at_most(place).unwrap_or(Level::Run) {
                words.push(Take::AtMost(shown(place, None), *highest));
            }
        }
        for (place, choice) in &self.choices {
            let bounded = kept
                .sets_at_most(place)
                .is_some_and(|sets| sets.is_subset(&choice.sets));
            if !bounded {
                words.push(no_others(place, &choice.sets));
            }
        }
        for (id, (name, rules)) in &self.bars {
            let there = kept
                .bars
                .get(id)
                .is_some_and(|kept| kept.rules.is_superset(rules));
            // A new list begins with Mimir's own rules, which it bars more
            // by than this one: only what a click makes shorter is taken out
            // of it again.
            if !there {
                words.push(Take::Bar {
                    list: id.clone(),
                    name: name.clone(),
                    rules: rules.clone(),
                });
            }
        }
        words.into_iter().map(Word::Take).collect()
    }

    /// The words that lift what `self` restricts and `now` does not any
    /// more: said by the click of the user's between the two.
    pub(crate) fn lifted_since(&self, now: &Old) -> Vec<Word> {
        let mut words = Vec::new();
        for (place, before) in &self.levels {
            let after = now.levels.get(place).copied().unwrap_or(Level::Run);
            if after > *before {
                words.push(Give::Level(place.clone(), after));
            }
        }
        for (place, choice) in &now.choices {
            let before = self.choices.get(place);
            // What was on before was there without this click.
            let mut new = choice.clone();
            if let Some(before) = before.filter(|before| before.made == choice.made) {
                new.sets.retain(|set| !before.sets.contains(set));
            }
            words.extend(switched_on(place, &new));
        }
        for (id, (_, before)) in &self.bars {
            let none = BTreeSet::new();
            let after = now.bars.get(id).map_or(&none, |(_, rules)| rules);
            let gone: BTreeSet<Rule> = before.difference(after).cloned().collect();
            if !gone.is_empty() {
                words.push(Give::Unbar {
                    list: id.clone(),
                    rules: gone,
                });
            }
        }
        words.into_iter().map(Word::Give).collect()
    }

    /// The register from this, and no less strict than `known`.
    pub(crate) fn tightened_by(&self, known: Option<&Limits>) -> Limits {
        let mut limits = self.as_limits();
        let Some(known) = known else {
            return limits;
        };
        for (place, session) in &known.sessions {
            // One there is no room for stays with its entries.
            if let Some(highest) = session.highest {
                let _ = limits.take(&Take::AtMost(shown(place, None), highest));
            }
            if let Some(sets) = &session.sets {
                let _ = limits.take(&no_others(place, sets));
            }
        }
        for (id, list) in &known.bars {
            let _ = limits.take(&Take::Bar {
                list: id.clone(),
                name: list.name.clone(),
                rules: list.rules.clone(),
            });
        }
        limits
    }
}

/// The words that make this choice the one of the session, as far as it
/// switches on; one whose session cannot be told switches nothing on.
pub(crate) fn switched_on(place: &Place, choice: &Choice) -> Vec<Give> {
    if choice.made.is_none() {
        return Vec::new();
    }
    choice
        .sets
        .iter()
        .map(|set| Give::SetOn(shown(place, choice.made), set.clone()))
        .collect()
}

/// The word that leaves no other sets than these in a session.
pub(crate) fn no_others(place: &Place, sets: &BTreeSet<String>) -> Take {
    let mut shown = shown(place, None);
    shown.by_profile.clone_from(sets);
    Take::NoOthers(shown, sets.clone())
}

/// A session for a word that names everything it is about: what the profile
/// of its host switches on is left out, so nothing is on by it.
pub(crate) fn shown(place: &Place, made: Option<u64>) -> Shown {
    Shown {
        place: place.clone(),
        made,
        ours: false,
        by_profile: BTreeSet::new(),
    }
}
