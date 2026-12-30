//! What the log says when the ways into the vault are changed while the
//! vault cannot vouch for them, and when a new key of the vault gives up
//! a secret of Mimir's own.
//!
//! Third review of the vault's patch (25 December 2026):
//!
//! - **VH3-M1.** A change of the ways writes the record of the ways anew
//!   from the head. Made while the head says something else than the
//!   record ("changed") or while the record is gone ("lost"), it takes the
//!   warning of the page away: so it is written into the log with that
//!   state, and a key that is added while the ways read "changed" is the
//!   user's confirmation of the list as the form showed it, logged as that.
//!   Nothing here stops anything: the proofs of the ways decide who gets a
//!   new key of the vault.
//! - **VH3-M4.** A new key of the vault makes final what was missing or did
//!   not open among Mimir's own secrets (`crate::secrets::GivenUp`): one
//!   entry for each, once the new key stands and only if it does. The new
//!   key says itself what it was; the forms said before what
//!   follows from it.
//!
//! The entries are the window's, name nothing beside their word
//! (`crate::audit::VAULT_ACTIONS`) and go into the core's own log, which counts
//! what it cannot take: none of them is a condition of the act.

use mimir_proto::Response;

use crate::secrets::{Vault, WaysStand};
use crate::security_log::SecurityLog;
use crate::vault_lock::vault_entry;

/// The ways were changed while the head said something else of them than
/// the vault keeps under its key.
pub const CHANGED_WHILE_DIFFERING: &str = "vault_ways_changed_while_differing";
/// The ways were changed while what the vault keeps of them was gone.
pub const CHANGED_WHILE_LOST: &str = "vault_ways_changed_while_lost";
/// A key was added while the ways read "changed": the user confirmed the
/// list of the ways as it stood.
pub const WAYS_CONFIRMED: &str = "vault_ways_confirmed";

/// The words of this module, all in `crate::audit::VAULT_ACTIONS`.
pub const WORDS: [&str; 3] = [CHANGED_WHILE_DIFFERING, CHANGED_WHILE_LOST, WAYS_CONFIRMED];

/// Which change of the ways a request makes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Act {
    /// A hardware key becomes a way in: the head gets a way, the vault
    /// keeps its key.
    KeyAdded,
    /// A new key of the vault: a way removed, another master password, the
    /// take-over.
    NewKey,
}

/// Runs a change of the ways (`change`) and writes into the log, after it,
/// what this module says of it: what it gave up, and in which state the ways
/// were. Nothing for a change that was refused.
pub(crate) fn around(
    vault: Option<&Vault>,
    log: &SecurityLog,
    act: Act,
    change: impl FnOnce() -> Response,
) -> Response {
    let Some(vault) = vault else {
        return change();
    };
    match act {
        Act::KeyAdded => {
            let before = vault.ways_stand().ok();
            let answer = change();
            if !is_refusal(&answer) {
                write_all(log, word_of(before, act));
            }
            answer
        }
        // The new key itself says what it was made over: it had the key of
        // the vault in hand, also where the vault was locked (review of the
        // branch, M1 and L5). Two requests may run at once, so what is there
        // may be another one's: whoever comes first writes it, and nobody
        // drops it (finding L1 of the review of `ea61f7d0`).
        Act::NewKey => {
            let answer = change();
            while let Some(note) = vault.take_new_key_note() {
                write_all(log, note.given_up.iter().map(|kind| kind.word()));
                write_all(log, word_of(Some(note.stand), act));
                // The log has them, or counts them as not written. What is
                // left in the vault is said again at the next opening.
                let _ = vault.given_up_is_said(&note.given_up);
            }
            answer
        }
    }
}

/// After the vault was opened: writes what a new key gave up and the log
/// never got, because the run ended between the two (finding L2 of the
/// review of `ea61f7d0`). The words stood in the vault with the new key.
pub(crate) fn left_unsaid(vault: &Vault, log: &SecurityLog) {
    let unsaid = vault.given_up_unsaid().unwrap_or_default();
    write_all(log, unsaid.iter().map(|kind| kind.word()));
    let _ = vault.given_up_is_said(&unsaid);
}

/// The word for a change of this kind made in this state, if it has one.
fn word_of(stand: Option<WaysStand>, act: Act) -> Option<&'static str> {
    match (stand?, act) {
        (WaysStand::Changed, Act::KeyAdded) => Some(WAYS_CONFIRMED),
        (WaysStand::Changed, Act::NewKey) => Some(CHANGED_WHILE_DIFFERING),
        (WaysStand::Lost, _) => Some(CHANGED_WHILE_LOST),
        (WaysStand::Same | WaysStand::Interrupted, _) => None,
    }
}

/// Whether nothing was changed: a key that was held back or refused has
/// answers of its own beside the errors.
fn is_refusal(answer: &Response) -> bool {
    matches!(
        answer,
        Response::Error { .. } | Response::KeyHeld { .. } | Response::KeyRefused { .. }
    )
}

fn write_all(log: &SecurityLog, words: impl IntoIterator<Item = &'static str>) {
    for word in words {
        log.after(vault_entry(word));
    }
}

#[cfg(test)]
#[path = "vault_ways_log_tests.rs"]
mod tests;
