//! The yeses that came to nothing, until somebody is told why
//! ([`super::why_void`]), and what keeps every yes from being written
//! (`docs/SPEC.md`, "Hält etwas auf diesem Rechner jedes Ja auf"; finding M4 of
//! the review of 29 December 2026).
//!
//! The latter takes nothing but the user's own rights: to hold one of two locks,
//! to keep the mark of a "no" from being written, to change that mark again and
//! again. None of it gives anything, and none can be prevented. But a user who
//! is told to confirm once more, again and again, restarts Mimir or removes its
//! files. So it is said what it is and where, and the log has it once for each
//! cause and run, from the second time in a row on.

use std::collections::VecDeque;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::thread::ThreadId;

use super::at_click::Seen;
use super::why_void::{Void, VoidReason};
use super::Gate;
use crate::seal::beside::later_no::{LaterNo, NoYes};
use crate::seal::beside::why_none;
use crate::trouble::Trouble;

/// The words of the log (`crate::audit::SEAL_ACTIONS`): no yes can be written
/// here, and a yes that was taken back whose seal the vault kept.
pub const YES_HELD_UP: &str = "yes_held_up";
pub const YES_NOT_TAKEN_BACK: &str = "yes_not_taken_back";

/// How many threads may have a reason nobody asked for: an answer to the
/// question of a client is one, and it has its own way to the user.
const MOST_UNTOLD: usize = 16;

#[derive(Debug, Default)]
struct Counted {
    /// How many came to nothing, one after the other, by what may keep every
    /// yes from being written.
    in_a_row: u32,
    /// What nobody was told yet, for the thread whose yes it was: the reason
    /// of one never stands for that of another. The oldest first.
    untold: VecDeque<(ThreadId, Void)>,
    /// What the log has to hear, and what it has heard.
    unlogged: Vec<&'static str>,
    logged: Vec<VoidReason>,
}

/// The yeses that came to nothing.
#[derive(Debug, Default)]
pub(super) struct Misses(Mutex<Counted>);

impl Misses {
    fn counted(&self) -> MutexGuard<'_, Counted> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The first reason of an attempt is the one the user is told: what fails
    /// after it fails because of it.
    fn miss(&self, mut void: Void) {
        let mut counted = self.counted();
        if let Some(harmless) = void.reason.may_be_in_a_row() {
            counted.in_a_row = counted.in_a_row.saturating_add(1);
            void.again = counted.in_a_row > harmless;
            if void.again {
                void.reason = void.reason.again();
                if !counted.logged.contains(&void.reason) {
                    counted.logged.push(void.reason);
                    counted.unlogged.push(YES_HELD_UP);
                }
            }
        }
        let thread = std::thread::current().id();
        if counted.untold.iter().any(|(of, _)| *of == thread) {
            return;
        }
        if counted.untold.len() >= MOST_UNTOLD {
            counted.untold.pop_front();
        }
        counted.untold.push_back((thread, void));
    }

    fn take(&self) -> Option<Void> {
        let mut counted = self.counted();
        let thread = std::thread::current().id();
        let place = counted.untold.iter().position(|(of, _)| *of == thread)?;
        counted.untold.remove(place).map(|(_, void)| void)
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
    /// The yes this thread is about came to nothing for this. Changes nothing
    /// but what the user is told.
    pub(super) fn yes_is_void(&self, why: impl Into<Void>) {
        let mut void = why.into();
        let is_told = void.place.is_some();
        if let Some(store) = self.store().filter(|_| !is_told) {
            let (marks, mark) = LaterNo::places(&store);
            void.place = match void.reason {
                VoidReason::DataLock | VoidReason::NoLock | VoidReason::EntryNotWritten => {
                    Some(store.directory().to_owned())
                }
                VoidReason::MarksLock | VoidReason::MarksUnwritable => Some(marks),
                VoidReason::TakenElsewhere | VoidReason::DraftGone | VoidReason::MarksChange => {
                    Some(mark)
                }
                _ => None,
            };
        }
        self.misses.miss(void);
    }

    /// A yes from before `seen` did not get the turn of all windows. If the user
    /// took something away here meanwhile, it did not wait to the end, and
    /// nothing is known of who holds it.
    pub(super) fn yes_got_no_turn(&self, seen: Seen) {
        let takes = self.state().takes;
        if takes != seen.takes {
            self.yes_is_void(Void::from(VoidReason::TakenHere).counted(seen.takes, takes));
            return;
        }
        let trouble = why_none();
        let reason = if trouble.is_none_or(Trouble::is_held) {
            VoidReason::DataLock
        } else {
            VoidReason::NoLock
        };
        self.yes_is_void(Void {
            trouble,
            ..reason.into()
        });
    }

    /// The draft of a yes was gone when it was to be put in its place, or
    /// something else stood there: a "no" did that, or another program. One of
    /// this window is known.
    pub(super) fn yes_lost_its_draft(&self, seen: Seen) {
        let takes = self.state().takes;
        self.yes_is_void(if takes == seen.takes {
            Void::from(VoidReason::DraftGone)
        } else {
            Void::from(VoidReason::TakenHere).counted(seen.takes, takes)
        });
    }

    /// Where no "no" can be told no yes is written.
    pub(super) fn yes_lacks_its_marks(&self, why: NoYes) {
        self.yes_is_void(match why {
            NoYes::NotWritten(trouble) => Void {
                trouble,
                ..VoidReason::MarksUnwritable.into()
            },
            NoYes::Held => VoidReason::MarksLock.into(),
        });
    }

    /// Why the last yes this thread tried came to nothing, if one did since
    /// this was last asked: the first reason there was.
    pub fn take_void(&self) -> Option<Void> {
        self.misses.take()
    }

    /// A new yes begins on this thread: what was said of one before it is not
    /// about it.
    pub fn a_yes_begins(&self) {
        let _ = self.misses.take();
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
