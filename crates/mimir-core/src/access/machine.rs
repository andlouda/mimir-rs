//! What the user takes away on this machine as a whole (`docs/SPEC.md`, "Die
//! Grundhaltung dieses Rechners im Register"; [`crate::limits::MachineItem`]):
//! a level switched off, and the standing approvals at rest. The way into the
//! register, and the one look the gate takes at it.
//!
//! - **A level is on** where this run has it on **and** nothing in the register
//!   holds it back ([`Gate::settings`], which every check of a call asks). The
//!   register never switches one on.
//! - **Standing approvals count** only while nothing holds them
//!   ([`Gate::standing_counts`]): asked where a call is let through without a
//!   question, and once more right before it is carried out.
//! - **What was given in one window opens no other.** The register counts how
//!   often each item was taken. A run notes the count of what it has on, and
//!   finds another one where a second window took it, also where it was given
//!   back since: then it is off here ([`Noted`]).
//!
//! What cannot be read is the strictest there is: level 1, and every approval
//! at rest. So is a vault that was not open since the start.
//!
//! Taking happens at the click and never waits for the log: what it has to say
//! is kept until [`Gate::log_machine_takings`]. What gives has no way in here
//! without a ticket but the one for tests (`super::unticketed`).
//!
//! There is no tool for any of it, and there must never be one.

use mimir_proto::control::{Level, Levels};

use super::{AccessSettings, AutoEnd, Clicked, Gate, LevelSince, Yes, PANE_PERMISSION};
use crate::audit::AuditEntry;
use crate::limits::register::{Moment, Word};
use crate::limits::{
    machine_taken_by_word, standing, Limits, MachineInForce, MachineItem, Standing, Take,
};
use crate::seal::HowKept;

/// The words of the log for what is taken here (`crate::audit::USER_ACTIONS`).
/// The first names the level.
pub const MACHINE_LEVEL_OFF: &str = "machine_level_off";
pub const STANDING_HELD: &str = "standing_held";

/// How often each item was taken, in the order of [`MachineItem::ALL`], when
/// this run switched it on; for a level that was on from the start, when it
/// first could be told. `None`: not told yet. For the standing approvals: when
/// the oldest permission for a pane that still counts was given.
pub(super) type Noted = [Option<u64>; 5];

/// The register at one moment, as the gate goes by it.
#[derive(Debug, Clone, Copy)]
pub(super) struct Look {
    pub(super) machine: MachineInForce,
    /// It was read, so its counts can be compared.
    told: bool,
    /// Something that was read has the approvals rest: not only that nobody
    /// can tell.
    held_by_word: bool,
    /// For each item, whether something that was read holds the user's word
    /// that took it. One that only counts as taken, because the vault was not
    /// open since the start or the register is lost, is not among them.
    taken_by_word: [bool; 5],
}

impl Look {
    pub(super) fn count(&self, item: MachineItem) -> u64 {
        self.machine.taken[item.at()]
    }

    /// Whether what was noted for this item was taken since, in any window.
    fn was_taken_since(&self, noted: &Noted, item: MachineItem) -> bool {
        self.told && noted[item.at()].is_some_and(|count| count != self.count(item))
    }

    /// Whether the user's word is known that took this. Level 1 never counts as
    /// taken without one.
    fn was_said(&self, item: MachineItem) -> bool {
        self.taken_by_word[item.at()]
            || (item == MachineItem::Level(Level::Read) && self.machine.is_taken(item))
    }

    pub(super) fn standing_counts(&self) -> bool {
        self.machine.standing == Standing::Counts
    }

    /// Whether they count, as far as it can be said; `None` where they rest
    /// only because the register was not read. A preset that wants them to rest
    /// has to say so then: once the vault is open they would count.
    pub(super) fn standing_said(&self) -> Option<Standing> {
        if self.held_by_word {
            Some(Standing::Held)
        } else {
            self.told.then_some(self.machine.standing)
        }
    }
}

/// The levels with one of them put to `on`.
pub(super) fn with_level(mut levels: Levels, level: Level, on: bool) -> Levels {
    match level {
        Level::Read => levels.read = on,
        Level::Navigate => levels.navigate = on,
        Level::Write => levels.write = on,
        Level::Run => levels.run = on,
    }
    levels
}

impl Gate {
    /// What is taken on this machine right now, and how often each item was.
    pub fn machine_in_force(&self) -> MachineInForce {
        self.look_at_machine().machine
    }

    /// The one reading of it. Never with the state locked: it may ask the vault.
    pub(super) fn look_at_machine(&self) -> Look {
        if self.data_unusable() {
            return Look {
                machine: MachineInForce::of(None),
                told: false,
                held_by_word: false,
                taken_by_word: [false; 5],
            };
        }
        let registers = self.seals().registers();
        let holds = |kept: &Limits| standing(Some(kept), &[]) == Standing::Held;
        let held_by_word = registers.all().any(|kept| holds(kept));
        Look {
            machine: registers.machine(),
            told: registers.told && !registers.unreadable(),
            held_by_word,
            taken_by_word: MachineItem::ALL.map(|item| {
                registers
                    .all()
                    .any(|kept| machine_taken_by_word(kept, item))
            }),
        }
    }

    /// Whether access is on, and the levels that are in force: on in this run,
    /// and not held back for the machine. What every check goes by, and what
    /// every page shows.
    pub fn settings(&self) -> AccessSettings {
        self.settings_by(&self.look_at_machine())
    }

    pub(super) fn settings_by(&self, look: &Look) -> AccessSettings {
        let mut state = self.state();
        let mut settings = state.settings;
        for level in Level::ALL {
            let item = MachineItem::Level(level);
            if !settings.levels.allows(level) {
                continue;
            }
            if look.told && state.noted[item.at()].is_none() {
                state.noted[item.at()] = Some(look.count(item));
            }
            if look.machine.is_taken(item) || look.was_taken_since(&state.noted, item) {
                settings.levels = with_level(settings.levels, level, false);
            }
        }
        settings
    }

    /// Whether what the user allowed for good counts right now: rules, sets,
    /// simple commands without a question, and what is allowed for a pane.
    pub fn standing_counts(&self) -> bool {
        self.look_at_machine().standing_counts()
    }

    /// Whether what this run was allowed for a pane counts by this look: not
    /// where another window had the approvals rest since.
    pub(super) fn pane_permissions_count(&self, look: &Look) -> bool {
        look.standing_counts() && !look.was_taken_since(&self.state().noted, MachineItem::Standing)
    }

    /// Whether the approval that let a call through still does, by the word of
    /// its entry.
    pub(super) fn still_approved(&self, by: &str) -> bool {
        let look = self.look_at_machine();
        if by == PANE_PERMISSION {
            self.pane_permissions_count(&look)
        } else {
            look.standing_counts()
        }
    }

    /// The user takes these away: at the click, whatever the vault says. It is
    /// a taking like every other, so a yes that still waits is void. The
    /// answer says how long it holds. Never waits for the log
    /// ([`Gate::log_machine_takings`]).
    pub fn take_on_machine(&self, items: &[MachineItem]) -> HowKept {
        // In force before the turn at the disk is waited for: a yes may have it.
        self.mark_on_machine(items);
        self.ring();
        let turn = self.kept_turn();
        let kept = self.limits_take_items(items);
        drop(turn);
        self.ring();
        kept
    }

    /// The same for a caller that has the turn at the disk already.
    pub(super) fn take_on_machine_in_turn(&self, items: &[MachineItem]) -> HowKept {
        self.mark_on_machine(items);
        self.limits_take_items(items)
    }

    /// The levels go off in this run, before anything is read, and what is news
    /// is noted for the log: also what counted as taken only because nobody could
    /// tell. The user says it now, and nothing a user does goes unlogged.
    fn mark_on_machine(&self, items: &[MachineItem]) {
        let mut news = Vec::new();
        let untold = {
            let mut state = self.state();
            for item in items {
                if let MachineItem::Level(level) = item {
                    if state.settings.levels.allows(*level) {
                        news.push(*item);
                    }
                    state.levels_since.remove(level);
                    state.settings.levels = with_level(state.settings.levels, *level, false);
                }
            }
            // The user's one switch is on only with every level, and rests on
            // the standing approvals as every auto mode does: a text for an
            // agent that is on its way gets no further either way.
            if items
                .iter()
                .any(|item| matches!(item, MachineItem::Level(_)))
            {
                state.end_open(AutoEnd::User);
            }
            state.end_talks(|_| true);
            state.took_away()
        };
        self.tell(untold);
        let before = self.look_at_machine();
        let mut state = self.state();
        for item in items {
            let is_news = news.contains(item) || !before.was_said(*item);
            if is_news && !state.unlogged.contains(item) {
                state.unlogged.push(*item);
            }
        }
    }

    fn limits_take_items(&self, items: &[MachineItem]) -> HowKept {
        let takes: Vec<Take> = items.iter().map(|item| item.take()).collect();
        self.seals().limits_take(&takes)
    }

    /// Writes into the log what was taken on the machine since this was last
    /// asked. May wait: for the thread that finishes the user's changes. What
    /// was taken holds, whether the log takes the entry or not; one it refuses
    /// is counted among the missing ones, so that the window says so, and is
    /// tried again at the next turn: with the next taking, every minute and at
    /// the end of the run (`mimir_ui::access::GateWork::log_what_is_owed`). Asks
    /// the log nothing where nothing is owed.
    pub fn log_machine_takings(&self) {
        // What the end of the user's one switch has to take here comes first,
        // and into the log below.
        self.take_owed_levels();
        self.log_auto_ends();
        let items = std::mem::take(&mut self.state().unlogged);
        let mut refused = Vec::new();
        for item in items {
            let (word, level) = match item {
                MachineItem::Level(level) => (MACHINE_LEVEL_OFF, Some(level.number())),
                MachineItem::Standing => (STANDING_HELD, None),
            };
            let entry = AuditEntry {
                pane: None,
                level,
                ..self.pane_entry(0, word)
            };
            if self.audit.record(&entry).is_err() {
                refused.push(item);
            }
        }
        let mut state = self.state();
        let mut news = 0;
        for item in &refused {
            if !state.unlogged.contains(item) {
                state.unlogged.push(*item);
            }
            if !state.told_missing.contains(item) {
                news += 1;
            }
        }
        state.told_missing = refused;
        drop(state);
        for _ in 0..news {
            self.or_missing(false);
        }
    }

    /// The user confirmed that these are given back. Not while the vault has to
    /// be opened first, and not if anything was taken away since the click, in
    /// this window or another one ([`Gate::gives`]). `false` then, and if it
    /// could not be written. No level is switched on by it.
    pub(super) fn give_on_machine(&self, items: &[MachineItem], clicked: Clicked) -> bool {
        let give = |_: Yes<'_>| self.give_on_machine_in_turn(items, clicked.seen.elsewhere);
        self.gives(clicked.seen, give) == Some(true)
    }

    /// The same for a caller that has the turn at the disk, read the register
    /// in it and found nothing taken since the click. All of them in one write.
    pub(super) fn give_on_machine_in_turn(&self, items: &[MachineItem], clicked: Moment) -> bool {
        if items.is_empty() {
            return true;
        }
        // Where it was not open since the start every level above 1 counts as
        // taken here, so every yes to one of them comes by and ends here.
        if self.yes_waits_for_vault() {
            return false;
        }
        let words: Vec<Word> = items.iter().map(|item| Word::Give(item.give())).collect();
        self.yes_lifts(&words, clicked)
    }

    /// Puts the settings of this run to these, with the turn at the disk. A
    /// level that is in force and goes off is taken on the machine. One that
    /// goes on is given back there first, where it was taken; if that cannot
    /// be written none goes on, and the answer is `false`. A level that is on
    /// in this run and held back elsewhere stays as it is: whoever switches
    /// something else has not spoken of it.
    ///
    /// What goes on comes first: what goes off with it is a "no" of its own, and
    /// would void the `yes` this may be.
    pub(super) fn put_settings_in_turn(
        &self,
        settings: AccessSettings,
        clicked: Moment,
        yes: Option<Yes<'_>>,
    ) -> bool {
        let look = self.look_at_machine();
        let before = self.settings_by(&look);
        let of = |on: bool| -> Vec<MachineItem> {
            let changes = Level::ALL.into_iter().filter(|level| {
                settings.levels.allows(*level) == on && before.levels.allows(*level) != on
            });
            changes.map(MachineItem::Level).collect()
        };
        let (goes_on, goes_off) = (of(true), of(false));
        let done = self.levels_on_in_turn(&goes_on, &[], &look, clicked, yes);
        let (may, untold) = {
            let mut state = self.state();
            // Off is a word like every other that takes: a yes from before it
            // that still waits for its turn is not carried out.
            let ends = state.settings.enabled && !settings.enabled;
            let begins = settings.enabled && !state.settings.enabled;
            let may = !begins || yes.is_none_or(|yes| yes.is_last_in(&state));
            if may {
                state.settings.enabled = settings.enabled;
            }
            if ends {
                state.end_open(AutoEnd::User);
            }
            (may, ends.then(|| state.took_away()))
        };
        if let (false, Some(yes)) = (may, yes) {
            self.yes_is_overtaken_here(yes);
        }
        let done = done && may;
        if let Some(untold) = untold {
            self.tell(untold);
        }
        if !goes_off.is_empty() {
            self.take_on_machine_in_turn(&goes_off);
        }
        done
    }

    /// Switches these levels on in this run, and gives `also` back with what of
    /// them was taken on the machine, in one write; all of it or nothing.
    /// `look` is from before, in the same turn: a taking of another window that
    /// comes after it ends what goes on here. So does one of this window: asked
    /// in the one look in which they go on, and what the register gave back is
    /// taken again. `yes` is `None` only for a run that begins, and for tests.
    pub(super) fn levels_on_in_turn(
        &self,
        levels: &[MachineItem],
        also: &[MachineItem],
        look: &Look,
        clicked: Moment,
        yes: Option<Yes<'_>>,
    ) -> bool {
        let taken = levels.iter().chain(also).copied();
        let gives: Vec<MachineItem> = taken.filter(|item| look.machine.is_taken(*item)).collect();
        if !self.give_on_machine_in_turn(&gives, clicked) {
            return false;
        }
        let since = LevelSince {
            at: (self.clock)(),
            by_the_user: yes.is_some(),
        };
        let mut state = self.state();
        if let Some(yes) = yes.filter(|yes| !yes.is_last_in(&state)) {
            drop(state);
            self.yes_is_overtaken_here(yes);
            if !gives.is_empty() {
                let _ = self.limits_take_items(&gives);
            }
            return false;
        }
        for item in levels.iter().chain(also) {
            if let MachineItem::Level(level) = item {
                state.settings.levels = with_level(state.settings.levels, *level, true);
                state.levels_since.insert(*level, since);
                state.level_is_given_anew(*level);
            }
            state.noted[item.at()] = look.told.then(|| look.count(*item));
        }
        true
    }

    /// Whether something the user took away is written nowhere and ends with
    /// this run. It is tried again every minute until it is written. Or a "no"
    /// no other window could be told of: that one is tried every second, and
    /// until then no window writes a yes. Or a "no" took back a yes whose seal
    /// the vault kept: it counts for nothing in this run alone. For the page
    /// "AI" to say.
    pub fn limits_not_kept(&self) -> bool {
        let untold = self.later_no.is_owed(self.store().as_ref());
        let seals = self.seals();
        seals.limits_not_kept() || seals.has_void() || untold
    }
}
