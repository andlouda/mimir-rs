//! No test reaches the session bus of the user (`.cargo/config.toml`).
//!
//! Behind the session bus are the user's keyring (Secret Service), the
//! desktop notices and every other service of the desktop. A test that
//! asked for "the session bus" and got the real one could read, write or
//! delete entries of the user's keyring, or have a locked keyring put its
//! question on the user's screen. So the runner of cargo gives every test
//! program an address of the session bus with nothing behind it, as it
//! takes the variables of the SSH agent away
//! (`tests/ssh_environment.rs`). Unsetting the variable would not do: a
//! D-Bus client without an address falls back to `$XDG_RUNTIME_DIR/bus`,
//! which is the real bus.
//!
//! A test that needs a bus starts its own (`tests/support/secret_service.rs`,
//! `tests/vault_screen_lock.rs`) and hands its address over itself.

use std::path::Path;
use std::time::{Duration, Instant};

const VARIABLE: &str = "DBUS_SESSION_BUS_ADDRESS";
const PREFIX: &str = "unix:path=";

/// The address this test program was started with names a socket that is
/// not there, in a directory that is not there.
///
/// Would fail if: the runner in `.cargo/config.toml` no longer set
/// `DBUS_SESSION_BUS_ADDRESS` (or only unset it), or the test program was
/// started without cargo. Run tests through cargo.
#[test]
fn the_address_of_the_session_bus_names_nothing() {
    assert_nothing_is_there();
}

/// What the test above holds. The other tests of this file ask for the
/// session bus on purpose, and each asks this first (finding KR-L6): tests
/// run in any order, and one started without cargo would otherwise have
/// reached the real bus before anything failed.
fn assert_nothing_is_there() {
    let address = std::env::var(VARIABLE).unwrap_or_else(|_| {
        panic!("{VARIABLE} is not set: run tests through cargo (.cargo/config.toml)")
    });
    let path = address.strip_prefix(PREFIX).unwrap_or_else(|| {
        panic!("{VARIABLE} is not the address of the runner: run tests through cargo")
    });
    assert!(
        !path.contains(','),
        "one plain path and nothing else: {address}"
    );
    let path = Path::new(path);
    assert!(path.is_absolute(), "{address}");
    assert!(
        std::fs::symlink_metadata(path).is_err(),
        "something is at the address of the session bus the tests were given"
    );
    let directory = path.parent().expect("a directory");
    assert!(
        std::fs::symlink_metadata(directory).is_err(),
        "the directory of that address is there: somebody could put a bus into it"
    );
    // Not the bus of the user either way round.
    if let Ok(runtime) = std::env::var("XDG_RUNTIME_DIR") {
        assert!(!path.starts_with(&runtime), "{address}");
    }
}

/// Whoever asks zbus for "the session bus" in a test gets no connection,
/// and gets that answer at once.
///
/// Would fail if: the runner in `.cargo/config.toml` no longer set the
/// address (zbus would connect to `$XDG_RUNTIME_DIR/bus`, the real bus).
#[test]
fn asking_for_the_session_bus_connects_to_nothing() {
    assert_nothing_is_there();
    let clock = tokio::runtime::Builder::new_current_thread()
        // As the thread of the keyring makes it (`keyring_system.rs`): zbus
        // may run on this runtime and then needs its sockets.
        .enable_all()
        .build()
        .unwrap();
    let began = Instant::now();
    let connected = clock.block_on(async {
        tokio::time::timeout(
            Duration::from_secs(30),
            zbus::connection::Builder::session().build(),
        )
        .await
    });
    match connected {
        Ok(Err(_)) => {}
        Ok(Ok(_)) => panic!("a test reached a session bus: run tests through cargo"),
        Err(_) => panic!("asking for the session bus hung"),
    }
    assert!(began.elapsed() < Duration::from_secs(20));
}

/// Mimir's own way to the keyring, as the program makes it
/// (`SystemKeyring::of_session`), finds no keyring in a test: none is
/// offered, nothing is read, listed, kept or deleted.
///
/// Would fail if: the runner no longer set the address, or
/// `SystemKeyring::of_session` looked for the bus anywhere else than where
/// the session bus is named (a path of its own making, say).
#[cfg(feature = "system-keyring")]
#[test]
fn the_keyring_of_the_session_is_out_of_reach_of_a_test() {
    use mimir_core::keyring::{KeyringBackend, KeyringError};
    use mimir_core::keyring_system::SystemKeyring;
    use mimir_core::secrets::Secret;

    assert_nothing_is_there();
    let keyring = SystemKeyring::of_session();
    let began = Instant::now();
    assert!(!keyring.available());
    let name = "ssh/0123456789abcdef0123456789abcdef/login";
    assert_eq!(
        keyring.get(name).map(|found| found.is_some()),
        Err(KeyringError::Missing)
    );
    assert_eq!(keyring.kept(), Err(KeyringError::Missing));
    assert_eq!(
        keyring.put(name, &Secret::new(b"not-a-real-password".to_vec())),
        Err(KeyringError::Missing)
    );
    assert_eq!(keyring.delete(name), Err(KeyringError::Missing));
    // Five questions; each would wait five seconds if it waited at all.
    assert!(began.elapsed() < Duration::from_secs(20));
    assert_eq!(keyring.under_way(), 0);
}
