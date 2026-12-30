//! What this run knows of the two places that say when the screen is locked
//! (`docs/SPEC.md`, "Erst gehört, dann geglaubt"): whether Mimir listens there
//! now, and whether it has heard a lock there since it began to.
//!
//! A subscription that stands proves nothing: a locker that tells nobody is
//! as quiet as a screen nobody locks. So "only on screen lock and suspend"
//! counts as "never by time" only once a lock was heard
//! ([`crate::vault_lock::in_force`]). It is kept in memory alone: a note on
//! the disk could only loosen, and any program of the user's could write it.
//!
//! The watch over the vault writes it and the core reads it, without a lock
//! the two could wait for ([`crate::vault_watch`]).

use std::sync::atomic::{AtomicU8, Ordering};

/// Who says that the screen is locked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LockSource {
    /// logind on the system bus ([`crate::screen_lock`]).
    Logind,
    /// The screen saver of the desktop on the session bus
    /// ([`crate::screen_saver`]).
    ScreenSaver,
}

impl LockSource {
    /// The bit that says that Mimir listens there, and the one that says that
    /// it heard a lock.
    fn bits(self) -> (u8, u8) {
        match self {
            Self::Logind => (1, 2),
            Self::ScreenSaver => (4, 8),
        }
    }
}

/// Both sources. Written by the watch over the vault and by nobody else.
#[derive(Debug, Default)]
pub(crate) struct ScreenLocks(AtomicU8);

impl ScreenLocks {
    fn has(&self, bit: u8) -> bool {
        self.0.load(Ordering::SeqCst) & bit != 0
    }

    /// Whether the subscription to this source stands.
    pub(crate) fn stands(&self, source: LockSource) -> bool {
        self.has(source.bits().0)
    }

    /// Whether a lock was heard from a source whose subscription still
    /// stands.
    pub(crate) fn heard(&self) -> bool {
        [LockSource::Logind, LockSource::ScreenSaver]
            .into_iter()
            .any(|source| self.stands(source) && self.has(source.bits().1))
    }

    /// The subscription began or was lost. Either way nothing was heard from
    /// it yet: what an earlier one heard says nothing of who is there now.
    pub(crate) fn listening(&self, source: LockSource, stands: bool) {
        let (standing, heard) = source.bits();
        let others = self.0.load(Ordering::SeqCst) & !(standing | heard);
        let now = if stands { others | standing } else { others };
        self.0.store(now, Ordering::SeqCst);
    }

    /// A lock was heard from this source.
    pub(crate) fn heard_from(&self, source: LockSource) {
        self.0.fetch_or(source.bits().1, Ordering::SeqCst);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Fails if a subscription alone counts as a lock that was heard, if one
    /// that is lost or made anew keeps what the last one heard, if a late word
    /// of a lost one counts, or if one
    /// source speaks for the other.
    #[test]
    fn only_a_lock_from_a_subscription_that_stands_is_heard() {
        let (one, other) = (LockSource::Logind, LockSource::ScreenSaver);
        for (one, other) in [(one, other), (other, one)] {
            let locks = ScreenLocks::default();
            assert!(!locks.stands(one) && !locks.heard());
            locks.listening(one, true);
            assert!(locks.stands(one) && !locks.stands(other));
            assert!(!locks.heard());
            locks.heard_from(one);
            assert!(locks.heard());
            // What becomes of the other changes nothing here.
            locks.listening(other, true);
            locks.listening(other, false);
            assert!(locks.heard() && locks.stands(one));
            // Lost, and made anew.
            locks.listening(one, false);
            assert!(!locks.heard() && !locks.stands(one));
            // A word of the lost one that comes late says nothing.
            locks.heard_from(one);
            assert!(!locks.heard());
            locks.listening(one, true);
            assert!(!locks.heard());
        }
    }
}
