//! What the test interface may ask while panes are isolated: the one place
//! that decides it (`docs/SPEC.md`, "Isolation: was über ein Terminal hinaus
//! gilt", finding I5 of the audit of the isolation).
//!
//! Isolation holds in test mode. Until now the handler of the test socket
//! refused the requests that name an isolated pane and passed every other
//! one: the record of all panes, the page of the record with its "copy"
//! and the clipboard behind it, a session whose isolated pane was
//! detached. Here every request is decided, core and window alike:
//!
//! - **Every kind of request has its place.** The requests of the core are
//!   put into kinds by the protocol itself (`mimir_proto::reach`), those of
//!   the window are matched here one by one; neither has an arm for "the
//!   rest", so a request that is added does not build until it is decided.
//! - A request that names an isolated pane is answered like one for a pane
//!   that does not exist ([`Decision::NoPane`]).
//! - The record is read through this socket for one pane, and as a client
//!   reads it: what was closed by an isolation stays closed. For a host or
//!   for all it is refused.
//! - Once a pane was isolated in this run, what could reach it by another
//!   way is refused: the record of many, the page of the record for more
//!   than one pane and every press on it, the clipboard, what the agent
//!   panel shows, and everything that lists, opens or ends sessions.

use mimir_proto::reach::Reach;
use mimir_proto::{ControlRequest, PaneId, RecordScope, Request, UiRequest};

/// Why a request is refused; the same words for whoever asks.
pub const RECORD_OF_ONE_PANE: &str =
    "through the test interface the record is read for one pane, as a client reads it";
pub const FOR_THE_WINDOW_ALONE: &str =
    "what Mimir knows of its isolated panes is for Mimir alone, not for the test interface";
pub const AFTER_AN_ISOLATION: &str =
    "a pane was isolated in this run: the test interface does not do this any more";

/// What becomes of a request of the test interface.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Decision {
    /// It goes on, as it came or as it was narrowed here.
    Pass(Box<ControlRequest>),
    /// It names an isolated pane: answered as for a pane that is not
    /// there.
    NoPane(PaneId),
    /// It is refused, with these words.
    Refused(&'static str),
}

/// Decides a request. `is_isolated` says whether a pane is kept from
/// clients right now, `ever` whether a pane was isolated in this run.
pub fn decide(
    request: ControlRequest,
    is_isolated: impl Fn(PaneId) -> bool,
    ever: bool,
) -> Decision {
    match request {
        ControlRequest::Core(request) => for_the_core(request, is_isolated, ever),
        ControlRequest::Ui(request) => for_the_window(request, is_isolated, ever),
    }
}

fn for_the_core(request: Request, is_isolated: impl Fn(PaneId) -> bool, ever: bool) -> Decision {
    let pass = |request| Decision::Pass(Box::new(ControlRequest::Core(request)));
    let deletes = matches!(request, Request::DeleteRecord { .. });
    match request.reach() {
        Reach::Pane(pane) if is_isolated(pane) => Decision::NoPane(pane),
        Reach::Pane(_) => pass(as_a_client_reads(request)),
        // Deleting reads nothing; it is refused once the record of an
        // isolated pane may be among what goes.
        Reach::RecordOfMany if deletes && !ever => pass(request),
        Reach::RecordOfMany if deletes => Decision::Refused(AFTER_AN_ISOLATION),
        Reach::RecordOfMany => Decision::Refused(RECORD_OF_ONE_PANE),
        Reach::WindowOnly => Decision::Refused(FOR_THE_WINDOW_ALONE),
        Reach::Sessions if ever => Decision::Refused(AFTER_AN_ISOLATION),
        Reach::Sessions | Reach::Other => pass(request),
    }
}

/// The record of one pane, read as a client reads it: nothing of a time
/// the pane was isolated, nor of before it. Any other request as it is.
fn as_a_client_reads(request: Request) -> Request {
    match request {
        Request::ReadRecord {
            scope: scope @ RecordScope::Pane { .. },
            most,
            ..
        } => Request::ReadRecord {
            scope,
            most,
            for_client: true,
        },
        other => other,
    }
}

fn for_the_window(
    request: UiRequest,
    is_isolated: impl Fn(PaneId) -> bool,
    ever: bool,
) -> Decision {
    // No arm for "the rest": a request that is added is decided here.
    let named = match &request {
        UiRequest::PaneGeometry { pane }
        | UiRequest::OpenKeyPicker { pane }
        | UiRequest::ShowRecord {
            pane: Some(pane), ..
        } => Some(*pane),
        // What can show or carry something of more than one pane: the
        // record of a host or of all, a press on its page ("copy",
        // "delete"), the clipboard, the agent of the pane with the
        // keyboard.
        UiRequest::ShowRecord { pane: None, .. }
        | UiRequest::PressOnRecordPage { .. }
        | UiRequest::ReadClipboard { .. }
        | UiRequest::AgentsShown {} => {
            if ever {
                return Decision::Refused(AFTER_AN_ISOLATION);
            }
            None
        }
        // These leave isolated panes out themselves, or name none.
        UiRequest::SetAiAccess { .. }
        | UiRequest::WindowInfo {}
        | UiRequest::ResizeWindow { .. }
        | UiRequest::PanesShown {}
        | UiRequest::ShowPage { .. }
        | UiRequest::OpenProfilePane { .. }
        | UiRequest::AnswerHooksOffer { .. }
        | UiRequest::SidebarRows {}
        | UiRequest::RecordShown {}
        | UiRequest::EditProfile { .. } => None,
    };
    match named {
        Some(pane) if is_isolated(pane) => Decision::NoPane(pane),
        _ => Decision::Pass(Box::new(ControlRequest::Ui(request))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ISOLATED: PaneId = PaneId(4);

    fn core(request: Request, ever: bool) -> Decision {
        decide(ControlRequest::Core(request), |pane| pane == ISOLATED, ever)
    }

    fn window(request: UiRequest, ever: bool) -> Decision {
        decide(ControlRequest::Ui(request), |pane| pane == ISOLATED, ever)
    }

    fn passes(decision: &Decision) -> bool {
        matches!(decision, Decision::Pass(_))
    }

    fn record(scope: RecordScope) -> Request {
        Request::ReadRecord {
            scope,
            most: 100,
            for_client: false,
        }
    }

    fn open_in(session: Option<&str>) -> Request {
        Request::OpenPane {
            command: None,
            directory: None,
            session: session.map(str::to_owned),
            columns: 80,
            rows: 24,
        }
    }

    /// The requests the audit named, one by one. Fails if the handler of
    /// the test socket goes by `Request::pane` alone again.
    #[test]
    fn the_record_of_many_is_never_read_and_one_pane_is_read_as_a_client_reads_it() {
        for ever in [false, true] {
            for scope in [RecordScope::All {}, RecordScope::Host { profile: None }] {
                let decision = core(record(scope), ever);
                assert_eq!(decision, Decision::Refused(RECORD_OF_ONE_PANE));
            }
            let own = core(record(RecordScope::Pane { pane: ISOLATED }), ever);
            assert_eq!(own, Decision::NoPane(ISOLATED));
            // A pane that is open now may have been isolated before: its
            // record is read as a client reads it.
            let other = core(record(RecordScope::Pane { pane: PaneId(1) }), ever);
            let narrowed = ControlRequest::Core(Request::ReadRecord {
                scope: RecordScope::Pane { pane: PaneId(1) },
                most: 100,
                for_client: true,
            });
            assert_eq!(other, Decision::Pass(Box::new(narrowed)));
        }
    }

    #[test]
    fn a_request_that_names_an_isolated_pane_finds_no_pane() {
        let read = Request::ReadPane {
            pane: ISOLATED,
            scope: mimir_proto::ReadScope::All,
            lines: None,
            since: None,
        };
        let shown = UiRequest::ShowRecord {
            pane: Some(ISOLATED),
            profile: None,
        };
        let decided = [
            core(read, true),
            core(Request::DetachPane { pane: ISOLATED }, true),
            window(UiRequest::PaneGeometry { pane: ISOLATED }, true),
            window(UiRequest::OpenKeyPicker { pane: ISOLATED }, true),
            window(shown, true),
        ];
        for decision in decided {
            assert_eq!(decision, Decision::NoPane(ISOLATED));
        }
        let other = window(UiRequest::PaneGeometry { pane: PaneId(1) }, true);
        assert!(passes(&other));
    }

    /// Fails if one of the ways around a pane's number is passed once a
    /// pane was isolated: the page of the record with its copy, the
    /// clipboard, a session by its name.
    #[test]
    fn once_a_pane_was_isolated_the_ways_around_its_number_are_closed() {
        let around = |ever: bool| {
            let all = UiRequest::ShowRecord {
                pane: None,
                profile: None,
            };
            let copy = UiRequest::PressOnRecordPage {
                control: "copy".to_owned(),
            };
            let delete = Request::DeleteRecord {
                scope: RecordScope::All {},
            };
            vec![
                window(all, ever),
                window(copy, ever),
                window(UiRequest::ReadClipboard { primary: false }, ever),
                window(UiRequest::AgentsShown {}, ever),
                core(open_in(Some("pane-4")), ever),
                core(Request::ListSessionsWithoutPane {}, ever),
                core(Request::DescribeSessionsWithoutPane {}, ever),
                core(Request::ListSessions {}, ever),
                core(delete, ever),
            ]
        };
        for decision in around(true) {
            assert_eq!(decision, Decision::Refused(AFTER_AN_ISOLATION));
        }
        // In a run without an isolation they are what they always were.
        for decision in around(false) {
            assert!(passes(&decision), "{decision:?}");
        }
        // Which panes ran isolated is never told through this socket.
        for ever in [false, true] {
            let told = core(Request::IsolatedPanes {}, ever);
            assert_eq!(told, Decision::Refused(FOR_THE_WINDOW_ALONE));
            let asked = core(Request::FromIsolatedPane { pid: 1 }, ever);
            assert_eq!(asked, Decision::Refused(FOR_THE_WINDOW_ALONE));
        }
        // A pane without a session, and what names nothing, stays.
        assert!(passes(&core(open_in(None), true)));
        assert!(passes(&window(UiRequest::PanesShown {}, true)));
        assert!(passes(&core(Request::ListPanes {}, true)));
    }
}
