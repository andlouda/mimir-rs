//! What the user restricted, as one model: the highest level and the sets of
//! approvals of a session, the bar lists, and whether the checking hook of
//! this machine asks (`docs/SPEC.md`, "Eine Einschränkung endet nur durch
//! deinen Klick"; decision 18 of 25 December 2026).
//!
//! # Why a model of its own
//!
//! These restrictions were kept as entries of the store with seals beside
//! them, and four reviews in a row found another way to lose one: a file that
//! went, changed, stood twice, or said another session. Here a restriction
//! has a key, what it is about, and the state is changed by the words of the
//! user alone:
//!
//! - [`Take`] restricts. It names what goes, never what is left, and is
//!   applied to the state as it is at that moment. It never allows more.
//! - [`Give`] lifts. It changes exactly what it names.
//! - [`Note`] is what a file outside the vault says. It narrows what is in
//!   force and is never written into the state by being read.
//!
//! There is no other way to change a [`Limits`]. This module is pure: no
//! disk, no vault, no clock. Where it is kept is [`register`]'s; how it is
//! made from the entries and seals of before, and follows them until they go,
//! is [`moved`]'s.

use std::collections::{BTreeMap, BTreeSet};

use mimir_judge::bar::{destructive, MAX_BARS};
use mimir_proto::control::Level;

use crate::audit::is_profile_id;
use crate::bar_sets::MAX_BAR_LISTS;

mod machine;
pub(crate) mod moved;
pub mod register;
mod words;
pub(crate) mod writes;

pub use machine::{
    machine_levels, machine_taken, machine_taken_by_word, standing, MachineInForce, MachineItem,
    Standing,
};

/// The most sessions with a restriction of their own.
pub const MAX_SESSIONS: usize = 120;
/// The most bar lists, and rules in one, where several states came together
/// ([`Take::AsWell`]): each of them was held against [`MAX_BAR_LISTS`] and
/// [`MAX_BARS`], and none of their rules may be dropped for want of room.
const MAX_LISTS_TOGETHER: usize = 4 * MAX_BAR_LISTS;
const MAX_RULES_TOGETHER: usize = 4 * MAX_BARS;

/// The words of one rule of a bar list.
pub type Rule = Vec<String>;

/// The session a restriction is about: the profile of its host (`None` on
/// this machine) and its name.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Place {
    pub profile: Option<String>,
    pub session: String,
}

/// A session as it is now, for a reading.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shown {
    pub place: Place,
    /// When the session was made, as its host says; `None` until it did.
    pub made: Option<u64>,
    /// The core itself made this session, and did not find it running.
    pub ours: bool,
    /// The sets the profile of the host switches on right now, as far as its
    /// seal vouches for them; none where that cannot be told.
    pub by_profile: BTreeSet<String>,
}

/// What is kept for one session.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
struct Session {
    /// The making of the session its sets were chosen for. In another one,
    /// or with none, `sets` only narrows what the profile switches on.
    made: Option<u64>,
    /// `None`: the user never chose a level here.
    highest: Option<Level>,
    /// `None`: the user never chose sets here, and the profile decides.
    sets: Option<BTreeSet<String>>,
    /// Only after a loss ([`Limits::after_a_loss`]): Mimir made the session
    /// since, so what is not said here was never restricted. Without it, it
    /// is not known, and the strictest holds.
    known: bool,
}

/// What can be on where nothing can be said.
static NO_SETS: BTreeSet<String> = BTreeSet::new();

impl Session {
    /// It has what a session has in which the user never restricted
    /// anything.
    fn says_nothing(&self) -> bool {
        self.sets.is_none()
            && match self.highest {
                Some(highest) => highest == Level::Run,
                None => self.known,
            }
    }
}

/// What the checking hook of this machine does.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Hook {
    /// It asks at dangers.
    #[default]
    Asks,
    /// It decides nothing but a bar list: this one of the user's, or the
    /// list that comes with Mimir.
    OnlyBar(Option<String>),
}

/// One bar list as the user made it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
struct BarList {
    name: String,
    /// What is known of it.
    rules: BTreeSet<Rule>,
    /// The rules that come with Mimir, without those above, where a word named
    /// some rules of a list this state knew nothing of: it cannot say that the
    /// list has no others. Empty where the whole list was said. They are not
    /// the user's word, so they are kept apart from it: who has the list
    /// itself needs only what the user said ([`Limits::bars_of`]).
    own: BTreeSet<Rule>,
}

impl BarList {
    /// A list nothing was known of until now.
    fn unknown(name: &str) -> Self {
        Self {
            name: name.to_owned(),
            rules: BTreeSet::new(),
            own: own_rules(),
        }
    }

    fn add(&mut self, rules: &BTreeSet<Rule>) {
        self.rules.extend(rules.iter().cloned());
        self.own.retain(|rule| !rules.contains(rule));
    }
}

/// The rules that come with Mimir.
fn own_rules() -> BTreeSet<Rule> {
    destructive().into_iter().collect()
}

/// Everything the user restricted.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Limits {
    /// The state was lost and made anew when nobody remembered it: a session
    /// that may be older than that has no right of its own until the user
    /// gives it one.
    rebuilt: bool,
    /// `None`: the user never said a word about it, and it asks. That they said
    /// it asks is kept apart: beside the vault, where a state is no whole
    /// register, only that holds back what the one in the vault allows.
    hook: Option<Hook>,
    sessions: BTreeMap<Place, Session>,
    bars: BTreeMap<String, BarList>,
    /// What is about no session, but this machine.
    machine: machine::Machine,
}

/// A word of the user's that restricts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Take {
    /// No more than this level in the session.
    AtMost(Shown, Level),
    /// This set off in the session. Where nothing was chosen there yet, what
    /// its profile switches on now is all that can be on from here on.
    SetOff(Shown, String),
    /// Every set off in the session: its pane was isolated.
    AllSetsOff(Place),
    /// No other sets than these in the session. Switches none of them on.
    /// Where nothing was chosen there yet, they bound what its profile
    /// switches on now, as with [`Take::SetOff`].
    NoOthers(Shown, BTreeSet<String>),
    /// The pane of the session is gone: what was switched on in it ends, and
    /// what was switched off stays.
    LetGo(Place),
    /// Whatever another state restricts is restricted here as well: the one
    /// kept beside the vault ([`crate::seal`]). Where that one was lost, the
    /// strictest.
    AsWell(Box<Limits>),
    /// This level is off on the whole machine, also after a restart.
    MachineLevelOff(Level),
    /// What the user allowed for good rests: it is kept and allows nothing.
    StandingHeld,
    /// The hook of this machine asks.
    HookAsks,
    /// These rules are in the list as well. A list that is not kept yet gets
    /// this name, and the rules that come with Mimir hold on beside these:
    /// they held for it before ([`bar`]).
    Bar {
        list: String,
        name: String,
        rules: BTreeSet<Rule>,
    },
}

/// A word of the user's that lifts something.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Give {
    /// This is the highest level in the session.
    Level(Place, Level),
    /// This set on in the session, which has to say when it was made.
    SetOn(Shown, String),
    /// Nothing is restricted in the session any more, and nothing the user
    /// switched on there is left: its profile decides. After a loss a
    /// session that may be older has no set until the user switches it on.
    Lifted(Place),
    /// The session is gone: nothing is kept for it. After a loss one of its
    /// name is a session nobody knows.
    Gone(Place),
    /// Mimir made this session itself after a loss, and nothing is kept for
    /// one of its name: nothing was ever restricted in it. Said of any other
    /// session it changes nothing.
    Began(Place),
    /// The hook decides nothing but this list.
    HookOnlyBar(Option<String>),
    /// These rules, as the page showed them, leave the list. One without a
    /// rule left goes.
    Unbar { list: String, rules: BTreeSet<Rule> },
    /// The user deleted the list: nothing is kept for it.
    BarGone(String),
    /// This level is not held back on the machine any more. It is not switched
    /// on by it.
    MachineLevel(Level),
    /// What the user allowed for good counts again.
    StandingCounts,
}

/// What an entry outside the vault says. It can only restrict.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Note {
    /// No more than this level, and no other sets than these.
    Session {
        place: Place,
        highest: Option<Level>,
        sets: Option<BTreeSet<String>>,
    },
    HookAsks,
    Bar {
        list: String,
        rules: BTreeSet<Rule>,
    },
    /// It says neither what it is about nor what it restricts: every session
    /// is at the lowest level and has no set.
    Unreadable,
}

/// What a register that stands may take in of a state nothing vouches for
/// ([`Limits::parted`]).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Known {
    /// The sessions an open pane shows, or the register knows.
    pub(crate) places: BTreeSet<Place>,
    /// The bar lists the register knows.
    pub(crate) lists: BTreeSet<String>,
    /// What this run took itself on the machine.
    pub(crate) machine: BTreeSet<MachineItem>,
    /// This run itself had the hook ask again.
    pub(crate) hook: bool,
}

/// Why a word was not applied. Nothing changed then.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refused {
    /// [`MAX_SESSIONS`] sessions have a restriction already, or there are as
    /// many bar lists, or rules in one, as there may be.
    NoRoom,
    /// The host has not said yet when the session was made, so a set cannot
    /// be switched on for it.
    NotMadeYet,
}

impl Limits {
    /// The state to begin with where the one there was is lost and nobody
    /// remembers it.
    pub fn after_a_loss() -> Self {
        Self {
            rebuilt: true,
            ..Self::default()
        }
    }

    /// The same, with counts of takings nobody remembers: they go on from here
    /// ([`writes::count_begins`]), above every one a window may have noted.
    pub(crate) fn counting_from(mut self, begins: u64) -> Self {
        self.machine = self.machine.counting_from(begins);
        self
    }

    /// Whether its counts are such that a file without a key is believed.
    pub(crate) fn counts_are_believed(&self) -> bool {
        self.machine.is_believed()
    }

    /// Applies a word that restricts. For every session, list and the hook
    /// alike, no more is in force afterwards than before.
    pub fn take(&mut self, take: &Take) -> Result<(), Refused> {
        match take {
            Take::AtMost(shown, highest) => {
                let now = level(Some(self), &[], shown);
                self.session(&shown.place)?.highest = Some(now.min(*highest));
            }
            // When the session was made is left as it is: a word that takes
            // never turns what only narrows into a choice that gives.
            Take::SetOff(shown, set) => {
                let first = self.chosen(shown);
                let kept = self.session(&shown.place)?;
                kept.sets.get_or_insert(first).remove(set);
            }
            Take::AllSetsOff(place) => {
                self.session(place)?.sets = Some(BTreeSet::new());
            }
            Take::NoOthers(shown, these) => {
                let first = self.chosen(shown);
                let kept = self.session(&shown.place)?;
                kept.sets
                    .get_or_insert(first)
                    .retain(|set| these.contains(set));
            }
            Take::LetGo(place) => {
                if let Some(kept) = self.sessions.get_mut(place) {
                    kept.made = None;
                }
            }
            Take::AsWell(other) => self.restrict_as_well(other)?,
            Take::MachineLevelOff(level) => self.machine.take(MachineItem::Level(*level)),
            Take::StandingHeld => self.machine.take(MachineItem::Standing),
            Take::HookAsks => self.hook = Some(Hook::Asks),
            Take::Bar { list, name, rules } => {
                let mut kept = match self.bars.get(list) {
                    Some(kept) => kept.clone(),
                    None if self.bars.len() >= MAX_BAR_LISTS => return Err(Refused::NoRoom),
                    None => BarList::unknown(name),
                };
                kept.add(rules);
                if kept.rules.len() > MAX_BARS {
                    return Err(Refused::NoRoom);
                }
                self.bars.insert(list.clone(), kept);
            }
        }
        Ok(())
    }

    /// The same for a state that says by itself what is taken where `there`
    /// holds, to be put beside it ([`Take::AsWell`]). A word about sets leaves
    /// what the user chose in that session there, without what goes: by itself
    /// it would take every other set of the choice as well.
    pub(crate) fn take_apart(&mut self, take: &Take, there: &Self) -> Result<(), Refused> {
        let place = match take {
            Take::SetOff(shown, _) | Take::NoOthers(shown, _) => Some(&shown.place),
            Take::LetGo(place) => Some(place),
            _ => None,
        };
        let chosen = place.and_then(|place| Some((place, there.sessions.get(place)?)));
        if let Some((place, kept)) = chosen.filter(|(_, kept)| kept.sets.is_some()) {
            let mine = self.session(place)?;
            if mine.sets.is_none() {
                mine.sets.clone_from(&kept.sets);
                mine.made = kept.made;
            }
        }
        self.take(take)
    }

    /// In every session what both allow. One that only one of them knows is
    /// what the other says of any session: nothing, or after a loss the
    /// strictest.
    fn restrict_as_well(&mut self, other: &Limits) -> Result<(), Refused> {
        let places: BTreeSet<&Place> = self.places().chain(other.places()).collect();
        let mut sessions = BTreeMap::new();
        for place in places {
            let (ours, theirs) = (self.sessions.get(place), other.sessions.get(place));
            let made = |kept: Option<&Session>| {
                kept.filter(|kept| kept.sets.is_some())
                    .map(|kept| kept.made)
            };
            let sets = match (self.sets_at_most(place), other.sets_at_most(place)) {
                (Some(ours), Some(theirs)) => Some(ours.intersection(theirs).cloned().collect()),
                (ours, theirs) => ours.or(theirs).cloned(),
            };
            let kept = Session {
                // What only the other one switched on is not on by this.
                made: match (made(ours), made(theirs)) {
                    (Some(ours), None) => ours,
                    (Some(ours), Some(theirs)) if ours == theirs => ours,
                    _ => None,
                },
                highest: self
                    .level_at_most(place)
                    .into_iter()
                    .chain(other.level_at_most(place))
                    .min(),
                sets,
                known: !self.is_lost(ours) && !other.is_lost(theirs),
            };
            let takes_room = !kept.says_nothing() || self.rebuilt || other.rebuilt;
            if takes_room {
                sessions.insert(place.clone(), kept);
            }
        }
        if sessions.len() > MAX_SESSIONS {
            return Err(Refused::NoRoom);
        }
        let bars = self.bars_as_well(other)?;
        self.sessions = sessions;
        self.bars = bars;
        self.machine = self
            .machine
            .as_well(&other.machine, (self.rebuilt, other.rebuilt));
        if other.says_hook_asks() {
            self.hook = Some(Hook::Asks);
        }
        self.rebuilt |= other.rebuilt;
        Ok(())
    }

    /// Every rule either of them knows, of every list.
    fn bars_as_well(&self, other: &Limits) -> Result<BTreeMap<String, BarList>, Refused> {
        let mut bars = self.bars.clone();
        for (id, theirs) in &other.bars {
            bars.entry(id.clone())
                .or_insert_with(|| BarList::unknown(&theirs.name))
                .add(&theirs.rules);
        }
        let fits = bars.len() <= MAX_LISTS_TOGETHER
            && bars
                .values()
                .all(|list| list.rules.len() <= MAX_RULES_TOGETHER);
        fits.then_some(bars).ok_or(Refused::NoRoom)
    }

    /// Whether the user said that the hook asks and nothing else since, or
    /// nobody knows.
    fn says_hook_asks(&self) -> bool {
        match &self.hook {
            Some(hook) => *hook == Hook::Asks,
            None => self.rebuilt,
        }
    }

    /// Whether this state, which is no whole register, lets the hook decide
    /// nothing but this list.
    pub(crate) fn lets_hook_only_bar(&self, list: Option<&str>) -> bool {
        match &self.hook {
            Some(Hook::OnlyBar(said)) => said.as_deref() == list,
            Some(Hook::Asks) | None => !self.says_hook_asks(),
        }
    }

    /// Whether it says anything a state in which nothing was ever restricted
    /// does not: a count of takings has to be kept as well.
    pub(crate) fn says_something(&self) -> bool {
        self.restricts() || self.machine.has_counted()
    }

    /// Whether anything is held back by it now.
    pub(crate) fn restricts(&self) -> bool {
        self.rebuilt
            || self.says_hook_asks()
            || self.machine.takes_something()
            || self.bars.values().any(|list| !list.rules.is_empty())
            || self.sessions.values().any(|kept| !kept.says_nothing())
    }

    /// Applies a word that lifts something: exactly what it names changes.
    pub fn give(&mut self, give: &Give) -> Result<(), Refused> {
        match give {
            Give::Level(place, highest) => {
                self.session(place)?.highest = Some(*highest);
                self.tidy(place);
            }
            Give::SetOn(shown, set) => {
                if shown.made.is_none() {
                    return Err(Refused::NotMadeYet);
                }
                let mut on = self.chosen(shown);
                on.insert(set.clone());
                let kept = self.session(&shown.place)?;
                kept.sets = Some(on);
                kept.made = shown.made;
            }
            Give::Lifted(place) => {
                let kept = self.session(place)?;
                *kept = Session {
                    highest: Some(Level::Run),
                    known: kept.known,
                    ..Session::default()
                };
                self.tidy(place);
            }
            Give::Gone(place) => {
                self.sessions.remove(place);
            }
            Give::Began(place) => {
                if self.rebuilt && !self.sessions.contains_key(place) {
                    // Makes room as any other session does: those that came
                    // and went must not keep the next one at level 1.
                    self.session(place)?.known = true;
                }
            }
            Give::HookOnlyBar(list) => self.hook = Some(Hook::OnlyBar(list.clone())),
            Give::Unbar { list, rules } => {
                if let Some(kept) = self.bars.get_mut(list) {
                    kept.rules.retain(|rule| !rules.contains(rule));
                    kept.own.retain(|rule| !rules.contains(rule));
                    if kept.rules.is_empty() && kept.own.is_empty() {
                        self.bars.remove(list);
                    }
                }
            }
            Give::BarGone(list) => {
                self.bars.remove(list);
            }
            Give::MachineLevel(level) => {
                self.machine.give(MachineItem::Level(*level), self.rebuilt);
            }
            Give::StandingCounts => self.machine.give(MachineItem::Standing, self.rebuilt),
        }
        Ok(())
    }

    fn session(&mut self, place: &Place) -> Result<&mut Session, Refused> {
        if !self.sessions.contains_key(place) && self.sessions.len() >= MAX_SESSIONS {
            // One that is kept only because nothing is restricted in it
            // makes room: without it the strictest holds there.
            let free = self.sessions.iter().find(|(_, kept)| kept.says_nothing());
            let free = free.map(|(place, _)| place.clone());
            self.sessions.remove(&free.ok_or(Refused::NoRoom)?);
        }
        Ok(self.sessions.entry(place.clone()).or_default())
    }

    /// A session with the highest level and no choice of sets has what one
    /// has that is not kept: it takes no place. Not after a loss, where one
    /// that is not kept has nothing.
    fn tidy(&mut self, place: &Place) {
        let says_nothing = self.sessions.get(place).is_some_and(Session::says_nothing);
        if says_nothing && !self.rebuilt {
            self.sessions.remove(place);
        }
    }

    /// The level the user chose for the session, if they did. As
    /// [`Limits::sets_at_most`] for whoever reads the state beside the
    /// entries of before ([`moved`]).
    pub(crate) fn level_at_most(&self, place: &Place) -> Option<Level> {
        let kept = self.sessions.get(place);
        let said = kept.and_then(|kept| kept.highest);
        said.or_else(|| self.is_lost(kept).then_some(Level::Read))
    }

    /// The sets that can be on in the session, if the user ever chose any
    /// there; whether they are is not said by it.
    pub(crate) fn sets_at_most(&self, place: &Place) -> Option<&BTreeSet<String>> {
        let kept = self.sessions.get(place);
        let said = kept.and_then(|kept| kept.sets.as_ref());
        said.or_else(|| self.is_lost(kept).then_some(&NO_SETS))
    }

    /// The sets the user chose in the session, without what holds only
    /// because nobody knows it ([`Limits::sets_at_most`]).
    pub(crate) fn sets_chosen(&self, place: &Place) -> Option<&BTreeSet<String>> {
        self.sessions.get(place)?.sets.as_ref()
    }

    /// Whether the state was lost and made anew when nobody remembered it.
    pub(crate) fn is_rebuilt(&self) -> bool {
        self.rebuilt
    }

    /// Whether nothing has more by this state than by the other one: the
    /// other adds nothing to it.
    pub(crate) fn restricts_no_less_than(&self, other: &Self) -> bool {
        let level =
            |limits: &Self, place: &Place| limits.level_at_most(place).unwrap_or(Level::Run);
        (self.rebuilt || !other.rebuilt)
            && self
                .machine
                .takes_no_less_than(&other.machine, (self.rebuilt, other.rebuilt))
            && (self.says_hook_asks() || !other.says_hook_asks())
            && other
                .bars
                .iter()
                .all(|(id, list)| self.bars_of(id).is_superset(&list.rules))
            && self.places().chain(other.places()).all(|place| {
                let sets = match (self.sets_at_most(place), other.sets_at_most(place)) {
                    (_, None) => true,
                    (None, Some(_)) => false,
                    (Some(ours), Some(theirs)) => ours.is_subset(theirs),
                };
                sets && level(self, place) <= level(other, place)
            })
    }

    /// This in two: what is about the sessions, bar lists and items `known`
    /// names, and the rest.
    pub(crate) fn parted(&self, known: &Known) -> (Self, Self) {
        let machine = self.machine.parted(&known.machine);
        let part = |mine: bool| Self {
            machine: if mine { machine.0 } else { machine.1 },
            rebuilt: self.rebuilt,
            // What lifts it is no restriction, and is in neither.
            hook: (self.says_hook_asks() && known.hook == mine).then_some(Hook::Asks),
            sessions: self
                .sessions
                .iter()
                .filter(|(place, _)| known.places.contains(place) == mine)
                .map(|(place, kept)| (place.clone(), kept.clone()))
                .collect(),
            bars: self
                .bars
                .iter()
                .filter(|(id, _)| known.lists.contains(*id) == mine)
                .map(|(id, list)| (id.clone(), list.clone()))
                .collect(),
        };
        (part(true), part(false))
    }

    /// Everything but the bar lists, and the bar lists by themselves: they are
    /// kept in two secrets.
    pub(crate) fn bars_apart(mut self) -> (Self, Self) {
        let bars = Self {
            bars: std::mem::take(&mut self.bars),
            ..Self::default()
        };
        (self, bars)
    }

    /// As it is kept beside the vault, and reads back from there
    /// ([`crate::seal::beside`]): no list the user put no rule in, and none
    /// under an id Mimir gives no list.
    pub(crate) fn kept_beside(mut self) -> Self {
        self.machine = self.machine.believed();
        self.bars
            .retain(|id, list| is_profile_id(id) && !list.rules.is_empty());
        self
    }

    /// Every bar list anything is kept of.
    pub(crate) fn lists(&self) -> impl Iterator<Item = &String> {
        self.bars.keys()
    }

    /// The rules this state adds to whatever else says what a list bars, for
    /// whoever reads the list with its entry and its seal
    /// ([`crate::bar_sets::read_bar`]); by itself a state says [`bar`].
    pub(crate) fn bars_of(&self, list: &str) -> BTreeSet<Rule> {
        let kept = self.bars.get(list);
        kept.map(|kept| kept.rules.clone()).unwrap_or_default()
    }

    /// The bar lists of another state in the place of these.
    pub(crate) fn with_bars_of(mut self, other: Limits) -> Self {
        self.bars = other.bars;
        self
    }

    /// Whether what is not said of a session was lost with the state before.
    fn is_lost(&self, kept: Option<&Session>) -> bool {
        self.rebuilt && !kept.is_some_and(|kept| kept.known)
    }

    /// Whether anything is kept for this session.
    pub(crate) fn names(&self, place: &Place) -> bool {
        self.sessions.contains_key(place)
    }

    /// Every session with a level or a choice of sets.
    pub(crate) fn places(&self) -> impl Iterator<Item = &Place> {
        self.sessions.keys()
    }

    /// What the state itself has on in this session, without any note.
    fn chosen(&self, shown: &Shown) -> BTreeSet<String> {
        let kept = self.sessions.get(&shown.place);
        match kept.and_then(|kept| Some((kept.made, kept.sets.as_ref()?))) {
            Some((made, sets)) if made.is_some() && made == shown.made => sets.clone(),
            Some((_, sets)) => shown.by_profile.intersection(sets).cloned().collect(),
            None if self.is_lost(kept) && !shown.ours => BTreeSet::new(),
            None => shown.by_profile.clone(),
        }
    }
}

/// The highest level in this session. `limits` is `None` where the state
/// cannot be read: the strictest holds then, here and in every reading.
pub fn level(limits: Option<&Limits>, notes: &[Note], shown: &Shown) -> Level {
    let Some(limits) = limits else {
        return Level::Read;
    };
    let kept = limits.sessions.get(&shown.place);
    let unknown = if limits.is_lost(kept) && !shown.ours {
        Level::Read
    } else {
        Level::Run
    };
    notes
        .iter()
        .filter_map(|note| match note {
            Note::Session { place, highest, .. } if *place == shown.place => *highest,
            Note::Unreadable => Some(Level::Read),
            _ => None,
        })
        .fold(
            kept.and_then(|kept| kept.highest).unwrap_or(unknown),
            Level::min,
        )
}

/// The sets that are on in this session.
pub fn sets(limits: Option<&Limits>, notes: &[Note], shown: &Shown) -> BTreeSet<String> {
    let Some(limits) = limits else {
        return BTreeSet::new();
    };
    let mut on = limits.chosen(shown);
    for note in notes {
        match note {
            Note::Session {
                place,
                sets: Some(sets),
                ..
            } if *place == shown.place => on.retain(|set| sets.contains(set)),
            Note::Unreadable => on.clear(),
            _ => {}
        }
    }
    on
}

/// What the checking hook of this machine does.
pub fn hook(limits: Option<&Limits>, notes: &[Note]) -> Hook {
    match limits {
        Some(limits) if !notes.contains(&Note::HookAsks) => limits.hook.clone().unwrap_or_default(),
        _ => Hook::Asks,
    }
}

/// What this bar list bars: its rules and those of every note about it. The
/// rules that come with Mimir hold beside them where the state has no such
/// list, so that a list nobody knows never bars less than none would.
pub fn bar(limits: Option<&Limits>, notes: &[Note], list: &str) -> BTreeSet<Rule> {
    let kept = limits.and_then(|limits| limits.bars.get(list));
    let mut rules = kept.map_or_else(own_rules, |kept| {
        kept.rules.union(&kept.own).cloned().collect()
    });
    for note in notes {
        match note {
            Note::Bar {
                list: of,
                rules: more,
            } if of == list => rules.extend(more.iter().cloned()),
            _ => {}
        }
    }
    rules
}

/// The name of a list the user made.
pub fn bar_name<'a>(limits: &'a Limits, list: &str) -> Option<&'a str> {
    limits.bars.get(list).map(|kept| kept.name.as_str())
}
