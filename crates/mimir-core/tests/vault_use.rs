//! What counts as a use of the vault (`docs/SPEC.md`, "Selbstsperre des
//! Tresors"; finding M8 of the third review): only what the user does with
//! the vault in the window keeps it open. What Mimir does by itself, or
//! for a client, an agent or a host, never does: the index of the seals it
//! writes when the window writes an entry, the key of the record, and the
//! secrets a login takes out of the vault, whoever opened it.
//!
//! Before, each of these went through `SecretSource::get` or
//! `SecretSource::put` of the vault, which start the time without use
//! anew: a client that opened panes now and then, or a host that logged
//! in again and again, kept the vault from ever locking itself by time.

use std::sync::Arc;
use std::time::{Duration, Instant};

use mimir_core::access::RULE_KIND;
use mimir_core::record::RecordVault;
use mimir_core::seal::Seals;
use mimir_core::secrets::{Secret, SecretId, SecretSource, Vault};
use mimir_core::store::Store;

/// A time without use far longer than the test.
const LIMIT: Duration = Duration::from_secs(3600);
/// Long enough that a use in between shows in what is left.
const PAUSE: Duration = Duration::from_millis(50);
/// The secret of a profile's login, as the password helper reads it.
const LOGIN: &str = "ssh/0123456789abcdef0123456789abcdef/login";

fn open_vault(place: &std::path::Path) -> Arc<Vault> {
    let vault = Arc::new(Vault::open(place));
    vault
        .set_up(&Secret::new(b"not-a-real-master-password".to_vec()))
        .unwrap();
    vault
}

/// How long the vault has at `at` until it locks itself.
fn left(vault: &Vault, at: Instant) -> Duration {
    vault.locks_in(at, LIMIT).expect("the vault is open")
}

#[test]
fn what_mimir_does_by_itself_with_the_vault_is_no_use_of_it() {
    let place = tempfile::tempdir().unwrap();
    let vault = open_vault(place.path());
    let login = SecretId::new(LOGIN).unwrap();
    // The user keeps a password for a profile, in the window: a use.
    SecretSource::put(vault.as_ref(), &login, &Secret::new(b"not-real".to_vec())).unwrap();
    let at = Instant::now() + Duration::from_secs(60);
    let before = left(&vault, at);
    std::thread::sleep(PAUSE);

    // The window seals an entry: the key and the index of the seals are
    // made, read and written.
    let directory = tempfile::tempdir().unwrap();
    let store = Store::open(directory.path()).unwrap();
    let seals = Seals::of_vault(vault.clone());
    let id = Store::new_id().unwrap();
    let rule = serde_json::json!({ "tool": "focus_pane" });
    store.put(RULE_KIND, &id, &rule).unwrap();
    assert!(seals.seal_written(RULE_KIND, &id, &rule));
    assert_eq!(left(&vault, at), before, "the seals used the vault");

    // The record keeps its key.
    assert!(vault
        .change_record_key(&mut |_| Some(Secret::new(vec![7; 32])))
        .unwrap());
    assert_eq!(left(&vault, at), before, "the record used the vault");

    // A login takes the password, as the password helper and a login with
    // a key of Mimir's do.
    assert!(vault.get_quietly(&login).unwrap().is_some());
    assert!(vault.quietly().get(&login).unwrap().is_some());
    assert_eq!(left(&vault, at), before, "a login used the vault");

    // What the user does in the window still counts.
    assert!(SecretSource::get(vault.as_ref(), &login).unwrap().is_some());
    assert!(left(&vault, at) > before, "the user's use does not count");
}
