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
//!   entry for each, before the vault is rewritten. The entry says that
//!   the new key was asked for in that state; the forms said before what
//!   follows from it.
//!
//! The entries are the window's, name nothing beside their word
//! (`crate::audit::VAULT_ACTIONS`) and are written as far as the log can be
//! written: none of them is a condition of the act.

use mimir_proto::Response;

use crate::audit::{AuditLog, AuditSink};
use crate::secrets::{Vault, WaysStand};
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

/// How the ways stood before the change; `None` where it cannot be told (a
/// locked vault, no vault).
struct Before(Option<WaysStand>);

/// Runs a change of the ways (`change`) and writes into the log what this
/// module says of it: before it what it gives up, after it in which state
/// the ways were.
pub(crate) fn around(
    vault: Option<&Vault>,
    log: Option<&AuditLog>,
    act: Act,
    change: impl FnOnce() -> Response,
) -> Response {
    let before = before(vault, log, act);
    let answer = change();
    after(&before, act, &answer, log);
    answer
}

/// Looked at before the change. For a new key of the vault, every secret
/// of Mimir's own that it will give up is written into the log now.
fn before(vault: Option<&Vault>, log: Option<&AuditLog>, act: Act) -> Before {
    let Some(vault) = vault else {
        return Before(None);
    };
    if act == Act::NewKey {
        for kind in vault.own_given_up().unwrap_or_default() {
            write(log, kind.word());
        }
    }
    Before(vault.ways_stand().ok())
}

/// After the change: if it was made (`answer` is no refusal, neither of the
/// core nor of the hardware key) while the
/// ways read "changed" or "lost", that is written into the log.
fn after(before: &Before, act: Act, answer: &Response, log: Option<&AuditLog>) {
    if is_refusal(answer) {
        return;
    }
    if let Some(word) = word_of(before.0, act) {
        write(log, word);
    }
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

fn write(log: Option<&AuditLog>, word: &'static str) {
    if let Some(log) = log {
        let _ = log.record(&vault_entry(word));
    }
}

#[cfg(test)]
#[path = "vault_ways_log_tests.rs"]
mod tests;
