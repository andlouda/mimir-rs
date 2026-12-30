//! What the user restricted, in the register of the vault beside the entries
//! and seals of before (`docs/SPEC.md`, "Eine Einschränkung endet nur durch
//! deinen Klick"; [`crate::limits`]).
//!
//! The entries hold beside it, and the stricter one counts. Every place that
//! restricts writes the entry as it did and says the word to the register
//! beside it; the readings of the highest level, of the sets of a pane, of the
//! bar lists and of the mode of this machine's hook ask both.
//!
//! Lifting has one door, [`Gate::gives`]: what the click changed in the
//! seals is changed in the register, and nothing an entry or a seal loses in
//! another way is. Three paths beside it lift nothing the user set: a session
//! of this machine that tmux says is gone ([`Gate::lift_gone`], as its entry
//! goes), the register made anew after a loss, which begins with nothing
//! allowed where nobody knows what stood there, and a session Mimir makes
//! itself after that ([`Gate::session_begun`]).

use std::collections::BTreeSet;
use std::sync::Arc;

use mimir_proto::control::Level;
use serde_json::Value;

use super::sets::PaneSetsValue;
use super::{Gate, LevelValue, PaneSession, SessionPlace, Yes, PANE_LEVEL_KIND};
use crate::bar_sets::{rules_known_in, BAR_KIND};
use crate::limits::moved::{no_others, shown, switched_on, Choice, Old};
use crate::limits::register::{Moment, Word};
use crate::limits::{Give, Limits, Place, Take};
use crate::seal::beside::goes_without;
use crate::seal::limits::InForce;
use crate::seal::{HowKept, Opened, Reading};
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
    /// Read from the vault: another window may have lifted since what is in
    /// memory here, and it would be restricted again for good.
    pub(super) fn old_limits(&self) -> Option<Old> {
        match self.seals().read_again() {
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
        if !seals.limits_may_be_made() {
            return;
        }
        let made_now = seals.make_limits(&old);
        self.take_in(&old, !made_before);
        // What waited beside the vault: a level lowered while it was locked,
        // and all of a vault that ended before this one.
        let shown: BTreeSet<Place> = self.state().places.values().map(place_of).collect();
        seals.limits_absorb(made_now, &shown);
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
            self.take_in(&old, false);
        }
    }

    fn take_in(&self, old: &Old, stays: bool) {
        let seals = self.seals();
        if let InForce::Is(kept) = seals.limits() {
            seals.limits_take_in(&old.missing_in(&kept), stays);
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
    /// entry as well, or beside the vault, and is taken in at the next opening.
    ///
    /// Where the turn of all windows did not come the entry is no place for it:
    /// a yes that is in the middle of its write in another window may write over
    /// it, and never looks again. Then it is beside the vault in any case, also
    /// where there is none (finding N1 of the review of `9f0e38b7`).
    fn restrict(&self, take: Take) -> HowKept {
        if self.goes_without_the_turn() {
            return self.seals().limits_take(&[take]);
        }
        self.seals().limits_restrict(take)
    }

    fn goes_without_the_turn(&self) -> bool {
        self.store().is_some_and(|store| goes_without(&store))
    }

    /// The user lowers the level of a session, or gives it one while its
    /// session was not known.
    pub(super) fn restrict_level(&self, place: &SessionPlace, highest: Level) {
        if highest < Level::Run {
            self.restrict(Take::AtMost(shown(&place_of(place), None), highest));
        }
    }

    /// The same where no entry says it: then it is beside the vault, also where
    /// there is none.
    pub(super) fn restrict_level_alone(&self, place: &SessionPlace, highest: Level) {
        if highest < Level::Run {
            let take = Take::AtMost(shown(&place_of(place), None), highest);
            let _ = self.seals().limits_take(&[take]);
        }
    }

    /// A note says this of the level of a session: into the register, if it
    /// takes it now.
    pub(super) fn take_in_level(&self, place: &SessionPlace, highest: Level, stays: bool) {
        if highest < Level::Run {
            let take = Take::AtMost(shown(&place_of(place), None), highest);
            self.seals().limits_take_in(&[Word::Take(take)], stays);
        }
    }

    /// The user raises the level of a session: said as the last step, once the
    /// entries say it. `false` if another window said no meanwhile, or if it
    /// could not be written.
    pub(super) fn lift_level(&self, place: &SessionPlace, highest: Level, yes: Yes<'_>) -> bool {
        let give = Give::Level(place_of(place), highest);
        self.seals().limits_say(&[Word::Give(give)], yes.clicked())
    }

    /// No other sets than these are on in a session.
    pub(super) fn restrict_sets(&self, session: &PaneSession, sets: &BTreeSet<String>) {
        self.restrict(no_others(&place_shown(session), sets));
    }

    /// The same for a session no open pane shows.
    pub(super) fn restrict_sets_at(&self, place: &SessionPlace, sets: &BTreeSet<String>) {
        self.restrict(no_others(&place_of(place), sets));
    }

    /// The same for the session a stored choice names.
    pub(super) fn restrict_sets_of(&self, choice: &PaneSetsValue) {
        let (place, choice) = choice.as_choice();
        self.restrict(no_others(&place, &choice.sets));
    }

    /// A set was switched off in a session, or every set (`None`). `on`: what
    /// was on until then, or what the entry says of it while no seal can be
    /// checked: it only bounds.
    ///
    /// Without the turn of all windows the word is kept beside the vault
    /// whatever is on right now: in the middle of a yes of another window two
    /// choices stand for the session, and nothing is on only until one of them
    /// goes (finding B1 of the review of `w-gv4`).
    pub(super) fn restrict_set(
        &self,
        session: &PaneSession,
        set: Option<&str>,
        on: &BTreeSet<String>,
    ) {
        let place = place_shown(session);
        let kept = self.kept_registers();
        // What was never on takes no place in the register. While the vault is
        // locked nobody can say what was on, and the word is kept beside it.
        let bounds_some = |kept: &Arc<Limits>| {
            kept.sets_at_most(&place)
                .is_some_and(|sets| !sets.is_empty())
        };
        let told = !matches!(self.seals().reading(), Reading::Withheld(_));
        let nothing_on = on.is_empty() && !kept.iter().any(bounds_some);
        // Without a register the entry says it. Both only if nobody else can be
        // writing what stands there.
        let by_entry = kept.is_empty();
        if told && (by_entry || nothing_on) && !self.goes_without_the_turn() {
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

    /// The sets the registers leave of those that can be on in a session;
    /// `None` where none of them bounds it.
    pub(super) fn sets_bound(&self, session: &PaneSession) -> Option<BTreeSet<String>> {
        let place = place_shown(session);
        let mut most: Option<BTreeSet<String>> = None;
        for kept in self.kept_registers() {
            if let Some(sets) = kept.sets_at_most(&place) {
                most = Some(match most {
                    Some(both) => both.intersection(sets).cloned().collect(),
                    None => sets.clone(),
                });
            }
        }
        most
    }

    /// These sets are on in a session by the user's choice and no others,
    /// said inside [`Gate::gives`]. `false` if it may not be said any more.
    pub(super) fn lift_sets(
        &self,
        session: &PaneSession,
        sets: &BTreeSet<String>,
        yes: Yes<'_>,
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
        self.seals().limits_say(&words, yes.clicked())
    }

    /// The user confirmed a choice on the page "AI", inside [`Gate::gives`]:
    /// that is their click for the sets it names. With an open vault the seal
    /// says it, and the register follows ([`Gate::lift_with`]); a register beside
    /// it that bounds the session is told every set here, for it knows only what
    /// was switched off.
    pub(super) fn lift_confirmed_sets(&self, content: &Value, yes: Yes<'_>) -> bool {
        let Ok(choice) = serde_json::from_value::<PaneSetsValue>(content.clone()) else {
            return false;
        };
        let (place, choice) = choice.as_choice();
        let seals = self.seals();
        if matches!(seals.reading(), Reading::Open(_))
            && !seals.registers().beside_bounds_sets(&place)
        {
            return true;
        }
        let words: Vec<Word> = switched_on(&place, &choice)
            .into_iter()
            .map(Word::Give)
            .collect();
        seals.limits_say(&words, yes.clicked())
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

    /// The user lifts everything that is kept for a session, as the last step:
    /// its entries and seals are gone.
    pub(super) fn lift_session(&self, place: &SessionPlace, yes: Yes<'_>) -> bool {
        self.seals()
            .limits_say(&[Word::Give(Give::Lifted(place_of(place)))], yes.clicked())
    }

    /// Forgets the sessions of this machine that are gone, as tmux itself
    /// listed those that are there: their entries go with them. `asked`: what
    /// was known of other windows when tmux was asked. One that restricted
    /// something since may mean a session that began since.
    pub(super) fn lift_gone(&self, local: &[String], asked: Moment) {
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
        let _ = self.seals().limits_say(&gone, asked);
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

    /// Whether a register bars by this rule in a list, whatever its entry and
    /// its seal say.
    pub(super) fn register_bars(&self, list: &str, rule: &[String]) -> bool {
        self.seals().registers().bars(list).contains(rule)
    }

    /// The user takes a rule out of a bar list, as the last step: the shorter
    /// entry has its seal. `false` if it may not be said any more.
    pub(super) fn lift_bar(&self, list: &str, rule: &[String], yes: Yes<'_>) -> bool {
        let give = Give::Unbar {
            list: list.to_owned(),
            rules: BTreeSet::from([rule.to_vec()]),
        };
        self.seals().limits_say(&[Word::Give(give)], yes.clicked())
    }

    /// The user deletes a bar list, or says that it was theirs to go, as the
    /// last step: no register keeps a rule of it.
    pub(super) fn lift_bar_list(&self, list: &str, yes: Yes<'_>) -> bool {
        let give = Give::BarGone(list.to_owned());
        self.seals().limits_say(&[Word::Give(give)], yes.clicked())
    }

    /// The hook of this machine asks from now on.
    pub(super) fn restrict_hook(&self) -> HowKept {
        self.restrict(Take::HookAsks)
    }

    /// The hook of this machine decides nothing but this list, inside
    /// [`Gate::gives`].
    pub(super) fn lift_hook(&self, list: Option<&str>, yes: Yes<'_>) -> bool {
        let give = Give::HookOnlyBar(list.map(str::to_owned));
        self.seals().limits_say(&[Word::Give(give)], yes.clicked())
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
        self.seals().registers().all().cloned().collect()
    }
}

/// Whether this state says `highest` of a session once that is given.
pub(super) fn says_once_given(kept: &Limits, place: &SessionPlace, highest: Level) -> bool {
    let place = place_of(place);
    let mut after = kept.clone();
    let given = after.give(&Give::Level(place.clone(), highest)).is_ok();
    given && after.level_at_most(&place) == Some(highest)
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
