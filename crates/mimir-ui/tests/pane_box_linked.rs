//! A socket with a second name nobody finds makes no box (`docs/SPEC.md`,
//! "Wer lauscht"). Alone in this file: the system lists the socket for the
//! whole machine, so while it is there no other test gets a box either, and
//! `cargo` runs one file after the other.

use mimir_proto::Exit;

#[path = "support/pane_box.rs"]
mod support;

use support::{reaches, with_a_socket};

/// Finding H1: a second hard link in another directory. Fails if a box is
/// made that covers only the first, or if the refusal does not say which
/// socket it is: take `every_name_is_known` out of `listeners.rs`.
#[tokio::test(flavor = "multi_thread")]
async fn a_socket_with_a_second_name_elsewhere_makes_no_box_and_is_named() {
    let Some((place, home, _listener)) = with_a_socket("d/s".as_ref()) else {
        return;
    };
    std::fs::create_dir(home.join("o")).expect("made");
    std::fs::hard_link(home.join("d/s"), home.join("o/s")).expect("linked");
    let boxes = place.boxes();
    let why = boxes.can().expect_err("no box");
    assert!(!why.is_machines(), "no pane opens without a box for it");
    let said = boxes.said().expect("what the box said");
    let socket = std::fs::canonicalize(home.join("d")).expect("a directory");
    assert_eq!(said, format!("linked 0 {}", socket.join("s").display()));
    // And a box that is started all the same runs nothing.
    let (said, exit) = place.says("echo ran").await;
    assert_eq!(exit, Exit::Code(125));
    assert!(!said.lines().any(|line| line == "ran"), "{said}");
    // Without the second name there is one again.
    std::fs::remove_file(home.join("o/s")).expect("removed");
    assert!(!reaches(&place, "d/s").await);
}
