//! Whether a vault was seen in this run: the one latch that every part of
//! the core asks before it takes the weaker path of "no vault"
//! (`docs/SPEC.md`, "Verschlüsselt mit dem Vault"; findings H2 of the
//! review of the sealed record).
//!
//! The vault is files of the user's, and so is everything beside it. Any
//! process of the user can rename the head of the vault, and then the vault
//! says "not set up" ([`crate::secrets::VaultState::NotSetUp`]). Whoever
//! decides on that word alone, call by call, can be made to drop its
//! protection in the middle of a run: the record would be written plain,
//! the seals over what grants rights would count as absent. So that word is
//! believed only while no vault was ever seen:
//!
//! - **Seen** is a vault that was set up (open or locked) at any moment of
//!   this run, or, at the start, what only a vault leaves behind: the public
//!   key of the record (`record.pub`) or a sealed file of its entries
//!   ([`crate::record::RecordStore`] looks at the disk once, when it is
//!   made).
//! - **Once seen, always seen** for the run. A vault that is gone after it
//!   was seen is taken as locked, never as absent: the record keeps
//!   sealing (or lets its entries wait in memory), the seals withhold
//!   ([`crate::seal::SealState::Gone`]).
//! - **Only the user ends it**: [`VaultSeen::ended`], after the user deleted
//!   the vault in the window with a proof. Nothing else lowers the latch.
//!
//! What it cannot do: whoever removes the head of the vault, `record.pub`
//! and every sealed file of the record before Mimir starts leaves nothing
//! behind that a run could tell from a device that never had a vault. The
//! window then says "no vault" in plain words (the page "Vault", the page
//! "History", the page "AI"), which is what the user would notice.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use crate::secrets::VaultState;

/// The latch of a run. Cheap to clone; every clone is the same latch, so
/// that the record and the seals of one run decide alike.
#[derive(Debug, Clone, Default)]
pub struct VaultSeen(Arc<AtomicBool>);

impl VaultSeen {
    /// A latch that has seen nothing yet.
    pub fn new() -> Self {
        Self::default()
    }

    /// A vault, or what only a vault leaves behind, was seen.
    pub fn saw(&self) {
        self.0.store(true, Ordering::SeqCst);
    }

    /// Whether a vault was seen in this run (and not ended by the user
    /// since).
    pub fn seen(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }

    /// Notes what the vault says now and answers whether a vault counts as
    /// there: it is set up now, or it was seen before. The one question
    /// every caller asks instead of comparing with
    /// [`VaultState::NotSetUp`] itself.
    pub fn counts(&self, state: VaultState) -> bool {
        if state != VaultState::NotSetUp {
            self.saw();
        }
        self.seen()
    }

    /// The same for a caller that only knows whether a vault is set up.
    pub fn counts_set_up(&self, set_up: bool) -> bool {
        if set_up {
            self.saw();
        }
        self.seen()
    }

    /// The user ended the vault in the window: from now on there is none,
    /// as at a start without one.
    pub fn ended(&self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn once_seen_a_vault_counts_until_the_user_ends_it() {
        let seen = VaultSeen::new();
        assert!(!seen.counts(VaultState::NotSetUp));
        assert!(seen.counts(VaultState::Locked));
        // Gone afterwards: still counts, in every clone.
        let other = seen.clone();
        assert!(other.counts(VaultState::NotSetUp));
        assert!(seen.counts_set_up(false));
        seen.ended();
        assert!(!other.counts(VaultState::NotSetUp));
        assert!(other.counts_set_up(true));
    }
}
