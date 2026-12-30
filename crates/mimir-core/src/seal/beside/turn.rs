//! The turn of all windows at the directory of the entries, and what may be
//! written with it and without it (`docs/SPEC.md`, "Das Register neben dem
//! Tresor" and "Was du nach dem Ja wegnimmst, gilt": without that lock there is
//! no yes).
//!
//! Whoever has the turn has an [`Alone`], and only [`of_all_windows`] makes one.
//! What can make less of what is restricted asks for it, so a yes, a loss that
//! counts as said or a draft that goes cannot be written without it. A "no"
//! without the turn is written into a file of its own ([`Beside::say_apart`]);
//! only the draft of the end of a vault is written into its place all the same,
//! and restricts no less than what is there ([`Beside::write_no`]).
//!
//! The lock is one for the whole directory, and it is not the same thread's
//! twice: a step that takes the turn inside another one has the outer one's
//! answer, whether that got it or not. So a change that begins with the turn
//! ([`crate::access`]) goes through everything below it in one, and waits once.
//! How long it waits is a matter of what it is for ([`Waits`]): a program that
//! stands still with the lock must not hold up a "no" at the window's thread.

use std::cell::{Cell, RefCell};
use std::fs::File;
use std::io::ErrorKind;
use std::marker::PhantomData;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::super::lock;
use super::{Beside, Now, Said};
use crate::deadlines::{LOG_ENTRY_BEHIND, LOG_HELD_MEMORY};
use crate::line_file;
use crate::patience::Deadline;
use crate::store::Store;
use crate::trouble::Trouble;

/// Every other window waits. It ends with the turn it was made in.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Alone<'a>(PhantomData<&'a ()>);

thread_local! {
    /// The turns this thread is in: at which store, and whether it got it. By
    /// the store and not by its directory: two windows are two stores, also in
    /// a test that has both on one thread.
    static IN_TURN: RefCell<Vec<(usize, bool)>> = const { RefCell::new(Vec::new()) };
    /// Why this thread did not get the last turn it asked for ([`why_none`]).
    static WHY_NONE: Cell<Option<Trouble>> = const { Cell::new(None) };
}

/// Why this thread did not get the turn it last asked for: [`Trouble::is_held`]
/// where somebody else had it to the end. Asked in the step that goes without,
/// for the words the user is told; nothing is decided by it. `None` after one
/// it got.
pub(crate) fn why_none() -> Option<Trouble> {
    WHY_NONE.with(Cell::get)
}

/// Notes it, and is no turn.
fn none_for<T>(source: &std::io::Error) -> Option<T> {
    WHY_NONE.with(|why| why.set(Some(Trouble::from(source))));
    None
}

/// How long somebody waits for the turn.
#[derive(Clone, Copy)]
pub(crate) enum Waits<'a> {
    /// A whole patience.
    Whole,
    /// A moment ([`A_MOMENT`]), for a "no" at a click: the window stands still
    /// meanwhile, and it is written without the turn as well. It was told before
    /// ([`super::later_no`]), so it wins against every yes either way. The moment
    /// is for another "no": two that write less into one entry at the same time
    /// would write over each other. A step inside it that writes a register asks
    /// for the turn itself then.
    Briefly,
    /// The same where no register holds the word: nothing inside it asks again,
    /// and what the entry says is kept beside the vault as well ([`goes_without`]).
    OnceBriefly,
    /// A whole patience, as long as this says so: a yes that a "no" voided waits
    /// no longer, for that "no" stands behind it.
    While(&'a dyn Fn() -> bool),
}

/// Longer than another window takes for one small write, and too short to be
/// seen.
const A_MOMENT: Duration = Duration::from_millis(40);
/// How often one that waits asks whether it still has to.
const LOOKS_EVERY: Duration = Duration::from_millis(20);

impl Waits<'_> {
    /// The lock on the directory, or `None` when the time is over.
    fn lock<'f>(
        self,
        directory: &'f File,
        gave_up: &mut Option<Instant>,
    ) -> Option<line_file::Held<'f>> {
        let behind = gave_up.is_some_and(|at| at.elapsed() < LOG_HELD_MEMORY);
        let patience = match self {
            Waits::Briefly | Waits::OnceBriefly => A_MOMENT,
            _ if behind => LOG_ENTRY_BEHIND,
            _ => crate::audit::RECORD_PATIENCE,
        };
        let deadline = Deadline::after(patience);
        loop {
            let step = match self {
                Waits::While(_) => deadline.at_most(LOOKS_EVERY),
                Waits::Whole | Waits::Briefly | Waits::OnceBriefly => deadline,
            };
            match line_file::alone(directory, step, &mut None) {
                Ok(held) => {
                    *gave_up = None;
                    WHY_NONE.with(|why| why.set(None));
                    return Some(held);
                }
                Err(source) if source.kind() == ErrorKind::TimedOut => {
                    let _ = none_for::<()>(&source);
                }
                // A directory that takes no lock at all: no use in waiting.
                Err(source) => return none_for(&source),
            }
            if deadline.is_over() {
                // Only who waited a whole patience knows that somebody stands
                // still.
                if patience == crate::audit::RECORD_PATIENCE {
                    *gave_up = Some(Instant::now());
                }
                return None;
            }
            if !matches!(self, Waits::While(wanted) if wanted()) {
                return None;
            }
        }
    }
}

/// This thread is in a turn, until this is dropped.
struct Within(());

impl Within {
    fn begin(store: usize, alone: bool) -> Self {
        IN_TURN.with(|turns| turns.borrow_mut().push((store, alone)));
        Self(())
    }
}

impl Drop for Within {
    fn drop(&mut self) {
        IN_TURN.with(|turns| {
            turns.borrow_mut().pop();
        });
    }
}

/// The turn of all windows at the directory of this store. One that does not
/// get it in time goes on without (`None`): a "no" is never dropped for a
/// program that stands still. Nothing may be called a loss then, and nothing
/// may be given. `gave_up` is when the caller last waited for nothing, `waits` how
/// long it does.
///
/// Without a store there are no files, and nobody to wait for.
pub(crate) fn of_all_windows<T>(
    store: Option<&Arc<Store>>,
    gave_up: &Mutex<Option<Instant>>,
    waits: Waits<'_>,
    step: impl FnOnce(Option<Alone<'_>>) -> T,
) -> T {
    crate::turns::taking("the turn at the files beside the vault");
    let Some(store) = store else {
        return step(Some(Alone(PhantomData)));
    };
    let of = Arc::as_ptr(store).addr();
    let outer = IN_TURN.with(|turns| {
        let turns = turns.borrow();
        turns.iter().rev().find(|(at, _)| *at == of).copied()
    });
    if let Some((_, alone)) = outer {
        return step(alone.then_some(Alone(PhantomData)));
    }
    let directory = File::open(store.directory()).map_or_else(|source| none_for(&source), Some);
    let mut waited = *lock(gave_up);
    let held = directory
        .as_ref()
        .and_then(|directory| waits.lock(directory, &mut waited));
    *lock(gave_up) = waited;
    // One that only tried is in no turn: what needs it inside asks for itself.
    let tried = held.is_none() && matches!(waits, Waits::Briefly);
    let within = (!tried).then(|| Within::begin(of, held.is_some()));
    let done = step(held.is_some().then_some(Alone(PhantomData)));
    drop(within);
    drop(held);
    done
}

/// Whether this thread is in a step that waited for the turn at this store and
/// did not get it. Another window may be writing a "no" of its own into the same
/// entry then, and write over this one.
pub(crate) fn goes_without(store: &Arc<Store>) -> bool {
    let of = Arc::as_ptr(store).addr();
    IN_TURN.with(|turns| {
        let turns = turns.borrow();
        let turn = turns.iter().rev().find(|(at, _)| *at == of);
        turn.is_some_and(|(_, alone)| !alone)
    })
}

impl Beside {
    /// The turn of all windows at the files beside the vault
    /// ([`of_all_windows`]).
    pub(in crate::seal) fn alone<T>(&self, step: impl FnOnce(Option<Alone<'_>>) -> T) -> T {
        of_all_windows(self.store().as_ref(), &self.gave_up, Waits::Whole, step)
    }

    /// What it says, read in the turn: nobody is in the middle of a write.
    pub(in crate::seal) fn now_in_turn(&self, _turn: Alone<'_>) -> Now {
        self.with(&self.on_disk())
    }

    /// Writes this in the place of what is there, whatever that restricts.
    /// `false` if it is only in memory.
    pub(super) fn write(&self, said: Said, _turn: Alone<'_>) -> bool {
        self.put_down(said)
    }

    /// Writes the draft of an end without the turn: with everything that is
    /// there already. What does not fit may be half a write of another window,
    /// and is not written down as a loss. Whoever has the turn may write over it;
    /// the window that asked for the end goes by its memory then
    /// ([`super::draft`]). No "no" of the user's goes this way.
    fn write_no(&self, mut said: Said) -> bool {
        let there = match self.with(&self.on_disk()) {
            Now::Is(there) => there.limits,
            Now::Lost | Now::Unread => None,
        };
        if let Some(there) = there {
            let limits = said.limits.as_ref();
            if !limits.is_some_and(|limits| limits.restricts_no_less_than(&there)) {
                said.as_well(&there);
            }
        }
        self.put_down(said)
    }

    /// For the draft of an end, which is written in any case: whole with the
    /// turn, and with what is there without it.
    pub(super) fn write_by(&self, said: Said, turn: Option<Alone<'_>>) -> bool {
        match turn {
            Some(turn) => self.write(said, turn),
            None => self.write_no(said),
        }
    }
}
