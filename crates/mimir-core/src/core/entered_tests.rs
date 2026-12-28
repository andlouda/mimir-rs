//! How a pane begins once it is known which session it is in
//! (`super::judged`; findings M1 and M6 of the review of 27 December 2026).
//! With a real tmux: `tests/closed_sessions.rs`.

use mimir_proto::ClosedWhy;

use super::*;

const ASKED_S: u64 = 1_000;

fn made(at: u64, id: u64) -> Made {
    Made { at, id: Some(id) }
}

fn entering(new: bool) -> Entering {
    Entering {
        closed: None,
        isolated: false,
        new,
        asked_s: ASKED_S,
    }
}

fn there(session: Option<Made>, speaks_since: Option<u64>) -> Arrived {
    Arrived {
        came: Came::There(session),
        speaks_since,
    }
}

/// (closed, isolated) of a pane without marks in a core that keeps a record.
fn begins(entering: Entering, arrived: Arrived) -> (Option<ClosedWhy>, bool) {
    let judged = judged(entering, arrived, &[], &[], true);
    (judged.closed, judged.isolated)
}

/// Finding M6: tmux said "no such session", the start waited, and the client
/// entered one that was there by then. Fails if `judged` believes what was
/// said before the start, or takes a session made after the pane was asked
/// for as one of before.
#[test]
fn a_session_that_appeared_while_the_start_waited_is_isolated() {
    let isolated = (Some(ClosedWhy::SessionUnjudged), true);
    let any = there(Some(made(900, 4)), Some(0));
    assert_eq!(begins(entering(true), any), isolated);
    assert_eq!(begins(entering(true), there(None, Some(0))), isolated);
    let later = there(Some(made(ASKED_S + 1, 4)), Some(0));
    assert_eq!(begins(entering(false), later), isolated);
    let unknown = Arrived {
        came: Came::Unknown,
        speaks_since: Some(0),
    };
    assert_eq!(begins(entering(false), unknown), isolated);
    // It is no pane of this run's own either, for `may_lift`.
    assert!(!judged(entering(true), any, &[], &[], true).new);

    // Its own client made it: new, whatever was known before.
    let own = Arrived {
        came: Came::Made(None),
        speaks_since: None,
    };
    assert_eq!(begins(entering(false), own), (None, false));
    assert!(judged(entering(false), own, &[], &[], true).new);
    // One whose client got into none shows why, and nothing else.
    let nowhere = Arrived {
        came: Came::Nowhere,
        speaks_since: None,
    };
    assert_eq!(begins(entering(false), nowhere), (None, false));
}

/// Finding M1: fails if a session of before is open although the record does
/// not reach back to it, or cannot speak at all (`speaks_since` is `None`
/// with a vault, and where the record was not whole).
#[test]
fn a_session_of_before_is_open_only_where_the_record_is_whole_since_before_it() {
    let before = (Some(ClosedWhy::BeforeTheRecord), false);
    let session = Some(made(900, 4));
    assert_eq!(begins(entering(false), there(session, None)), before);
    assert_eq!(
        begins(entering(false), there(session, Some(900_001))),
        before
    );
    assert_eq!(begins(entering(false), there(None, Some(0))), before);
    let whole = there(session, Some(900_000));
    assert_eq!(begins(entering(false), whole), (None, false));

    // One this run made is known without the record.
    let own = [made(900, 4)];
    let again = judged(entering(false), there(session, None), &[], &own, true);
    assert_eq!((again.closed, again.isolated), (None, false));
    let another = [made(900, 5)];
    let not_it = judged(entering(false), there(session, None), &[], &another, true);
    assert_eq!(not_it.closed, Some(ClosedWhy::BeforeTheRecord));
    // A core that never kept a record misses none.
    let without = judged(entering(false), there(session, None), &[], &[], false);
    assert_eq!(without.closed, None);
}

/// Fails if the session is told by the name it was asked by: by what tmux
/// says of the one that was entered, it is a marked one.
#[test]
fn a_session_that_could_be_a_marked_one_is_that_one() {
    let mark = |stood: bool| Marked {
        held_in: "pane-3".to_owned(),
        made: Some(made(900, 4)),
        stood,
    };
    let whole = Some(0);
    for (session, stood, wanted) in [
        (
            Some(made(900, 4)),
            true,
            (Some(ClosedWhy::SessionUnjudged), true),
        ),
        (
            Some(made(900, 4)),
            false,
            (Some(ClosedWhy::SessionUnjudged), false),
        ),
        (None, true, (Some(ClosedWhy::SessionUnjudged), true)),
        (Some(made(900, 5)), true, (None, false)),
    ] {
        let judged = judged(
            entering(false),
            there(session, whole),
            &[mark(stood)],
            &[],
            true,
        );
        assert_eq!(
            (judged.closed, judged.isolated),
            wanted,
            "{session:?} {stood}"
        );
    }
    // The reason that was known before the start stays.
    let mut known = entering(false);
    known.closed = Some(ClosedWhy::Entered);
    let session = there(Some(made(900, 4)), whole);
    let judged = judged(known, session, &[mark(true)], &[], true);
    assert_eq!(judged.closed, Some(ClosedWhy::Entered));
    assert!(judged.isolated);
}
