//! The one way a yes of the user's is written, and the one way a "no" is
//! counted (`docs/SPEC.md`, "Was du nach dem Ja wegnimmst, gilt").
//!
//! **A yes** is written only by who has a [`Yes`], and only
//! [`Gate::yes_in_turn`] makes one: every other window waits, and what they and
//! this one took away was read again in that turn. [`Gate::put_yes`] and
//! [`Gate::seal_yes`], which write what gives, ask for it. The seal comes last,
//! and only after it whatever lifts something or remembers it.
//!
//! **A "no"** never needs the turn. [`State::took_away`] counts it and hands an
//! [`Untold`], which only [`Gate::tell`] takes: so no "no" stays unknown to the
//! other windows. It is counted, in force in memory and told before anything
//! waits for a lock (`Gate::mark`), so it never stands behind a yes of its own
//! window. It may therefore come in the middle of a yes, from here or from a
//! window that waited in vain for the turn; that yes looks once more when its
//! seal is made, and takes it back.
//!
//! Where the mark of a "no" cannot be written, no yes is ([`LaterNo::works`]).
//!
//! [`LaterNo::works`]: crate::seal::beside::later_no::LaterNo::works
//!
//! The order of the locks: `switching`, `kept`, the turn of all windows, then
//! what the vault and the logs have (`crate::turns`). Never with `state` locked.

use std::sync::atomic::Ordering;

use mimir_proto::control::Level;
use serde::Serialize;

use super::at_click::Seen;
use super::{
    Gate, State, UserChange, DANGER_KIND, DEVELOPER_KIND, PANE_LEVEL_KIND, RULE_KIND, SWITCH_KIND,
};
use crate::bar_sets::BAR_KIND;
use crate::client_keys::CLIENT_KIND;
use crate::limits::register::Moment;
use crate::seal::beside::{Alone, Waits};
use crate::seal::limits::InForce;
use crate::seal::Reading;
use crate::sets::{PANE_SETS_KIND, SET_KIND};
use crate::store::Store;

/// What allows something by its entry alone where the gate has no seals at all.
/// An entry of these goes then if a "no" came while it was written; with a
/// vault, or with the notes of a run without one, it only waits.
const GIVES_BY_ITSELF: [&str; 6] = [
    RULE_KIND,
    DEVELOPER_KIND,
    SWITCH_KIND,
    SET_KIND,
    PANE_SETS_KIND,
    CLIENT_KIND,
];

/// What a seal only ever restricts by: taking it back would give. A "no" to one
/// of these stands in a register, or in the entry if it was written in the turn
/// ([`Gate::all_windows_for`]); a pattern gets an entry of its own.
const HOLDS_BACK_BY_ITS_SEAL: [&str; 3] = [BAR_KIND, DANGER_KIND, PANE_LEVEL_KIND];

/// A yes of the user's that may be written now: every other window waits, and
/// nobody took anything away since the click.
#[derive(Debug, Clone, Copy)]
pub(super) struct Yes<'a> {
    alone: Alone<'a>,
    /// What the user had taken away when they clicked, here and elsewhere.
    seen: Seen,
}

impl Yes<'_> {
    /// Whether the user took nothing away in this window since. Asked with the
    /// state locked, in the one look with whatever of it the yes changes: a
    /// "no" waits for no yes, so it may come at any moment.
    pub(super) fn is_last_in(self, state: &State) -> bool {
        state.takes == self.seen.takes
    }

    /// The moment of the click, for a word that lifts something in a register:
    /// whoever says one has a yes.
    pub(super) fn clicked(self) -> Moment {
        self.seen.elsewhere
    }
}

/// A "no" that is counted here and that no other window knows of yet.
#[derive(Debug)]
#[must_use = "the other windows have to hear of it: Gate::tell"]
pub(super) struct Untold(());

impl Untold {
    /// It is about nothing but this window: no other one hears of it.
    pub(super) fn stays_here(self) {}
}

impl State {
    /// The user took something away, whatever it is and also where nothing
    /// was there to take: every yes that still waits for its turn is void, here
    /// and, once it is told ([`Gate::tell`]), in every other window.
    pub(super) fn took_away(&mut self) -> Untold {
        self.takes = self.takes.wrapping_add(1);
        Untold(())
    }
}

impl Gate {
    /// The user took something away: counted, and told. Waits for nobody. Never
    /// with the state locked.
    pub(super) fn say_no(&self) {
        let untold = self.state().took_away();
        self.tell(untold);
    }

    /// Tells the other windows. One small file, without the turn; never with
    /// the state locked.
    pub(super) fn tell(&self, _: Untold) {
        let store = self.store();
        self.later_no.say(store.as_ref());
    }

    /// The turn of all windows at what the store keeps
    /// (`crate::seal::beside`), for a "no" as a whole. Waits for a moment at
    /// most, for the window stands still meanwhile, and then the step goes on
    /// without: a "no" is written all the same. Called with the turn at the disk
    /// ([`Gate::kept_turn`]).
    pub(super) fn all_windows<T>(&self, step: impl FnOnce(Option<Alone<'_>>) -> T) -> T {
        self.waiting_for_all(Waits::Briefly, step)
    }

    /// The same for the click of a change. What a yes of another window could
    /// write over without looking again waits a whole patience, as it does where
    /// a register takes the word: that one asks for the turn itself. If the turn
    /// does not come even then, the word is kept beside the vault as well
    /// (`Gate::restrict`).
    pub(super) fn all_windows_for<T>(
        &self,
        change: &UserChange,
        step: impl FnOnce(Option<Alone<'_>>) -> T,
    ) -> T {
        let by_its_entry = match change {
            UserChange::PaneLevel { highest, .. } => *highest < Level::Run,
            UserChange::PaneSet { .. } | UserChange::BarRuleAdded { .. } => true,
            _ => false,
        };
        let waits = if by_its_entry && self.seals().limits() == InForce::Nothing {
            Waits::Whole
        } else {
            Waits::Briefly
        };
        self.waiting_for_all(waits, step)
    }

    /// The same for what waits for a few seconds, but no longer than nobody in
    /// this window says no: a "no" waits for the turn at the disk, and the window
    /// with it. `takes` is how often one was said before ([`Seen::takes`]).
    pub(super) fn all_windows_unless_a_no<T>(
        &self,
        takes: u64,
        step: impl FnOnce(Option<Alone<'_>>) -> T,
    ) -> T {
        self.waiting_for_all(Waits::While(&|| self.state().takes == takes), step)
    }

    fn waiting_for_all<T>(&self, waits: Waits<'_>, step: impl FnOnce(Option<Alone<'_>>) -> T) -> T {
        let store = self.store();
        self.later_no.turn(store.as_ref(), waits, step)
    }

    /// Looks at what other windows took away and no register holds. Not with
    /// the state locked: it reads three small files.
    pub(super) fn hear_of_others(&self) {
        let clients = self.client_nos.overtaken();
        let nos = self.later_no.heard(self.store().as_ref());
        let mut state = self.state();
        // Another thread may have looked later and be here first.
        state.clients_heard = state.clients_heard.max(clients);
        state.nos_heard = state.nos_heard.max(nos);
    }

    /// Whether the user took anything away since `seen`, in this window or in
    /// another one, wherever that one keeps it: in the vault, or beside it. The
    /// one question before anything that gives is written; asked in the turn of
    /// all windows (finding M1 of the review of `w-p1c`: a "no" beside the vault
    /// was not counted, and a yes from before it lifted it).
    fn was_overtaken(&self, seen: Seen) -> bool {
        // What another window took away is known only once it was read.
        self.seals().limits_look();
        self.hear_of_others();
        self.state().seen() != seen
    }

    /// Does a step that gives, in the turn of all windows and only if the user
    /// took nothing away since `seen`. `None`, and nothing done, otherwise, and
    /// where another program holds that turn ([`Gate::take_turn_missed`]).
    /// Called with the turn at the disk ([`Gate::kept_turn`]).
    pub(super) fn yes_in_turn<T>(&self, seen: Seen, step: impl FnOnce(Yes<'_>) -> T) -> Option<T> {
        self.all_windows_unless_a_no(seen.takes, |alone| {
            // Where no "no" could be told, nobody knows whether there was one.
            let works = |alone| self.later_no.works(self.store().as_ref(), alone);
            let Some(alone) = alone.filter(|alone| works(*alone)) else {
                self.turn_missed.store(true, Ordering::SeqCst);
                return None;
            };
            if self.was_overtaken(seen) {
                return None;
            }
            Some(step(Yes { alone, seen }))
        })
    }

    /// Does the one write of a change that gives a right, unless the user
    /// took something away since `seen` takings had been begun: then
    /// nothing is written, and the answer is `None`.
    ///
    /// The turn at the disk makes the question and the write one step
    /// against a click ([`Gate::begin`] holds the same turn): either the
    /// click comes first and is seen here, or it comes after and takes away
    /// what was written. The turn of all windows does the same against a click
    /// in another one. `write` writes the entry and makes its seal, so
    /// that a click never falls between the two and has the seal made over
    /// what it has just taken away (finding E6 of the third review of 24
    /// December 2026); never the log, which may keep a writer waiting.
    ///
    /// What was restricted in another window since then counts as well: the
    /// register is read again for it. And what the write lifts in the
    /// entries of before is lifted in the register with it, by nothing else
    /// than this click (`super::limits`).
    pub(super) fn gives<T>(&self, seen: Seen, write: impl FnOnce(Yes<'_>) -> T) -> Option<T> {
        let _turn = self.kept_turn();
        self.yes_in_turn(seen, |yes| {
            let before = self.old_limits();
            let written = write(yes);
            self.lift_with(before, seen.elsewhere);
            written
        })
    }

    /// The same for a yes of several steps that puts back what it changed where
    /// one of them fails (`false`): then nothing is lifted in the register
    /// either, also where a seal of before went on the way.
    pub(super) fn gives_whole(&self, seen: Seen, write: impl FnOnce(Yes<'_>) -> bool) -> bool {
        let _turn = self.kept_turn();
        let done = self.yes_in_turn(seen, |yes| {
            let before = self.old_limits();
            let done = write(yes);
            if done {
                self.lift_with(before, seen.elsewhere);
            }
            done
        });
        done == Some(true)
    }

    /// Whether a yes came to nothing since this was last asked because another
    /// program held the turn of all windows, or because the mark of a "no"
    /// cannot be written: the user can say it once more.
    pub fn take_turn_missed(&self) -> bool {
        self.turn_missed.swap(false, Ordering::SeqCst)
    }

    /// Writes an entry that gives, and then its seal. `true` if it counts now.
    pub(super) fn put_yes<T: Serialize + Clone>(
        &self,
        yes: Yes<'_>,
        store: &Store,
        kind: &str,
        id: &str,
        written: &T,
    ) -> bool {
        store.put(kind, id, written).is_ok() && self.seal_yes(yes, kind, id, written)
    }

    /// Seals an entry that gives: `written` as the window wrote it or as the
    /// user saw and confirmed it, never what the store holds a moment later
    /// (`Seals::seal_written`). `true` if it counts now. Without a vault every
    /// entry counts as stored.
    ///
    /// If the user said no meanwhile, here or without the turn in another
    /// window, the seal goes again, or without a vault the note that stands for
    /// it: the entry waits on the page "AI" then. Where entries count without
    /// either it goes itself.
    pub(super) fn seal_yes<T: Serialize>(
        &self,
        yes: Yes<'_>,
        kind: &str,
        id: &str,
        written: &T,
    ) -> bool {
        if !self.make_seal(kind, id, written) {
            return false;
        }
        if self.stands(yes) || HOLDS_BACK_BY_ITS_SEAL.contains(&kind) {
            return true;
        }
        let Some(store) = self.store() else {
            return false;
        };
        let seals = self.seals();
        match seals.reading() {
            Reading::Held(_) => {
                seals.dropped(kind, id);
                let _ = seals.hold(&store, vec![(kind.to_owned(), id.to_owned())]);
            }
            Reading::Unsealed if GIVES_BY_ITSELF.contains(&kind) => {
                let _ = store.delete(kind, id);
            }
            Reading::Unsealed => {}
            Reading::Open(_) | Reading::Withheld(_) => seals.dropped(kind, id),
        }
        false
    }

    /// Whether nobody said no since this yes began, in any window, nor has one
    /// that could not be told. For what gives without a seal: asked right before
    /// it.
    pub(super) fn stands(&self, yes: Yes<'_>) -> bool {
        self.hear_of_others();
        if self.later_no.is_held_back(self.store().as_ref(), yes.alone) {
            return false;
        }
        let state = self.state();
        state.nos_heard == yes.seen.nos && yes.is_last_in(&state)
    }

    /// Seals an entry that gives nothing: one that takes, one that says what
    /// its seal said already, or one that means nothing yet. What gives has a
    /// [`Yes`] ([`Gate::seal_yes`]).
    pub(super) fn seal_no<T: Serialize>(&self, kind: &str, id: &str, written: &T) -> bool {
        self.make_seal(kind, id, written)
    }

    /// For the two above alone.
    fn make_seal<T: Serialize>(&self, kind: &str, id: &str, written: &T) -> bool {
        let seals = self.seals();
        match seals.reading() {
            Reading::Unsealed => true,
            Reading::Withheld(_) => false,
            // Without a vault: written whole by the user now, it waits no
            // longer, with what it says.
            Reading::Held(_) | Reading::Open(_) => serde_json::to_value(written)
                .is_ok_and(|content| seals.seal_written(kind, id, &content)),
        }
    }
}
