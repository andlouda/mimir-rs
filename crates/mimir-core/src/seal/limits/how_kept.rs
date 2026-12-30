//! How long what the user has just taken away holds (`docs/SPEC.md`, "Wie lange
//! ein Nein hält"; step 11 of the register), and what is kept in memory alone
//! until something can be written.

use std::sync::Mutex;

use mimir_proto::control::Level;

use super::super::beside::{Alone, Now};
use super::super::{lock, Inner, Reading, Seals};
use super::Held;
use crate::limits::register::{Kept, Moment, NotKept, Word};
use crate::limits::{Give, Known, Limits, MachineInForce, MachineItem, Take};

/// Where a "no" stands. The lowest is the weakest.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum HowKept {
    /// In force, and gone with this run: neither the vault nor the disk took
    /// it. It is tried again ([`Seals::take_limits_lost`]).
    ThisRunOnly,
    /// On the disk: beside the vault, or in the entry it is about.
    Noted,
    /// In the register of the vault.
    Sealed,
}

/// Why a word that lifts did not lift. One the model of the register refuses is
/// not among them: such a register bounds nothing there, and the entries say it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Unsaid {
    /// Another window restricted something since the click.
    Overtaken,
    /// The register in the open vault does not read.
    Unreadable,
    /// The vault did not take the write.
    Vault,
    /// What is kept beside the vault could not be read or written.
    Beside,
}

/// What came of some words.
pub(super) struct Answer {
    /// `None`: they were said, and a word that lifts lifted.
    pub(super) unsaid: Option<Unsaid>,
    /// Where those that restrict stand.
    pub(super) kept: HowKept,
}

/// What a run knows of its own words beside the vault.
#[derive(Default)]
pub(super) struct Own {
    /// What is written nowhere yet.
    waits: Mutex<Limits>,
    /// What this run itself took on the machine, and of the hook, while the
    /// vault did not take it: that alone goes into its register at the next
    /// opening. No session and no list is named here.
    clicked: Mutex<Known>,
}

impl Own {
    /// What is in force by this run alone.
    pub(super) fn waiting(&self) -> Option<Limits> {
        let waits = lock(&self.waits).clone();
        waits.says_something().then_some(waits)
    }

    pub(super) fn clicked(&self) -> Known {
        lock(&self.clicked).clone()
    }

    /// All of it is in the register of the vault.
    pub(super) fn clicked_is_in_the_vault(&self) {
        *lock(&self.clicked) = Known::default();
    }

    /// Notes what these words take on the machine.
    fn took(&self, words: &[Word]) {
        let mut clicked = lock(&self.clicked);
        for item in MachineItem::ALL {
            if words.contains(&Word::Take(item.take())) {
                clicked.machine.insert(item);
            }
        }
        clicked.hook |= words.contains(&Word::Take(Take::HookAsks));
    }

    /// These words are written nowhere. What waits already is not made to wait
    /// once more ([`Seals::limits_try_again`]).
    fn wait_with(&self, words: &[Word]) {
        let mut waits = lock(&self.waits);
        for word in words {
            if !matches!(word, Word::Take(Take::AsWell(_))) {
                // One there is no room for has its entry, or holds for the run
                // as far as the gate remembers it.
                let _ = word.apply(&mut waits);
            }
        }
    }

    /// The user lifted something: what waits holds it back no longer. A word
    /// about something that does not wait changes nothing here.
    pub(super) fn lifted(&self, words: &[Word]) {
        let mut waits = lock(&self.waits);
        for word in words {
            let waits_for_it = match word {
                Word::Give(Give::Level(place, _) | Give::Lifted(place)) => waits.names(place),
                Word::Give(_) => !word.would_bound(&waits),
                Word::Take(_) => false,
            };
            if waits_for_it {
                let _ = word.apply(&mut waits);
            }
        }
    }
}

/// What these words say of level 1 of the machine: off, or given back.
pub(super) fn level_1_said(words: &[Word]) -> Option<bool> {
    words.iter().rev().find_map(|word| match word {
        Word::Take(Take::MachineLevelOff(Level::Read)) => Some(true),
        Word::Give(Give::MachineLevel(Level::Read)) => Some(false),
        _ => None,
    })
}

/// Those that restrict.
fn noes(words: &[Word]) -> Vec<Word> {
    let noes = words.iter().filter(|word| word.is_a_no());
    noes.cloned().collect()
}

impl Held {
    /// What restricts and the vault does not take now is kept beside it.
    pub(super) fn say_beside(&self, words: &[Word]) -> HowKept {
        let noes = noes(words);
        if noes.is_empty() {
            return HowKept::Noted;
        }
        self.own.took(&noes);
        // Nothing of it lifts, so no moment is asked.
        if self.beside.say(&noes, 0).is_ok() {
            return HowKept::Noted;
        }
        self.own.wait_with(&noes);
        HowKept::ThisRunOnly
    }

    /// Says the words to what is kept beside the vault, if anything is or was
    /// since one ended. Not done if something could not be written. `place`:
    /// there is no vault, so a word no entry says has no other place. A word
    /// that lifts is not done if another window restricted something here since
    /// it was `clicked`.
    pub(super) fn beside_says(&self, words: &[Word], clicked: Moment, place: bool) -> Answer {
        let has_no_other = |word: &Word| {
            matches!(
                word,
                Word::Take(Take::MachineLevelOff(_) | Take::StandingHeld | Take::AsWell(_))
            )
        };
        let needed = place && words.iter().any(has_no_other);
        if !needed && self.beside.is_nothing() {
            return Answer {
                unsaid: None,
                kept: HowKept::Noted,
            };
        }
        if place {
            self.own.took(words);
        }
        let said = self.beside.say(words, clicked.beside());
        if said != Err(NotKept::Vault) {
            return Answer {
                unsaid: (said == Err(NotKept::Overtaken)).then_some(Unsaid::Overtaken),
                kept: HowKept::Noted,
            };
        }
        self.own.wait_with(&noes(words));
        Answer {
            unsaid: Some(Unsaid::Beside),
            kept: HowKept::ThisRunOnly,
        }
    }

    /// Whether nothing takes level 1 away, read in this turn: neither the
    /// register of the vault, nor what lies beside it, nor what waits in this
    /// run. What cannot be read says no. The draft of an end says something only
    /// where the vault has no register.
    fn level_1_is_free(&self, reading: &Reading, alone: Alone<'_>) -> bool {
        let vault = match reading {
            Reading::Unsealed | Reading::Held(_) => None,
            Reading::Withheld(_) => return false,
            Reading::Open(opened) => {
                let made = opened.limits_were_made();
                match self.register.read(made) {
                    Kept::Is(limits) => Some(limits),
                    Kept::Never => None,
                    Kept::Unreadable if self.register.is_not_made(made) => None,
                    Kept::Unreadable => return false,
                }
            }
        };
        let draft = vault.is_none().then_some(&self.draft);
        let mut all: Vec<Limits> = vault.into_iter().chain(self.own.waiting()).collect();
        for place in draft.into_iter().chain([&self.beside]) {
            match place.now_in_turn(alone) {
                Now::Is(said) => all.extend(said.limits),
                Now::Lost | Now::Unread => return false,
            }
        }
        let item = MachineItem::Level(Level::Read);
        !all.iter()
            .any(|limits| MachineInForce::of(Some(limits)).is_taken(item))
    }
}

impl Seals {
    /// The one way in for every word: [`Seals::limits_say_there`] says it where
    /// it belongs, and the note about level 1 goes with it. A word that lifts is
    /// said nowhere if another window restricted something beside the vault
    /// since it was `clicked`.
    pub(super) fn limits_say_where(&self, words: &[Word], clicked: Moment, beside: bool) -> Answer {
        let note_off = || {
            if let Some(inner) = self.inner.as_ref() {
                inner.limits.beside.note_level_1_off();
            }
        };
        let level_1 = level_1_said(words);
        if level_1 == Some(true) {
            note_off();
        }
        if let Some(inner) = self.inner.as_ref() {
            let lifts = |word: &Word| matches!(word, Word::Give(_));
            if !words.is_empty() && words.iter().all(lifts) {
                let _ = inner.limits.beside.now();
                if inner.limits.beside.overtaken() != clicked.beside() {
                    return Answer {
                        unsaid: Some(Unsaid::Overtaken),
                        kept: HowKept::Noted,
                    };
                }
            }
        }
        let said = self.limits_say_there(words, clicked, beside);
        match (level_1, self.inner.as_ref()) {
            // Once more: another window may have noted that it is on after the
            // first time and before the word was there.
            (Some(true), _) => note_off(),
            (Some(false), Some(inner)) if said.unsaid.is_none() => {
                self.limits_note_level_1_on(inner);
            }
            _ => {}
        }
        said
    }

    /// Has the note about level 1 say that it is on, if no register takes it:
    /// looked at and written in one turn of all windows, so that no "no" of
    /// another one comes in between. Without the turn, and while the vault is
    /// locked, the note stays, which can only bar, and it is tried again every
    /// minute ([`Seals::take_limits_lost`]).
    fn limits_note_level_1_on(&self, inner: &Inner) {
        let held = &inner.limits;
        if !held.beside.level_1_is_noted_off() {
            return;
        }
        let reading = self.reading();
        held.beside.alone(|alone| {
            if let Some(alone) = alone.filter(|alone| held.level_1_is_free(&reading, *alone)) {
                held.beside.note_level_1_on(alone);
            }
        });
    }

    /// Has the note about level 1 say what the registers say, where they were
    /// read: one that could not be written with its word is written here.
    pub(super) fn limits_note_level_1(&self, inner: &Inner) {
        let registers = self.registers();
        if registers.is_sure() {
            let item = MachineItem::Level(Level::Read);
            if registers.machine().is_taken(item) {
                inner.limits.beside.note_level_1_off();
            } else {
                self.limits_note_level_1_on(inner);
            }
        }
    }

    /// Says a word that restricts and that an entry says as well: that one is
    /// its place where the vault has no register and nothing is beside it.
    pub(crate) fn limits_restrict(&self, take: Take) -> HowKept {
        self.limits_say_where(&[Word::Take(take)], Moment::default(), true)
            .kept
    }

    /// Takes these away, and says how long that holds. It cannot lift anything:
    /// that has to come with the moment of the user's click
    /// ([`Seals::limits_say`]). Unlike there no entry counts as the place of a
    /// word: where the vault does not have it, it is beside it.
    pub(crate) fn limits_take(&self, takes: &[Take]) -> HowKept {
        let words: Vec<Word> = takes.iter().cloned().map(Word::Take).collect();
        let kept = self.limits_say_where(&words, Moment::default(), true).kept;
        match self.inner.as_ref() {
            Some(inner) if kept == HowKept::Noted => inner.limits.say_beside(&words),
            _ => kept,
        }
    }

    /// Whether something the user took away is written nowhere, so that it ends
    /// with this run: for the window to say.
    pub fn limits_not_kept(&self) -> bool {
        self.inner.as_ref().is_some_and(|inner| {
            let waits = inner.limits.own.waiting();
            waits.is_some_and(|waits| waits.restricts()) || !inner.limits.beside.is_written()
        })
    }

    /// Tries once more to write what is in force by this run alone.
    pub(super) fn limits_try_again(&self, inner: &Inner) {
        let Some(waits) = inner.limits.own.waiting() else {
            return;
        };
        let word = [Word::Take(Take::AsWell(Box::new(waits.clone())))];
        let answer = self.limits_say_where(&word, Moment::default(), true);
        if answer.kept == HowKept::ThisRunOnly {
            return;
        }
        let mut now = lock(&inner.limits.own.waits);
        // Another word may have come meanwhile: that one is tried next time.
        if *now == waits {
            *now = Limits::default();
        }
    }
}
