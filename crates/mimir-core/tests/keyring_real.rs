//! MANUAL: Mimir's client of the Secret Service API against a real,
//! throwaway keyring (`e2e/keyring-gnome-manual.sh`; `docs/BLOCKED.md`,
//! finding VK-M4). Ignored by default: `cargo test` and `ci/check.sh` never
//! run it. Only the script runs it, with the address of a bus it started
//! itself and a keyring daemon with a home and a keyring of its own.
//!
//! It takes one address and no other: the one that script gives its bus
//! inside the sandbox it makes, where nothing of the user exists. The place
//! of the socket is looked at as well ([`is_the_bus_of_the_script`]), so
//! that it can never be pointed at the session bus of the user.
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

use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::time::Duration;

use mimir_core::keyring::{KeyringBackend, KeyringItem};
use mimir_core::keyring_system::{Patience, SystemKeyring};
use mimir_core::secrets::Secret;

const BUS: &str = "MIMIR_E2E_KEYRING_BUS";
const ROUNDS: &str = "MIMIR_E2E_KEYRING_ROUNDS";
/// The socket of the bus of the script, inside its sandbox. Outside there is
/// no such path.
const ONLY: &str = "/mimir-keyring-e2e/bus/socket";
const MARK: &str = "mimir-e2e";
const NAME: &str = "ssh/0123456789abcdef0123456789abcdef/login";
const OTHER_NAME: &str = "ssh/0123456789abcdef0123456789abcdef/jump";
const LABEL: &str = "Mimir e2e: Build box (SSH)";

/// Why this is not the bus of the script, or nothing. The path alone would
/// be a word: the directory has to be this user's and nobody else's, with
/// nothing on the way that leads elsewhere, and it is not where the session
/// has its sockets.
fn is_the_bus_of_the_script(
    address: &str,
    only: &Path,
    runtime: Option<&Path>,
) -> Result<(), &'static str> {
    if address != format!("unix:path={}", only.display()) {
        return Err("another address");
    }
    let directory = only.parent().ok_or("no directory")?;
    if std::fs::canonicalize(directory).ok().as_deref() != Some(directory) {
        return Err("the directory is not there, or a link leads to it");
    }
    let place = std::fs::symlink_metadata(directory).map_err(|_| "no directory")?;
    let me = rustix::process::getuid().as_raw();
    if !place.is_dir() || place.uid() != me || place.mode() & 0o7777 != 0o700 {
        return Err("the directory is open to others");
    }
    let of_a_session = |runtime: &Path| {
        let runtime = std::fs::canonicalize(runtime).unwrap_or_else(|_| runtime.to_owned());
        directory.starts_with(runtime)
    };
    if directory.starts_with("/run/user") || runtime.is_some_and(of_a_session) {
        return Err("the runtime directory of a session");
    }
    Ok(())
}

/// Finding KR-M3: only the bus of the script is taken. This runs with every
/// check and touches no bus.
///
/// Would fail if: `is_the_bus_of_the_script` looked at the text alone.
#[test]
fn no_other_bus_than_that_of_the_script_is_taken() {
    use std::os::unix::fs::PermissionsExt;
    let place = tempfile::tempdir().unwrap();
    let root = std::fs::canonicalize(place.path()).unwrap();
    let directory = root.join("bus");
    let open_to = |mode| {
        std::fs::set_permissions(&directory, std::fs::Permissions::from_mode(mode)).unwrap();
    };
    let only = directory.join("socket");
    let address = format!("unix:path={}", only.display());
    let taken =
        |address: &str, runtime: Option<&Path>| is_the_bus_of_the_script(address, &only, runtime);
    assert!(taken(&address, None).is_err(), "no such directory");
    std::fs::create_dir(&directory).unwrap();
    open_to(0o700);
    assert_eq!(taken(&address, None), Ok(()));
    assert!(taken(&format!("{address},guid=00"), None).is_err());
    assert!(taken("unix:path=/run/user/1000/bus", None).is_err());
    assert!(
        taken(&address, Some(root.as_path())).is_err(),
        "a runtime directory"
    );
    open_to(0o755);
    assert!(taken(&address, None).is_err(), "open to others");
    open_to(0o700);
    // A link in the place of the directory.
    std::fs::rename(&directory, root.join("elsewhere")).unwrap();
    std::os::unix::fs::symlink(root.join("elsewhere"), &directory).unwrap();
    assert!(taken(&address, None).is_err(), "a link");
}

#[test]
#[ignore = "manual: run e2e/keyring-gnome-manual.sh, which starts a throwaway keyring for it"]
fn manual_against_a_real_throwaway_keyring() {
    let address = std::env::var(BUS)
        .unwrap_or_else(|_| panic!("{BUS} is not set: run e2e/keyring-gnome-manual.sh"));
    let runtime = std::env::var_os("XDG_RUNTIME_DIR");
    assert_eq!(
        is_the_bus_of_the_script(&address, Path::new(ONLY), runtime.as_deref().map(Path::new)),
        Ok(()),
        "not the bus of e2e/keyring-gnome-manual.sh: this test talks to no other"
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
    assert_eq!(keyring.get(NAME).map(|found| found.is_some()), Ok(false));
    assert_eq!(keyring.kept(), Ok(Vec::new()));
    println!("manual keyring test: {rounds} read sessions, all opened");
}
