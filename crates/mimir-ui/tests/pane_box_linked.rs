//! A socket with a second name nobody finds (`docs/SPEC.md`, "Wer lauscht").
//! It made no box until 30 December 2026, and so any program could lay one
//! link and keep every pane from opening. Now the box is made, and the guard
//! holds the name: it judges by the socket.

use mimir_testkit::skip;

#[path = "support/pane_box.rs"]
mod support;

use support::{reaches, with_a_socket};

/// Finding H1 of the review of `w-box3`: a second hard link in another
/// directory. Fails if it keeps a box from being made, if the name the system
/// lists is not covered, or if a program gets through by the other one: let
/// `Files::judge` say `through` without asking who listens.
#[tokio::test(flavor = "multi_thread")]
async fn a_socket_with_a_second_name_elsewhere_is_not_reached_and_stops_nothing() {
    let Some((place, home, listener)) = with_a_socket("d/s".as_ref()) else {
        return;
    };
    std::fs::create_dir(home.join("o")).expect("made");
    std::fs::hard_link(home.join("d/s"), home.join("o/s")).expect("linked");
    assert_eq!(place.boxes().can(), Ok(()));
    assert!(!reaches(&place, "d/s").await, "the listed name is covered");
    if !std::path::Path::new("/usr/bin/python3").exists() {
        skip("no python3 to connect with");
        return;
    }
    let code = r#"
import os, socket
s = socket.socket(socket.AF_UNIX)
try:
    s.connect(os.path.join(os.environ["HOME"], "o/s")); print("reached")
except OSError as e:
    print(e.errno)
"#;
    std::fs::write(home.join("try.py"), code).expect("written");
    let (said, _) = place.says("python3 -I \"$HOME/try.py\"").await;
    assert_eq!(said, "13\n");
    // Whoever listens saw one connection that said nothing, at most.
    listener.set_nonblocking(true).expect("set");
    while let Ok((mut taken, _)) = listener.accept() {
        let mut byte = [0_u8; 1];
        let read = std::io::Read::read(&mut taken, &mut byte);
        assert!(matches!(read, Ok(0) | Err(_)), "{read:?}");
    }
}

/// The same class. Fails if a directory the user has closed, with a socket in
/// it, keeps a box from being made: two commands of any program.
#[tokio::test(flavor = "multi_thread")]
async fn a_socket_behind_a_closed_directory_stops_nothing() {
    use std::os::unix::fs::PermissionsExt;
    let Some((place, home, _listener)) = with_a_socket("d/s".as_ref()) else {
        return;
    };
    let mode = |mode: u32| {
        let mode = std::fs::Permissions::from_mode(mode);
        std::fs::set_permissions(home.join("d"), mode).expect("set");
    };
    mode(0o000);
    let can = place.boxes().can();
    mode(0o700);
    assert_eq!(can, Ok(()));
}
