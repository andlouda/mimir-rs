//! Every action on the vault has a line in the core's own log
//! (`docs/SPEC.md`, "Jede Handlung am Tresor steht im Protokoll"; decision
//! 19 a of the owner; finding V-M4 of the audit of 25 December 2026).
//!
//! The line comes once the vault is done with the change and its turn is
//! free: no line is written inside a change of the vault ([`crate::turns`]).
//! What was refused is not in the log as done. A line that cannot be written
//! takes nothing back; it is counted ([`crate::security_log`]).
//!
//! The lines name no way, no key and no secret. A secret that was kept or
//! forgotten names its profile, by its id.

use mimir_proto::{ErrorCode, KeyRefusal, Response};

use crate::audit::AuditEntry;
use crate::secrets::Vault;
use crate::security_log::SecurityLog;
use crate::vault_lock::vault_entry;

/// An action on the vault, as the log names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VaultChange {
    SetUp,
    OpenedByMaster,
    OpenedByKey,
    /// A wrong PIN, or a hardware key that is no way in.
    KeyWrong,
    /// The user locked the vault in the window.
    LockedAsked,
    KeyAdded,
    WayRemoved,
    MasterChanged,
    /// A hardware key added after another one was proved.
    KeyAddedByKey,
    /// Another master password, with a hardware key as the proof.
    MasterChangedByKey,
    /// A master password for a vault that had none, proved the same way.
    MasterSetByKey,
    /// Several ways removed in one step, and maybe a new master password
    /// with it. Each way that went has a [`VaultChange::WayRemoved`] of its
    /// own beside it.
    KeptOnly,
    TakenOver,
    Deleted,
    SecretStored,
    SecretForgotten,
}

impl VaultChange {
    pub const ALL: [VaultChange; 16] = [
        VaultChange::SetUp,
        VaultChange::OpenedByMaster,
        VaultChange::OpenedByKey,
        VaultChange::KeyWrong,
        VaultChange::LockedAsked,
        VaultChange::KeyAdded,
        VaultChange::WayRemoved,
        VaultChange::MasterChanged,
        VaultChange::KeyAddedByKey,
        VaultChange::MasterChangedByKey,
        VaultChange::MasterSetByKey,
        VaultChange::KeptOnly,
        VaultChange::TakenOver,
        VaultChange::Deleted,
        VaultChange::SecretStored,
        VaultChange::SecretForgotten,
    ];

    /// The word of the entry: one of [`crate::audit::VAULT_ACTIONS`].
    pub const fn word(self) -> &'static str {
        match self {
            VaultChange::SetUp => "vault_set_up",
            VaultChange::OpenedByMaster => "vault_opened_master",
            VaultChange::OpenedByKey => "vault_opened_key",
            VaultChange::KeyWrong => "vault_key_wrong",
            VaultChange::LockedAsked => "vault_locked_asked",
            VaultChange::KeyAdded => "vault_key_added",
            VaultChange::WayRemoved => "vault_way_removed",
            VaultChange::MasterChanged => "vault_master_changed",
            VaultChange::KeyAddedByKey => "vault_key_added_by_key",
            VaultChange::MasterChangedByKey => "vault_master_changed_by_key",
            VaultChange::MasterSetByKey => "vault_master_set_by_key",
            VaultChange::KeptOnly => "vault_ways_kept_only",
            VaultChange::TakenOver => "vault_taken_over",
            VaultChange::Deleted => "vault_deleted",
            VaultChange::SecretStored => "vault_secret_stored",
            VaultChange::SecretForgotten => "vault_secret_forgotten",
        }
    }
}

/// Writes the line of something that has happened.
pub(crate) fn happened(log: &SecurityLog, change: VaultChange) {
    log.after(vault_entry(change.word()));
}

/// Writes the line of a secret of this profile that was kept or forgotten.
pub(crate) fn happened_to_secret(log: &SecurityLog, change: VaultChange, profile: &str) {
    // An id the log would not take is left out, and the line stands.
    let profile = Some(profile)
        .filter(|id| crate::audit::is_profile_id(id))
        .map(str::to_owned);
    log.after(AuditEntry {
        profile,
        ..vault_entry(change.word())
    });
}

/// Hands on the answer to a change of the vault that was just tried, and
/// writes its line if it was made.
pub(crate) fn told(log: &SecurityLog, change: VaultChange, answer: Response) -> Response {
    if !is_refusal(&answer) {
        happened(log, change);
    }
    answer
}

/// Runs something that may open the vault, and writes the line of the opening
/// if it did. Opening an open vault is none.
pub(crate) fn opened(
    log: &SecurityLog,
    vault: Option<&Vault>,
    change: VaultChange,
    open: impl FnOnce() -> Response,
) -> Response {
    let was_open = vault.is_some_and(Vault::is_open);
    let answer = open();
    if !was_open && !is_refusal(&answer) {
        happened(log, change);
        // What the run before this one did not get to say.
        if let Some(vault) = vault {
            crate::vault_ways_log::left_unsaid(vault, log);
        }
    }
    answer
}

/// Hands on the answer to a request that asked the hardware key, and writes a
/// line if it was refused because the PIN was wrong or the key is no way in.
/// `by_key`: the key was the proof or the way in, so that a wrong secret is
/// the key's; a wrong master password has its own line
/// (`vault_master_wrong`), written where it is checked.
pub(crate) fn key_tried(log: &SecurityLog, by_key: bool, answer: Response) -> Response {
    let wrong = match &answer {
        Response::KeyRefused { why, .. } => matches!(
            why,
            // The third wrong PIN in a row is said as "plug it in again".
            KeyRefusal::WrongPin | KeyRefusal::NeedsReplug | KeyRefusal::Locked
        ),
        Response::Error { code, .. } => by_key && *code == ErrorCode::WrongSecret,
        _ => false,
    };
    if wrong {
        happened(log, VaultChange::KeyWrong);
    }
    answer
}

/// Whether nothing was done.
fn is_refusal(answer: &Response) -> bool {
    matches!(
        answer,
        Response::Error { .. } | Response::KeyHeld { .. } | Response::KeyRefused { .. }
    )
}

#[cfg(test)]
#[path = "vault_changes_tests.rs"]
mod tests;
