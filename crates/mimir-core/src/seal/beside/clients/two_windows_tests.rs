//! A "no" about a client that is said without the turn of all windows (L8 of
//! the review of `9f0e38b7`), and one where the list cannot be opened.

use super::tests::{start, ID};
use super::*;

/// One window has the turn and stands still in the middle of its work, and
/// another one removes a client and lowers one meanwhile. Fails if that one
/// writes the list as well (`InTurn::say` without the turn), for the two would
/// write over each other; if a third window does not know the words; or if
/// settling forgets a lower one than it settled.
#[test]
fn a_no_without_the_turn_and_a_list_written_with_it_both_hold() {
    let directory = tempfile::tempdir().unwrap();
    let open = || Arc::new(Store::open(directory.path()).unwrap());
    let (mine, others) = (open(), open());
    let (one, other) = (start(&mine), start(&others));
    let third = |client: &str| {
        let run = start(&mine);
        let nos = run.now();
        assert!(!nos.doubt);
        let level = run.at_most(&nos, client, Level::Run);
        (run.is_removed(&nos, client), level)
    };
    one.turn(|turn| {
        assert!(turn.is_alone());
        other.turn(|late| {
            assert!(!late.is_alone());
            assert!(late.keep(ID, ClientNo::Removed));
            assert!(late.keep("b", ClientNo::AtMost(Level::Navigate)));
            late.took();
        });
        let note = mine.get::<HeldNote>(HELD_KIND, CLIENTS.1).unwrap();
        assert!(note.is_none(), "the list is not written");
        assert!(turn.keep("c", ClientNo::AtMost(Level::Read)));
    });
    assert_eq!(third(ID), (true, Level::Run));
    assert_eq!(third("b"), (false, Level::Navigate));
    assert_eq!(third("c"), (false, Level::Read));
    assert!(other.is_removed(&other.now(), ID));

    one.turn(|turn| {
        let nos = turn.with_those_alone(&turn.now()).unwrap();
        assert!(nos.removed.contains(ID) && nos.highest.len() == 2);
        // Settled at a higher level than the one that was said meanwhile.
        assert!(turn.forget_alone("b", ClientNo::AtMost(Level::Write)));
    });
    assert_eq!(third("b"), (false, Level::Navigate));
    one.turn(|turn| {
        assert!(turn.forget_alone("b", ClientNo::AtMost(Level::Navigate)));
        assert!(turn.forget_alone(ID, ClientNo::Removed));
    });
    assert_eq!(third("b"), (false, Level::Run));
    assert_eq!(third(ID), (false, Level::Run));
}

/// The list cannot be opened for a moment, while a client is removed with the
/// turn. Fails if that is written down as a loss, for nobody could connect any
/// more then; or if the removal is kept nowhere. Not as root.
#[test]
fn a_list_that_cannot_be_opened_is_no_loss() {
    use std::os::unix::fs::PermissionsExt;
    let directory = tempfile::tempdir().unwrap();
    let store = Arc::new(Store::open(directory.path()).unwrap());
    let lower = |turn: &InTurn<'_>| turn.keep("b", ClientNo::AtMost(Level::Read));
    assert!(start(&store).turn(lower));
    let place = directory.path().join(BESIDE_KIND);
    let mode = |mode| {
        std::fs::set_permissions(&place, std::fs::Permissions::from_mode(mode)).unwrap();
    };
    mode(0o000);
    let kept = start(&store).turn(|turn| turn.keep(ID, ClientNo::Removed));
    mode(0o700);
    assert!(kept);
    let run = start(&store);
    let nos = run.now();
    assert!(!nos.doubt && nos.highest.contains_key("b"));
    assert!(run.is_removed(&nos, ID));
}
