//! Waiting for a lock with an end to it.
//!
//! A lock another program holds may never come: that program can be stopped
//! in the middle (`kill -STOP`, a debugger, a frozen container). Whoever
//! waits for one without an end stands still with it, and here that was the
//! thread that writes what the user takes away, the threads of the core and
//! the end of the program (finding R6 of the seventh review).

use std::collections::BTreeSet;
use std::fs::{File, TryLockError};
use std::io;
use std::sync::{Mutex, MutexGuard, PoisonError, TryLockError as TryMutexError};
use std::time::{Duration, Instant};

/// The first pause between two tries, and the longest.
const FIRST_PAUSE: Duration = Duration::from_micros(200);
const LONGEST_PAUSE: Duration = Duration::from_millis(20);

/// Until when somebody waits. One of these goes through every lock of one
/// piece of work, so that all of them together have one end.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Deadline(Instant);

impl Deadline {
    pub(crate) fn after(wait: Duration) -> Self {
        Self(Instant::now() + wait)
    }

    /// This deadline, or `wait` from now if that is sooner.
    pub(crate) fn at_most(self, wait: Duration) -> Self {
        Self(self.0.min(Instant::now() + wait))
    }

    pub(crate) fn is_over(self) -> bool {
        Instant::now() >= self.0
    }

    /// Tries until something comes, at least once; `None` when the time is
    /// over.
    fn keep_trying<T>(self, mut attempt: impl FnMut() -> io::Result<Option<T>>) -> io::Result<T> {
        let mut pause = FIRST_PAUSE;
        loop {
            if let Some(got) = attempt()? {
                return Ok(got);
            }
            let left = self.0.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "somebody else holds the lock",
                ));
            }
            std::thread::sleep(pause.min(left));
            pause = (pause * 2).min(LONGEST_PAUSE);
        }
    }

    /// The mutex, whatever a thread that panicked left in it.
    pub(crate) fn mutex<T>(self, mutex: &Mutex<T>) -> io::Result<MutexGuard<'_, T>> {
        self.keep_trying(|| match mutex.try_lock() {
            Ok(guard) => Ok(Some(guard)),
            Err(TryMutexError::Poisoned(poisoned)) => Ok(Some(poisoned.into_inner())),
            Err(TryMutexError::WouldBlock) => Ok(None),
        })
    }

    /// The lock on an open file or directory (`flock`), for this handle
    /// alone.
    pub(crate) fn alone(self, file: &File) -> io::Result<()> {
        self.keep_trying(|| taken(file.try_lock()))
    }

    /// The same, shared with others that ask for it shared.
    pub(crate) fn shared(self, file: &File) -> io::Result<()> {
        self.keep_trying(|| taken(file.try_lock_shared()))
    }
}

/// The order in which the threads of this program get at one thing they all
/// wait for: the order they came in (finding C20 of the review of 24
/// December 2026).
///
/// Waiting with an end means trying again and again, and whoever tries at
/// the right moment gets the lock. Under a burst on a slow disk a thread
/// that came first could lose every time to ones that came later, until its
/// time was over and its entry was refused. With a turn of its own each
/// thread waits for those before it and for nobody else.
///
/// A thread whose time is over before its turn gives the turn up, and the
/// line goes on without it.
#[derive(Debug, Default)]
pub(crate) struct Turns {
    line: Mutex<Line>,
}

#[derive(Debug, Default)]
struct Line {
    /// The number whose turn it is.
    serving: u64,
    /// The number the next one to come gets.
    next: u64,
    /// The numbers that gave up before their turn.
    gone: BTreeSet<u64>,
}

/// The turn of one thread. Dropped, the next one in the line has it.
#[derive(Debug)]
pub(crate) struct Turn<'a> {
    turns: &'a Turns,
    number: u64,
}

impl Turns {
    fn line(&self) -> MutexGuard<'_, Line> {
        self.line.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Takes a place in the line and waits for its turn, at most until
    /// `deadline`.
    pub(crate) fn wait(&self, deadline: Deadline) -> io::Result<Turn<'_>> {
        let number = {
            let mut line = self.line();
            let number = line.next;
            line.next = line.next.wrapping_add(1);
            number
        };
        // From here on dropping it passes the turn on or gives the place
        // up, whichever it comes to.
        let turn = Turn {
            turns: self,
            number,
        };
        deadline.keep_trying(|| Ok((self.line().serving == number).then_some(())))?;
        Ok(turn)
    }

    /// How many have come so far.
    #[cfg(test)]
    fn came(&self) -> u64 {
        self.line().next
    }
}

impl Drop for Turn<'_> {
    fn drop(&mut self) {
        let mut line = self.turns.line();
        if line.serving != self.number {
            line.gone.insert(self.number);
            return;
        }
        // On to the next one that still waits.
        loop {
            line.serving = line.serving.wrapping_add(1);
            let next = line.serving;
            if !line.gone.remove(&next) {
                break;
            }
        }
    }
}

/// What a try at a file lock came to: `None` to try again.
fn taken(tried: Result<(), TryLockError>) -> io::Result<Option<()>> {
    match tried {
        Ok(()) => Ok(Some(())),
        Err(TryLockError::WouldBlock) => Ok(None),
        Err(TryLockError::Error(error)) if error.kind() == io::ErrorKind::Interrupted => Ok(None),
        Err(TryLockError::Error(error)) => Err(error),
    }
}

#[cfg(test)]
mod turns_tests;

#[cfg(test)]
mod tests {
    use super::*;

    /// Fails if any of the three waits as `Mutex::lock` or `File::lock` do.
    #[test]
    fn a_lock_somebody_keeps_is_given_up_and_one_that_comes_is_taken() {
        let place = tempfile::tempdir().unwrap();
        let (one, other) = (
            File::open(place.path()).unwrap(),
            File::open(place.path()).unwrap(),
        );
        let short = || Deadline::after(Duration::from_millis(50));
        one.lock().unwrap();
        for tried in [short().alone(&other), short().shared(&other)] {
            assert_eq!(tried.unwrap_err().kind(), io::ErrorKind::TimedOut);
        }
        one.unlock().unwrap();
        short().alone(&other).unwrap();

        let mutex = Mutex::new(7);
        let held = mutex.lock().unwrap();
        assert!(short().mutex(&mutex).is_err());
        drop(held);
        assert_eq!(*short().mutex(&mutex).unwrap(), 7);

        // Somebody lets go while it is waited for.
        std::thread::scope(|scope| {
            let held = mutex.lock().unwrap();
            let waiting = scope.spawn(|| {
                Deadline::after(Duration::from_secs(20))
                    .mutex(&mutex)
                    .is_ok()
            });
            std::thread::sleep(Duration::from_millis(30));
            drop(held);
            assert!(waiting.join().unwrap());
        });
    }
}
