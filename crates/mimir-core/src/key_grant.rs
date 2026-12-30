//! That somebody proved a hardware key that is a way into the vault, kept
//! for the moment it takes to unplug it and plug in the new one
//! (`docs/SPEC.md`, "Jeder Zugang berechtigt"; decision of the owner of 29
//! December 2026).
//!
//! One key is at the port at a time, so the proof by a key and the key that
//! is to be added cannot be in one request. The proof leaves a note here,
//! and the request that adds the key takes it.
//!
//! - **It is for one key added, and for nothing else.** Nothing but
//!   `core::add_key` takes one.
//! - **It ends** when a key was added with it, after [`LASTS`] by the clock
//!   that cannot be set, when the vault locks or is opened anew (it names
//!   the opening it was given in, `Vault::opening`), when the user cancels,
//!   and after [`ATTEMPTS`] attempts that failed.
//! - **It is in the memory of the core and nowhere else**, and holds nothing
//!   of the key: a number, a time and a count. Printed, it says whether
//!   there is one.
//! - **No client reaches it.** The requests about it are the window's alone
//!   (the whole vault is no tool).

use std::fmt;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

/// How long the user has to swap the keys.
pub const LASTS: Duration = Duration::from_secs(120);
/// How many attempts to add a key may fail with one proof.
pub const ATTEMPTS: u8 = 3;

/// What was proved.
struct Grant {
    /// The opening of the vault it was proved in.
    opening: u64,
    until: Instant,
    failed: u8,
}

/// A grant in the hands of the request that uses it: nobody else has it
/// meanwhile. Dropped, it is used up.
#[must_use]
pub struct Taken {
    grant: Grant,
    /// How often the user had cancelled by then.
    cancelled: u64,
}

#[derive(Default)]
struct Kept {
    grant: Option<Grant>,
    cancelled: u64,
}

/// The one place of the grant in a core.
#[derive(Default)]
pub struct KeyGrant(Mutex<Kept>);

impl fmt::Debug for KeyGrant {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(if self.kept().grant.is_some() {
            "KeyGrant(there)"
        } else {
            "KeyGrant(not there)"
        })
    }
}

impl KeyGrant {
    fn kept(&self) -> MutexGuard<'_, Kept> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Somebody proved a key in this opening of the vault. Takes the place
    /// of what was there.
    pub fn give(&self, opening: u64, now: Instant) {
        self.kept().grant = now.checked_add(LASTS).map(|until| Grant {
            opening,
            until,
            failed: 0,
        });
    }

    /// The user cancels: it is gone, also where a request has it in hand.
    pub fn forget(&self) {
        let mut kept = self.kept();
        kept.grant = None;
        kept.cancelled = kept.cancelled.wrapping_add(1);
    }

    /// Hands it to a request, if it fits the opening the vault is in now
    /// (`None`: the vault is locked) and its time is not over. One that does
    /// not fit is gone.
    pub fn take(&self, opening: Option<u64>, now: Instant) -> Option<Taken> {
        let mut kept = self.kept();
        let grant = kept.grant.take()?;
        let fits = Some(grant.opening) == opening && now < grant.until;
        fits.then_some(Taken {
            grant,
            cancelled: kept.cancelled,
        })
    }

    /// The request that had it added nothing: it stays for another attempt,
    /// unless this was the last one or the user cancelled meanwhile.
    pub fn failed(&self, taken: Taken) {
        let mut kept = self.kept();
        let Taken {
            mut grant,
            cancelled,
        } = taken;
        grant.failed = grant.failed.saturating_add(1);
        let stays = grant.failed < ATTEMPTS && cancelled == kept.cancelled;
        // One given since is not written over.
        if stays && kept.grant.is_none() {
            kept.grant = Some(grant);
        }
    }
}

#[cfg(test)]
#[path = "key_grant_tests.rs"]
mod tests;
