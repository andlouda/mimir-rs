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

/// The stamp of a line that starts a session which resumes plainly.
fn line() -> Stamp {
    Stamp::first_line(FirstLine {
        must_be_isolated: false,
    })
}

/// The stamp of a line that starts a session which resumes isolated.
fn isolated_line() -> Stamp {
    Stamp::first_line(FirstLine {
        must_be_isolated: true,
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
        how: mimir_proto::IsolatedHow::User,
    }
}

/// The panes there are in these tests: 1 to 8.
fn there() -> HashMap<PaneId, ()> {
    (1..=8).map(|pane| (PaneId(pane), ())).collect()
}

/// What `noted` says when the core takes `request` up.
fn took(noted: &TypedInto, request: &Request, stamp: Stamp) -> Option<Response> {
    noted.takes(request, stamp, &there())
}

// Fails if `TypedInto::takes` lets a first line through although its pane
// has taken text (return `None` in the place of `TYPED_FIRST`), or refuses
// the first text of a pane.
#[test]
fn a_line_that_may_only_be_first_is_refused_after_any_text() {
    let fresh = TypedInto::default();
    assert_eq!(took(&fresh, &input(1), line()), None);

    // What the user, a client or the core itself typed before.
    for before in [
        InputSource::User,
        InputSource::Client,
        InputSource::OnBehalf,
    ] {
        let typed = TypedInto::default();
        assert_eq!(took(&typed, &input(2), Stamp::now(before)), None);
        assert!(typed.holds(PaneId(2)));
        let refused = took(&typed, &input(2), line());
        assert_eq!(code(refused), Some(ErrorCode::Invalid), "{before:?}");
        // Other input of the core passes as it always did.
        assert_eq!(
            took(&typed, &input(2), Stamp::now(InputSource::OnBehalf)),
            None
        );
    }
    // Pasted text and a dropped file count like typed text.
    let pasted = TypedInto::default();
    let paste = Request::Paste {
        pane: PaneId(3),
        text: "rm -rf ".to_owned(),
        confirmed: false,
    };
    assert_eq!(took(&pasted, &paste, Stamp::now(InputSource::User)), None);
    assert_eq!(
        code(took(&pasted, &input(3), line())),
        Some(ErrorCode::Invalid)
    );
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
    assert_eq!(took(&twice, &input(1), line()), None);
    assert_eq!(
        code(took(&twice, &input(1), line())),
        Some(ErrorCode::Invalid)
    );
    assert_eq!(
        code(took(&twice, &input(1), line())),
        Some(ErrorCode::Invalid)
    );

    // The command that installs tmux, or the path of an upload, typed by
    // the core just before the line: it is not refused in the line's
    // place, and the line does not follow it.
    let between = TypedInto::default();
    assert_eq!(
        took(&between, &input(2), Stamp::now(InputSource::OnBehalf)),
        None
    );
    assert_eq!(
        code(took(&between, &input(2), line())),
        Some(ErrorCode::Invalid)
    );
}

// Fails if `TypedInto::existed_before` notes nothing: a session that was
// there before its pane may hold half a line nobody of this run typed.
#[test]
fn a_pane_whose_session_was_there_before_it_takes_no_line() {
    let panes = TypedInto::default();
    panes.existed_before(PaneId(1), true);
    panes.existed_before(PaneId(2), false);

    assert_eq!(
        code(took(&panes, &input(1), line())),
        Some(ErrorCode::Invalid)
    );
    assert_eq!(took(&panes, &input(2), line()), None);
}

// Fails if `TypedInto::takes` drops the look at
// `first.must_be_isolated && !noted.isolated.contains(&pane)`: a session
// that resumes isolated would be started in a pane clients read, whoever
// asked for the line (finding R5-M2).
#[test]
fn a_line_of_a_session_that_resumes_isolated_goes_only_into_an_isolated_pane() {
    // Nobody told the core that the pane is isolated: refused, with the
    // words for that and not those for text.
    let plain = TypedInto::default();
    assert!(!plain.is_isolated(PaneId(1)));
    let refused = took(&plain, &input(1), isolated_line());
    assert!(
        matches!(&refused, Some(Response::Error { code: ErrorCode::Invalid, message }) if message == NOT_ISOLATED),
        "{refused:?}"
    );
    // The pane counts as having taken text from then on: no second try
    // starts anything in it.
    assert!(plain.holds(PaneId(1)));

    // Told so before the line is taken up: sent.
    let isolated = TypedInto::default();
    assert_eq!(
        took(&isolated, &isolate(2, true), Stamp::now(InputSource::User)),
        None
    );
    assert!(isolated.is_isolated(PaneId(2)) && !isolated.is_isolated(PaneId(3)));
    assert_eq!(took(&isolated, &input(2), isolated_line()), None);
    // `KeepIsolation` says the same.
    let kept = Request::KeepIsolation {
        pane: PaneId(3),
        isolated: true,
    };
    assert_eq!(took(&isolated, &kept, Stamp::now(InputSource::User)), None);
    assert_eq!(took(&isolated, &input(3), isolated_line()), None);
    // Another pane's isolation is not this pane's.
    assert_eq!(
        code(took(&isolated, &input(4), isolated_line())),
        Some(ErrorCode::Invalid)
    );

    // A session that resumes plainly is held to nothing of this.
    assert_eq!(took(&isolated, &input(5), line()), None);
}

// Fails if the isolation is looked at anywhere but where the line is taken
// up, in the order of the core's queue (a look when the request came in
// alone): an isolation lifted between the request and the line has been
// lifted (finding R5-M2).
#[test]
fn an_isolation_lifted_before_the_line_is_taken_up_keeps_the_line_out() {
    let panes = TypedInto::default();
    assert_eq!(
        took(&panes, &isolate(1, true), Stamp::now(InputSource::User)),
        None
    );
    // The request for the line came in here, and the pane was isolated.
    assert!(panes.is_isolated(PaneId(1)));
    // Then the user lifted it; then the core takes the line up.
    assert_eq!(
        took(&panes, &isolate(1, false), Stamp::now(InputSource::User)),
        None
    );
    assert_eq!(
        code(took(&panes, &input(1), isolated_line())),
        Some(ErrorCode::Invalid)
    );

    // A pane that is gone is forgotten, and a number given anew (it never
    // is) would not be isolated.
    assert_eq!(
        took(&panes, &isolate(2, true), Stamp::now(InputSource::User)),
        None
    );
    panes.forget(PaneId(2));
    assert!(!panes.is_isolated(PaneId(2)));
}

// Fails if `TypedInto::takes` notes text or an isolation for a number that
// names no pane (drop the arm with `!panes.contains_key(&pane)`): the sets
// would grow by whatever number a request names (finding R5-L7).
#[test]
fn nothing_is_noted_for_a_pane_that_is_not_there() {
    let panes = TypedInto::default();
    assert_eq!(
        took(&panes, &input(99), Stamp::now(InputSource::User)),
        None
    );
    assert_eq!(
        took(&panes, &isolate(99, true), Stamp::now(InputSource::User)),
        None
    );
    assert!(!panes.holds(PaneId(99)) && !panes.is_isolated(PaneId(99)));
    // Not even a line is judged there: whoever answers the request says
    // that the pane is not there.
    assert_eq!(took(&panes, &input(99), isolated_line()), None);
    assert!(!panes.holds(PaneId(99)));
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
    assert_eq!(took(&pane, &input(4), Stamp::now(InputSource::Reply)), None);
    assert_eq!(took(&pane, &report, Stamp::now(InputSource::Pointer)), None);
    assert!(!pane.holds(PaneId(4)));
    // Another pane's text is not this pane's, and a pane that is gone is
    // forgotten.
    assert_eq!(took(&pane, &input(5), Stamp::now(InputSource::User)), None);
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
        Request::AgentInFront { pane },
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
