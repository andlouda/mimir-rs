//! How long what the user has just taken away holds (`docs/SPEC.md`, "Wie lange
//! ein Nein hält"; step 11 of the register), and what is kept in memory alone
//! until something can be written.

use std::sync::Mutex;

use super::super::{lock, Inner, Seals};
use super::Held;
use crate::limits::register::{Moment, NotKept, Word};
use crate::limits::{Give, Known, Limits, MachineItem, Take};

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

/// What came of some words.
pub(super) struct Answer {
    /// They were said: a word that lifts lifted.
    pub(super) done: bool,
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
        if self.beside.say(&noes).is_ok() {
            return HowKept::Noted;
        }
        self.own.wait_with(&noes);
        HowKept::ThisRunOnly
    }

    /// Says the words to what is kept beside the vault, if anything is or was
    /// since one ended. Not done if something could not be written. `place`:
    /// there is no vault, so a word no entry says has no other place.
    pub(super) fn beside_says(&self, words: &[Word], place: bool) -> Answer {
        let has_no_other = |word: &Word| {
            matches!(
                word,
                Word::Take(Take::MachineLevelOff(_) | Take::StandingHeld | Take::AsWell(_))
            )
        };
        let needed = place && words.iter().any(has_no_other);
        if !needed && self.beside.is_nothing() {
            return Answer {
                done: true,
                kept: HowKept::Noted,
            };
        }
        if place {
            self.own.took(words);
        }
        if self.beside.say(words) != Err(NotKept::Vault) {
            return Answer {
                done: true,
                kept: HowKept::Noted,
            };
        }
        self.own.wait_with(&noes(words));
        Answer {
            done: false,
            kept: HowKept::ThisRunOnly,
        }
    }
}

impl Seals {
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
