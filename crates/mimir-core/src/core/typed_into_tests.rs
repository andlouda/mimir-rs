//! Which input counts as text of a pane, and which line is refused. Above
//! each test stands the line of `typed_into.rs` to revert to see it fail.

use super::*;
use crate::input_latch::{FirstLine, InputSource};

fn input(pane: u64) -> Request {
    Request::Input {
        pane: PaneId(pane),
        bytes: b"x".to_vec(),
    }
}

/// The stamp of a line of the user's own resume.
fn line() -> Stamp {
    Stamp::first_line(FirstLine {
        for_client: false,
        isolations: 0,
    })
}

/// The stamp of a line typed for a client whose request came in when the
/// core had been told of so many isolations.
fn line_for_client(isolations: u64) -> Stamp {
    Stamp::first_line(FirstLine {
        for_client: true,
        isolations,
    })
}

fn code(answer: Option<Response>) -> Option<ErrorCode> {
    match answer {
        Some(Response::Error { code, .. }) => Some(code),
        _ => None,
    }
}

fn isolate(pane: u64, isolated: bool) -> Request {
    Request::SealRecord {
        pane: PaneId(pane),
        isolated,
    }
}

// Fails if `TypedInto::takes` lets a first line through although its pane
// has taken text (return `None` in the place of `TYPED_FIRST`), or refuses
// the first text of a pane.
#[test]
fn a_line_that_may_only_be_first_is_refused_after_any_text() {
    let fresh = TypedInto::default();
    assert_eq!(fresh.takes(&input(1), line()), None);

    // What the user, a client or the core itself typed before.
    for before in [InputSource::User, InputSource::Client, InputSource::OnBehalf] {
        let typed = TypedInto::default();
        assert_eq!(typed.takes(&input(2), Stamp::now(before)), None);
        assert!(typed.holds(PaneId(2)));
        assert_eq!(code(typed.takes(&input(2), line())), Some(ErrorCode::Invalid), "{before:?}");
        // Other input of the core passes as it always did.
        assert_eq!(typed.takes(&input(2), Stamp::now(InputSource::OnBehalf)), None);
    }
    // Pasted text and a dropped file count like typed text.
    let pasted = TypedInto::default();
    let paste = Request::Paste {
        pane: PaneId(3),
        text: "rm -rf ".to_owned(),
        confirmed: false,
    };
    assert_eq!(pasted.takes(&paste, Stamp::now(InputSource::User)), None);
    assert_eq!(code(pasted.takes(&input(3), line())), Some(ErrorCode::Invalid));
}

// Fails if the word "first only" is kept beside the input again instead of
// in its stamp (a set of panes that the next `OnBehalf` input empties):
// finding R3-L1. Of two lines for one pane the second passed unrecognised,
// and another input of the core between the announcement and the line
// took the word, so that the line followed text.
#[test]
fn every_line_is_judged_by_its_own_stamp_and_no_other_input_is_taken_for_it() {
    // Two lines for one pane: the first is sent, the second is not.
    let twice = TypedInto::default();
    assert_eq!(twice.takes(&input(1), line()), None);
    assert_eq!(code(twice.takes(&input(1), line())), Some(ErrorCode::Invalid));
    assert_eq!(code(twice.takes(&input(1), line())), Some(ErrorCode::Invalid));

    // The command that installs tmux, or the path of an upload, typed by
    // the core just before the line: it is not refused in the line's
    // place, and the line does not follow it.
    let between = TypedInto::default();
    assert_eq!(between.takes(&input(2), Stamp::now(InputSource::OnBehalf)), None);
    assert_eq!(code(between.takes(&input(2), line())), Some(ErrorCode::Invalid));
}

// Fails if `TypedInto::existed_before` notes nothing: a session that was
// there before its pane may hold half a line nobody of this run typed.
#[test]
fn a_pane_whose_session_was_there_before_it_takes_no_line() {
    let panes = TypedInto::default();
    panes.existed_before(PaneId(1), true);
    panes.existed_before(PaneId(2), false);

    assert_eq!(code(panes.takes(&input(1), line())), Some(ErrorCode::Invalid));
    assert_eq!(panes.takes(&input(2), line()), None);
}

// Fails if `TypedInto::takes` no longer looks at the isolation for a line
// typed for a client (drop `noted.isolated.contains(&pane)`): finding
// R3-L2. An isolation the core took up before the line wins, however late
// it came; the user's own line is not held to it.
#[test]
fn a_pane_isolated_before_the_line_is_taken_up_gets_none_from_a_client() {
    let panes = TypedInto::default();
    let asked_at = panes.isolations();
    // The request of the client came in; then the user isolated the pane.
    assert_eq!(panes.takes(&isolate(1, true), Stamp::now(InputSource::User)), None);

    let refused = panes.takes(&input(1), line_for_client(asked_at));
    assert_eq!(code(refused), Some(ErrorCode::UnknownPane));
    // Refused or not, the pane is no fresh one any more.
    assert!(panes.holds(PaneId(1)));

    // `KeepIsolation` says the same, and the user's own line passes.
    let own = TypedInto::default();
    let kept = Request::KeepIsolation {
        pane: PaneId(2),
        isolated: true,
    };
    assert_eq!(own.takes(&kept, Stamp::now(InputSource::User)), None);
    assert_eq!(own.takes(&input(2), line()), None);

    // An isolation that ended before the request came in holds nothing up.
    let lifted = TypedInto::default();
    assert_eq!(lifted.takes(&isolate(3, true), Stamp::now(InputSource::User)), None);
    assert_eq!(lifted.takes(&isolate(3, false), Stamp::now(InputSource::User)), None);
    assert_eq!(lifted.takes(&input(3), line_for_client(lifted.isolations())), None);
}

// Fails if `TypedInto::takes` drops the comparison of
// `first.isolations` with `noted.isolations`: what a client may resume was
// looked at when its request came in, and another pane isolated since
// (whose session this may be) is not in that look.
#[test]
fn any_isolation_since_the_request_came_in_keeps_a_clients_line_out() {
    let panes = TypedInto::default();
    let asked_at = panes.isolations();
    assert_eq!(panes.takes(&isolate(9, true), Stamp::now(InputSource::User)), None);

    // Another pane than the one the line is for.
    let stale = panes.takes(&input(1), line_for_client(asked_at));
    assert_eq!(code(stale), Some(ErrorCode::Unavailable));
    // Asked again, with the isolation known, the line for a fresh pane goes.
    assert_eq!(panes.takes(&input(2), line_for_client(panes.isolations())), None);
    // The user's own line never waits for that.
    assert_eq!(panes.takes(&input(3), line()), None);
}

// Fails if `TypedInto::takes` counts what leaves no text
// (`stamp.leaves_text()` dropped): an answer of the terminal to the
// shell's own question would close every pane to the line.
#[test]
fn an_answer_of_the_terminal_and_a_report_of_the_mouse_are_no_text() {
    let pane = TypedInto::default();
    let report = Request::Input {
        pane: PaneId(4),
        bytes: b"\x1b[<35;10;5M".to_vec(),
    };
    assert_eq!(pane.takes(&input(4), Stamp::now(InputSource::Reply)), None);
    assert_eq!(pane.takes(&report, Stamp::now(InputSource::Pointer)), None);
    assert!(!pane.holds(PaneId(4)));
    // Another pane's text is not this pane's, and a pane that is gone is
    // forgotten.
    assert_eq!(pane.takes(&input(5), Stamp::now(InputSource::User)), None);
    assert!(pane.holds(PaneId(5)) && !pane.holds(PaneId(4)));
    pane.forget(PaneId(5));
    assert!(!pane.holds(PaneId(5)));
}

// Fails if `kind_of` forgets one of the requests that put text into a
// pane, or takes another for one.
#[test]
fn the_requests_that_put_text_into_a_pane_are_these_four() {
    let pane = PaneId(6);
    let text = [
        input(6),
        Request::Paste {
            pane,
            text: String::new(),
            confirmed: true,
        },
        Request::PasteAsText {
            pane,
            text: String::new(),
        },
        Request::UploadToPane {
            pane,
            source: mimir_proto::UploadSource::File {
                path: "/tmp/x".to_owned(),
            },
        },
    ];
    for request in text {
        assert_eq!(kind_of(&request), Kind::Text(pane), "{request:?}");
    }
    // Asking, resizing and closing leave no text; the line of a resume is
    // text when it comes as its own input, not when it is asked for.
    let none = [
        Request::ShellWaits { pane },
        Request::ClosePane { pane },
        Request::InstallTmux { pane },
        Request::TypeResume {
            pane,
            project: "p".to_owned(),
            session: "s".to_owned(),
            expected: None,
        },
    ];
    for request in none {
        assert_eq!(kind_of(&request), Kind::Other, "{request:?}");
    }
    assert_eq!(kind_of(&isolate(6, true)), Kind::Isolation(pane, true));
}
