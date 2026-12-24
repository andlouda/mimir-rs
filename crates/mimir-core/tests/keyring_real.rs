//! MANUAL: Mimir's client of the Secret Service API against a real,
//! throwaway keyring (`e2e/keyring-gnome-manual.sh`; `docs/BLOCKED.md`,
//! finding VK-M4). Ignored by default: `cargo test` and `ci/check.sh` never
//! run it. Only the script runs it, with the address of a bus it started
//! itself and a keyring daemon with a home and a keyring of its own.
//!
//! It refuses every address that is not in a work directory of that
//! script, so that it can never be pointed at the session bus of the user.
//!
//! What it checks that the stand-in of `tests/keyring_system.rs` cannot:
//! that a real keyring makes the same session key as Mimir, over many
//! sessions (a shared secret with a zero byte in front comes about once in
//! 256 sessions; a client that leaves that byte out before HKDF fails
//! exactly then, which looks like a keyring that refuses now and then),
//! and that it takes Mimir's `Unlock`, `CreateItem`, `GetSecret`, `Delete`
//! and the properties as Mimir sends them.
//!
//! No secret in this file is anyone's.
#![cfg(feature = "system-keyring")]

use std::time::Duration;

use mimir_core::keyring::{KeyringBackend, KeyringItem};
use mimir_core::keyring_system::{Patience, SystemKeyring};
use mimir_core::secrets::Secret;

const BUS: &str = "MIMIR_E2E_KEYRING_BUS";
const ROUNDS: &str = "MIMIR_E2E_KEYRING_ROUNDS";
/// What the work directory of the script is called: no other bus is taken.
const ONLY_IN: &str = "/mimir-keyring-e2e.";
const MARK: &str = "mimir-e2e";
const NAME: &str = "ssh/0123456789abcdef0123456789abcdef/login";
const OTHER_NAME: &str = "ssh/0123456789abcdef0123456789abcdef/jump";
const LABEL: &str = "Mimir e2e: Build box (SSH)";

#[test]
#[ignore = "manual: run e2e/keyring-gnome-manual.sh, which starts a throwaway keyring for it"]
fn manual_against_a_real_throwaway_keyring() {
    let address = std::env::var(BUS)
        .unwrap_or_else(|_| panic!("{BUS} is not set: run e2e/keyring-gnome-manual.sh"));
    assert!(
        address.starts_with("unix:path=") && address.contains(ONLY_IN),
        "not a bus of e2e/keyring-gnome-manual.sh: this test talks to no other"
    );
    let rounds: usize = std::env::var(ROUNDS)
        .ok()
        .and_then(|rounds| rounds.parse().ok())
        .unwrap_or(1200);
    // No patience for a question: this bus has nobody who could put one,
    // and the keyring was opened by the script.
    let keyring = SystemKeyring::at(&address, MARK).with_patience(Patience {
        call: Duration::from_secs(20),
        prompt: Duration::ZERO,
    });
    assert!(keyring.available(), "the throwaway keyring is not there");
    assert_eq!(keyring.kept(), Ok(Vec::new()), "the keyring is not new");

    // Kept once, read in many sessions: each read is a key exchange of its
    // own, and every one has to open what the keyring sealed.
    let word = b"not-a-real-password".to_vec();
    assert_eq!(
        keyring.put_labelled(NAME, LABEL, &Secret::new(word.clone())),
        Ok(())
    );
    for round in 0..rounds {
        let read = keyring
            .get(NAME)
            .map(|found| found.map(|secret| secret.expose().to_vec()));
        assert_eq!(read, Ok(Some(word.clone())), "session {round} of {rounds}");
    }
    // And kept in many sessions: each write is sealed under a new key that
    // the keyring has to make the same way.
    for round in 0..rounds / 10 {
        let word = format!("not-a-real-password-{round}").into_bytes();
        assert_eq!(
            keyring.put_labelled(NAME, LABEL, &Secret::new(word.clone())),
            Ok(()),
            "write {round}"
        );
        let read = keyring
            .get(NAME)
            .map(|found| found.map(|secret| secret.expose().to_vec()));
        assert_eq!(read, Ok(Some(word)), "write {round}");
    }

    // Listed by name and description, once: every write took the place of
    // the one before.
    assert_eq!(
        keyring.entries(),
        Ok(vec![KeyringItem {
            id: NAME.to_owned(),
            label: LABEL.to_owned(),
        }])
    );
    // Bytes that are no text, and a second name beside the first.
    let bytes: Vec<u8> = (0..=255u8).rev().collect();
    assert_eq!(
        keyring.put_labelled(OTHER_NAME, LABEL, &Secret::new(bytes.clone())),
        Ok(())
    );
    let read = keyring
        .get(OTHER_NAME)
        .map(|found| found.map(|secret| secret.expose().to_vec()));
    assert_eq!(read, Ok(Some(bytes)));
    let mut names = keyring.kept().unwrap();
    names.sort();
    assert_eq!(names, [OTHER_NAME, NAME]);

    // Forgotten, both, and nothing is left under Mimir's mark.
    assert_eq!(keyring.delete(NAME), Ok(true));
    assert_eq!(keyring.delete(OTHER_NAME), Ok(true));
    assert_eq!(keyring.delete(NAME), Ok(false));
    assert_eq!(
        keyring.get(NAME).map(|found| found.is_some()),
        Ok(false)
    );
    assert_eq!(keyring.kept(), Ok(Vec::new()));
    println!("manual keyring test: {rounds} read sessions, all opened");
}
