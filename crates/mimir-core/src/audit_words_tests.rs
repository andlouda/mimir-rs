//! Every fixed word has a form the log takes. One it does not take is never
//! written, and what waits in the core's own log behind it is not either
//! (`crate::security_log`): two words of the vault were too long until 28
//! December 2026.

use super::*;

/// Fails if a word of a list is longer than a line may say, or has a character
/// no word has.
#[test]
fn the_log_takes_every_word_there_is() {
    let lists: [&[&str]; 24] = [
        &ROLES,
        &USER_ACTIONS,
        &AI_CLIENT_ACTIONS,
        &PANE_ACTIONS,
        &SET_ACTIONS,
        &PRESET_ACTIONS,
        &BAR_ACTIONS,
        &HOOK_EVENTS,
        &HOOK_ACTIONS,
        &HOST_HOOK_ACTIONS,
        &HOST_HOOK_EVENTS,
        &HOST_SEEN_EVENTS,
        &HOST_KEY_ACTIONS,
        &CHECK_ACTIONS,
        &HOOK_PROGRAM_EVENTS,
        &RECORD_ACTIONS,
        &VAULT_ACTIONS,
        &PEER_ACTIONS,
        &SEAL_ACTIONS,
        &KEYRING_ACTIONS,
        &LOGIN_EVENTS,
        &KEY_EVENTS,
        &ACCEPTED_EVENTS,
        &CLIENT_EVENTS,
    ];
    let refused: Vec<_> = lists
        .iter()
        .flat_map(|list| list.iter())
        .filter(|word| !is_word(word))
        .collect();
    assert!(refused.is_empty(), "{refused:?}");
}

/// The words of the vault, written and read back as they are logged. Fails if
/// one of them is taken by one half of the log alone.
#[test]
fn every_word_of_the_vault_is_written_and_read() {
    let place = tempfile::tempdir().unwrap();
    let log = AuditLog::open(place.path()).unwrap();
    for word in VAULT_ACTIONS {
        assert!(
            log.record(&crate::vault_lock::vault_entry(word)).is_ok(),
            "{word}"
        );
    }
    let read = log.recent(VAULT_ACTIONS.len()).unwrap();
    assert_eq!((read.entries.len(), read.damaged), (VAULT_ACTIONS.len(), 0));
}
