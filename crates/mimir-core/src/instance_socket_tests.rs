//! Where the socket of Mimir's tmux server can lie, for "there is none"
//! (`super::tmux_socket_places`, `TmuxSocket::is_nowhere`).

use std::ffi::OsStr;
use std::path::PathBuf;

use super::tmux_socket_places;
use crate::core::TmuxSocket;

/// Fails if the directory of `TMUX_TMPDIR` is left out, or if `/tmp` is where
/// the variable is set: tmux takes it where the variable names no directory.
#[test]
fn both_places_of_a_socket_are_looked_at() {
    let below_tmp = PathBuf::from("/tmp/tmux-1000/mimir");
    let places = |named: Option<&str>| tmux_socket_places(named.map(OsStr::new), 1000, "mimir");
    assert_eq!(places(None), std::slice::from_ref(&below_tmp));
    assert_eq!(places(Some("")), std::slice::from_ref(&below_tmp));
    assert_eq!(
        places(Some("/run/user/1000")),
        [PathBuf::from("/run/user/1000/tmux-1000/mimir"), below_tmp]
    );
}

/// Fails if anything but the system's "no such file" counts as nowhere: a
/// file of any kind, a link that leads nowhere, a place that is no directory.
#[test]
fn a_socket_is_nowhere_only_where_the_system_says_so() {
    let place = tempfile::tempdir().unwrap();
    let at = |name: &str| place.path().join(name);
    std::fs::write(at("a file"), b"").unwrap();
    std::os::unix::fs::symlink(at("nothing"), at("a link")).unwrap();
    assert!(TmuxSocket::Path(at("nothing")).is_nowhere());
    assert!(TmuxSocket::Path(at("no directory/nothing")).is_nowhere());
    for name in ["a file", "a link", "a file/below"] {
        assert!(!TmuxSocket::Path(at(name)).is_nowhere(), "{name}");
    }
}
