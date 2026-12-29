//! In which order turns are taken, so that two threads never wait for each
//! other (`docs/SPEC.md`, "Reihenfolge der Sperren"; review of 27 December
//! 2026, H1).
//!
//! 1. The turn of the record of the agents (`RecordStore`).
//! 2. The turn of the vault (`Vault`): in this run, then over all programs.
//! 3. The lock of a log (`AuditLog`, [`crate::line_file`]).
//!
//! The lock on Mimir's file of known hosts and the one on the directory of
//! the entries (`crate::seal::beside`) come before all three.
//!
//! The turn of all runs at the record of the isolated panes
//! (`isolated_panes::all_runs::Turn`) stands by itself: whoever has it takes
//! none of these, and nobody takes it holding one of them. Within that
//! record the turn of the writers of this run comes before it, and the file
//! of the run after it.
//!
//! Whoever holds one may take one further down, never one further up. The
//! read of a sealed record holds the first and asks the vault for its key.
//! The one place where somebody else's code runs in the turn of the vault is
//! a change of a secret (`Vault::change_quietly`): it takes none at all, for
//! it would also hold up every other window for as long. What such a change
//! needs is collected before it.
//!
//! In a build with debug assertions, every test included, taking one there
//! panics at once, also where nobody else happens to hold it. That is all
//! that is checked: any other wrong order has to be found by reading.

use std::cell::Cell;

thread_local! {
    static CHANGING: Cell<bool> = const { Cell::new(false) };
}

/// This thread is in a change of a secret, until this is dropped.
pub(crate) struct Changing(());

pub(crate) fn changing() -> Changing {
    CHANGING.with(|changing| changing.set(true));
    Changing(())
}

impl Drop for Changing {
    fn drop(&mut self) {
        CHANGING.with(|changing| changing.set(false));
    }
}

/// Said by whoever is about to take one of the turns.
pub(crate) fn taking(what: &str) {
    debug_assert!(
        !CHANGING.with(Cell::get),
        "{what} is taken in a change of a secret of the vault"
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Fails if a turn can be taken in a change of a secret, or if one
    /// cannot be taken after it.
    #[test]
    fn no_turn_is_taken_in_a_change_of_a_secret() {
        taking("a turn");
        let inside = changing();
        assert!(std::panic::catch_unwind(|| taking("a turn")).is_err());
        drop(inside);
        taking("a turn");
    }
}
