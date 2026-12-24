//! Waiting for a lock with an end to it.
//!
//! A lock another program holds may never come: that program can be stopped
//! in the middle (`kill -STOP`, a debugger, a frozen container). Whoever
//! waits for one without an end stands still with it, and here that was the
//! thread that writes what the user takes away, the threads of the core and
//! the end of the program (finding R6 of the seventh review).

use std::fs::{File, TryLockError};
use std::io;
use std::sync::{Mutex, MutexGuard, TryLockError as TryMutexError};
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
