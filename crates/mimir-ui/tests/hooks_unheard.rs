//! A run that cannot make the socket of the hooks says why, and leaves what is
//! in the way where it is (`docs/SPEC.md`, "Der Agent fragt gerade selbst
//! etwas"; finding M4 of the review of `c481c9e0..9d07e04f`).

use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixListener;

use mimir_ui::places::{hooks_unheard_notice, listen_for_hooks};

/// The production change this fails for: the run going on without the socket
/// and without a word, or with a word that does not say what is in the way.
#[test]
fn what_keeps_the_hooks_from_being_heard_is_said() {
    rust_i18n::set_locale("en");
    let place = tempfile::tempdir().unwrap();
    std::fs::set_permissions(place.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    let audit = place.path().join("audit");
    let socket = place.path().join("hook.sock");

    std::fs::write(&socket, "a plain file").unwrap();
    let why = listen_for_hooks(&socket, &audit).expect_err("a file is in the way");
    assert_eq!(std::fs::read_to_string(&socket).unwrap(), "a plain file");
    let said = hooks_unheard_notice(Some(&socket), &why);
    assert!(
        said.contains("no socket") && said.contains(socket.to_str().unwrap()),
        "{said}"
    );
    std::fs::remove_file(&socket).unwrap();

    let other = UnixListener::bind(&socket).unwrap();
    let why = listen_for_hooks(&socket, &audit).expect_err("somebody listens there");
    assert!(why.contains("another program"), "{why}");
    drop(other);

    std::fs::set_permissions(place.path(), std::fs::Permissions::from_mode(0o755)).unwrap();
    let why = listen_for_hooks(&socket, &audit).expect_err("open to others");
    assert!(!why.is_empty());
    std::fs::set_permissions(place.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    assert!(listen_for_hooks(&socket, &audit).is_ok());
    assert!(hooks_unheard_notice(None, "").contains("XDG_RUNTIME_DIR"));
}
