//! Something on this machine keeps Mimir from writing any yes (`docs/SPEC.md`,
//! "Hält etwas auf diesem Rechner jedes Ja auf"; finding M4 of the review of 29
//! December 2026).
//!
//! It takes nothing but the user's own rights: to hold one of two locks, to keep
//! the mark of a "no" from being written, to change that mark again and again.
//! None of it gives anything, and none can be prevented. But a user who is told
//! to confirm once more, again and again, restarts Mimir or removes its files.
//! So the second time in a row the window says what it is and where, and the log
//! has it once for each cause and run.

use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard, PoisonError};

use super::at_click::Seen;
use super::Gate;
use crate::seal::beside::later_no::{LaterNo, NoYes};

/// The words of the log (`crate::audit::SEAL_ACTIONS`): no yes can be written
/// here, and a yes that was taken back whose seal the vault kept.
pub const YES_HELD_UP: &str = "yes_held_up";
pub const YES_NOT_TAKEN_BACK: &str = "yes_not_taken_back";

/// What kept a yes from being written.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HeldUpBy {
    /// Another program holds the lock on the directory of the data.
    DataLock,
    /// Another program holds the lock on the directory of the marks.
    MarksLock,
    /// The mark of a "no" cannot be written or read.
    MarksUnwritable,
    /// The mark is another one at every yes, or the draft of it is gone, and
    /// the user took nothing away in this window.
    MarksChange,
}

/// That a yes came to nothing by one of these, for the window to say.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeldUp {
    pub by: HeldUpBy,
    /// The directory or the file it is about.
    pub place: PathBuf,
    /// It is not the first in a row: a user who is told to confirm once more
    /// would do so for ever, so what is in the way is said plainly.
    pub again: bool,
}

#[derive(Debug, Default)]
struct Counted {
    /// How many came to nothing, one after the other.
    in_a_row: u32,
    /// What nobody was told yet.
    untold: Option<HeldUp>,
    /// What the log has to hear, and what it has heard.
    unlogged: Vec<&'static str>,
    logged: Vec<HeldUpBy>,
}

/// The yeses that came to nothing.
#[derive(Debug, Default)]
pub(super) struct Misses(Mutex<Counted>);

impl Misses {
    fn counted(&self) -> MutexGuard<'_, Counted> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn miss(&self, by: HeldUpBy, place: PathBuf) {
        let mut counted = self.counted();
        counted.in_a_row = counted.in_a_row.saturating_add(1);
        // Once or twice it may well have been the user, who took something away
        // in another window.
        let again = counted.in_a_row > if by == HeldUpBy::MarksChange { 2 } else { 1 };
        if again && !counted.logged.contains(&by) {
            counted.logged.push(by);
            counted.unlogged.push(YES_HELD_UP);
        }
        counted.untold = Some(HeldUp { by, place, again });
    }

    /// A yes was written: nothing holds them up.
    pub(super) fn is_written(&self) {
        self.counted().in_a_row = 0;
    }

    /// The seal of a yes that came to nothing is still there.
    pub(super) fn is_not_taken_back(&self) {
        self.counted().unlogged.push(YES_NOT_TAKEN_BACK);
    }

    fn take_unlogged(&self) -> Vec<&'static str> {
        std::mem::take(&mut self.counted().unlogged)
    }
}

impl Gate {
    /// A yes came to nothing for this.
    pub(super) fn yes_is_held_up(&self, by: HeldUpBy) {
        let Some(store) = self.store() else {
            return;
        };
        let (marks, mark) = LaterNo::places(&store);
        let place = match by {
            HeldUpBy::DataLock => store.directory().to_owned(),
            HeldUpBy::MarksLock | HeldUpBy::MarksUnwritable => marks,
            HeldUpBy::MarksChange => mark,
        };
        self.misses.miss(by, place);
    }

    /// A yes from before `seen` did not get the turn of all windows. If the user
    /// took something away here meanwhile, it did not wait to the end, and
    /// nothing is known of who holds it.
    pub(super) fn yes_got_no_turn(&self, seen: Seen) {
        if self.state().takes == seen.takes {
            self.yes_is_held_up(HeldUpBy::DataLock);
        } else if let Some(store) = self.store() {
            self.misses.counted().untold = Some(HeldUp {
                by: HeldUpBy::DataLock,
                place: store.directory().to_owned(),
                again: false,
            });
        }
    }

    /// The draft of a yes was gone when it was to be put in its place, or
    /// something else stood there: a "no" did that, or another program. One of
    /// this window is known.
    pub(super) fn yes_lost_its_draft(&self, seen: Seen) {
        if self.state().takes == seen.takes {
            self.yes_is_held_up(HeldUpBy::MarksChange);
        }
    }

    /// What kept a yes from being written since this was last asked: the user
    /// can say it once more, or has to hear what is in the way.
    pub fn take_turn_missed(&self) -> Option<HeldUp> {
        self.misses.counted().untold.take()
    }

    /// Has the log say what was found while a yes was written. Never with the
    /// turn at the disk or that of all windows: the log may keep a writer
    /// waiting.
    pub(super) fn log_of_yeses(&self) {
        for word in self.misses.take_unlogged() {
            // It is so whether the entry can be written or not.
            self.or_missing(self.note_user(word));
        }
    }
}

/// What the marks say of it.
pub(super) fn by_the_marks(why: NoYes) -> HeldUpBy {
    match why {
        NoYes::NotWritten => HeldUpBy::MarksUnwritable,
        NoYes::Held => HeldUpBy::MarksLock,
    }
}
