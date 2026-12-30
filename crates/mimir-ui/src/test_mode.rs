//! The test mode of the program (`docs/SPEC.md`, "Testmodus"): the socket
//! on which a test drives it.
//!
//! This module, the answers of the window (`crate::test_interface`), what
//! the window tells a test of itself (`crate::workspace`, module `shown`),
//! the switches `--test-*` (`crate::startup`) and the server of the socket
//! (`mimir_core::control`) are compiled only with the feature `test-mode`.
//! No release program has them (findings T4, S1 and T7 of the audit of
//! 25 December 2026: they used to be in the program the user runs, and a
//! changed start line was enough to open them).
//!
//! What the test interface is, and what it leaves out: it does what the
//! window does. A request for the core goes to the core as the window's own
//! would, without a level, without a question and without the approval
//! rules of AI access. Two things hold all the same: an isolated pane is
//! not there for it, and every request is one line of the audit log (fixed
//! words and the number of the pane, nothing of the request itself). A
//! request whose line cannot be written is not carried out.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use gpui::{AsyncApp, WindowHandle};
use mimir_core::access::AccessSettings;
use mimir_core::audit::{AuditOutcome, AuditSink};
use mimir_core::control::{ControlError, ControlServer, Handler};
use mimir_core::test_mode::{self as lines, CORE_REQUEST, OPENED, WINDOW_REQUEST};
use mimir_core::Core;
use mimir_proto::control::Levels;
use mimir_proto::{
    ControlRequest, ControlResponse, ErrorCode, PaneId, Response, UiRequest, UiResponse,
};
use tokio::sync::{mpsc, oneshot};

use crate::access::Access;
use crate::test_gate::{self, Decision};
use crate::test_interface::answer;
use crate::workspace::Workspace;

/// The mark of the test interface: a text that is in every program built
/// with test mode and in no other. `ci/build-release.sh` looks for exactly
/// these bytes in the release program and refuses a build that has them;
/// `ci/check.sh` looks for them in the program it tested, so that a mark
/// that got lost is noticed too. `mimir --version` prints it.
///
/// It stands in no locale file and nowhere outside this feature: only that
/// makes the search of the release build mean something.
pub const MARK: &str = "mimir-test-interface-is-in-this-program";

/// Requests of the test interface waiting for the window.
const QUESTION_QUEUE: usize = 16;
/// How long the test interface waits for the window to answer.
const WINDOW_PATIENCE: Duration = Duration::from_secs(10);

/// A request of the test interface for the window, and where its answer
/// goes.
pub type Question = (UiRequest, oneshot::Sender<ControlResponse>);

/// Why the test socket was not opened.
#[derive(Debug, thiserror::Error)]
pub enum NotOpened {
    #[error("{0}")]
    Socket(#[from] ControlError),
    /// The run has an audit log, and the line that says "the test
    /// interface is open" could not be written into it.
    #[error("the audit log cannot be written; without its line the test interface stays shut")]
    Log,
}

/// The open test interface of a run.
pub struct Driven {
    /// The server of the socket, until the program ends it.
    pub server: ControlServer,
    /// What the socket asks of the window.
    pub questions: mpsc::Receiver<Question>,
}

/// Opens the test socket at `socket`. Must be called inside a tokio
/// runtime.
///
/// Where the run has an audit log (`access`), the opening is a line in it
/// first; without that line the socket does not open. A run without a log
/// (no place for one, or another Mimir holds the control socket) opens the
/// socket all the same and writes nothing: there is no log to write to, and
/// `docs/SPEC.md` says so.
pub fn open(socket: &Path, core: Core, access: Option<Arc<Access>>) -> Result<Driven, NotOpened> {
    if let Some(access) = &access {
        access
            .log
            .record(&lines::entry(OPENED, None, AuditOutcome::Allowed))
            .map_err(|_| NotOpened::Log)?;
    }
    let (questions, questions_receiver) = mpsc::channel(QUESTION_QUEUE);
    let server = ControlServer::bind(socket, control_handler(core, questions, access))?;
    Ok(Driven {
        server,
        questions: questions_receiver,
    })
}

/// A line of the audit log for one request. `false` where the run has a
/// log and the line could not be written. The number of an isolated pane
/// is left out, as everywhere.
async fn noted(
    access: Option<&Arc<Access>>,
    word: &'static str,
    pane: Option<u64>,
    outcome: AuditOutcome,
) -> bool {
    match access {
        Some(access) => {
            let log: Arc<dyn AuditSink> = access.log.clone();
            lines::note(log, word, pane, outcome).await
        }
        None => true,
    }
}

/// What the log says of a request once it is answered, where the answer
/// is an error: a second line beside `allowed`, so that the log says what
/// really came of it (finding NT-L7 of the review of this branch). An
/// answer without an error gets no second line: `allowed` alone means it
/// was carried out. A line that cannot be written changes nothing any
/// more; the request is done.
async fn note_failure(
    access: Option<&Arc<Access>>,
    word: &'static str,
    pane: Option<u64>,
    response: &ControlResponse,
) {
    if let ControlResponse::Core(Response::Error { code, .. }) = response {
        let _ = noted(access, word, pane, lines::failed(*code)).await;
    }
}

/// Takes the isolated panes out of an answer of the core that names panes:
/// that they are there, what their agents do and were last asked, where their
/// shells work, how loaded their hosts are. For whoever comes in through this
/// socket they are not there (`docs/SPEC.md`, "Testmodus").
pub fn without_isolated(response: &mut Response, isolated: impl Fn(PaneId) -> bool) {
    match response {
        Response::Panes { panes } => panes.retain(|pane| !isolated(*pane)),
        // The last rule and the mode of an agent are told here (finding M9 of
        // the review of 25 December 2026, with the line above).
        Response::Checks { panes, .. } => panes.retain(|checks| !isolated(checks.pane)),
        Response::Agents { agents } => agents.retain(|agent| !isolated(agent.pane)),
        Response::PaneForegrounds { foregrounds } => {
            foregrounds.retain(|front| !isolated(front.pane));
        }
        Response::PaneLoads { loads } => loads.retain(|load| !isolated(load.pane)),
        Response::PaneBranches { branches } => branches.retain(|branch| !isolated(branch.pane)),
        Response::SessionDirectories { directories } => {
            directories.retain(|place| !isolated(place.pane));
        }
        Response::PaneRuntimes { panes, .. } => panes.retain(|one| !isolated(one.pane)),
        _ => {}
    }
}

/// Answers the requests of the test interface: those for the core by the
/// core, those for the window by handing them to the interface thread.
fn control_handler(
    core: Core,
    questions: mpsc::Sender<Question>,
    access: Option<Arc<Access>>,
) -> Handler {
    Arc::new(move |request| {
        let core = core.clone();
        let questions = questions.clone();
        let access = access.clone();
        Box::pin(async move {
            // Isolation holds in test mode too: a pane the user isolated is
            // not there for whoever comes in through this socket, in the
            // words used for a pane that does not exist.
            let touched = match &request {
                ControlRequest::Core(request) => request.pane(),
                ControlRequest::Ui(UiRequest::PaneGeometry { pane }) => Some(*pane),
                ControlRequest::Ui(UiRequest::ShowRecord {
                    pane: Some(pane), ..
                }) => Some(*pane),
                ControlRequest::Ui(_) => None,
            };
            let isolated = touched.is_some_and(|pane| {
                access
                    .as_ref()
                    .is_some_and(|access| access.gate.is_isolated(pane.0))
            });
            // Every request is in the log with what came of it. One for an
            // isolated pane is refused before anything is done, and the
            // log says exactly that; any other is let in with the line
            // `allowed`, written first, and an error it then ends in is a
            // second line.
            let word = match &request {
                ControlRequest::Core(_) => CORE_REQUEST,
                ControlRequest::Ui(_) => WINDOW_REQUEST,
            };
            let named = touched.filter(|_| !isolated).map(|pane| pane.0);
            let outcome = if isolated {
                lines::ISOLATED
            } else {
                AuditOutcome::Allowed
            };
            if !noted(access.as_ref(), word, named, outcome).await {
                return ControlResponse::Core(Response::Error {
                    code: ErrorCode::LogNotWritten,
                    message: "the audit log cannot be written: the test interface does nothing \
                              without its line"
                        .to_owned(),
                });
            }
            // One place decides for every request, those that would reach an
            // isolated pane by another way than its number included
            // (`crate::test_gate`). Asked after the line: the log may have
            // kept this waiting, and the user may have isolated the pane
            // meanwhile (finding M9).
            let no_pane = |pane: PaneId| {
                ControlResponse::Core(Response::Error {
                    code: ErrorCode::UnknownPane,
                    message: format!("there is no pane {pane}"),
                })
            };
            if let (true, Some(pane)) = (isolated, touched) {
                return no_pane(pane);
            }
            let kept_away = |pane: PaneId| {
                access
                    .as_ref()
                    .is_some_and(|access| access.gate.is_isolated(pane.0))
            };
            let ever = access
                .as_ref()
                .is_some_and(|access| access.isolation_seen.ever());
            let request = match test_gate::decide(request, kept_away, ever) {
                Decision::Pass(request) => *request,
                Decision::NoPane(pane) => return no_pane(pane),
                Decision::Refused(why) => {
                    let refused = ControlResponse::Core(Response::Error {
                        code: ErrorCode::Invalid,
                        message: why.to_owned(),
                    });
                    note_failure(access.as_ref(), word, named, &refused).await;
                    return refused;
                }
            };
            let request = match request {
                ControlRequest::Core(request) => {
                    // The earlier sessions of an agent are not this
                    // socket's to list or to resume: the core refuses them
                    // as it refuses a client.
                    let mut response = if crate::test_interface::asked_as_a_client(&request) {
                        core.send_for_client(request).await
                    } else {
                        core.request(request).await
                    };
                    if let Some(access) = &access {
                        without_isolated(&mut response, |pane| access.gate.is_isolated(pane.0));
                    }
                    let response = ControlResponse::Core(response);
                    note_failure(access.as_ref(), word, named, &response).await;
                    return response;
                }
                // What the user does with the switches of the page about
                // AI: the gate is told, and a client that is connected when
                // access goes off is disconnected at once.
                ControlRequest::Ui(UiRequest::SetAiAccess {
                    enabled,
                    read,
                    navigate,
                    write,
                    run,
                }) => {
                    // Without access there is no log either: nothing to
                    // note of this failure.
                    let Some(access) = access else {
                        return ControlResponse::Core(Response::Error {
                            code: ErrorCode::Unavailable,
                            message: "AI clients cannot connect in this run".to_owned(),
                        });
                    };
                    access.gate.set_settings_unticketed(AccessSettings {
                        enabled,
                        levels: Levels {
                            read,
                            navigate,
                            write,
                            run,
                        },
                    });
                    if !enabled {
                        access.disconnect_all();
                    }
                    return ControlResponse::Core(Response::Done);
                }
                ControlRequest::Ui(request) => request,
            };
            let (reply, answer) = oneshot::channel();
            let asked = questions.send((request, reply)).await.is_ok();
            let response = match tokio::time::timeout(WINDOW_PATIENCE, answer).await {
                Ok(Ok(mut response)) if asked => {
                    // The window leaves isolated panes out already; the
                    // gate has the last word, as for the core's answers.
                    if let (
                        ControlResponse::Ui(UiResponse::PanesShown {
                            panes, hooks_offer, ..
                        }),
                        Some(access),
                    ) = (&mut response, &access)
                    {
                        panes.retain(|shown| !access.gate.is_isolated(shown.pane.0));
                        if hooks_offer.is_some_and(|pane| access.gate.is_isolated(pane.0)) {
                            *hooks_offer = None;
                        }
                    }
                    response
                }
                _ => ControlResponse::Core(Response::Error {
                    code: ErrorCode::Busy,
                    message: "the window did not answer".to_owned(),
                }),
            };
            note_failure(access.as_ref(), word, named, &response).await;
            response
        })
    })
}

/// Hands the questions of the test interface to the window, until either
/// is gone.
pub fn answer_questions(
    cx: &mut AsyncApp,
    window: WindowHandle<Workspace>,
    mut questions: mpsc::Receiver<Question>,
) {
    cx.spawn(async move |cx: &mut AsyncApp| {
        while let Some((request, reply)) = questions.recv().await {
            let response = cx.update(|cx| {
                window.update(cx, |workspace, window, cx| {
                    answer(&request, workspace, window, cx)
                })
            });
            let _ = reply.send(response.unwrap_or_else(|_| {
                ControlResponse::Core(Response::Error {
                    code: ErrorCode::Stopped,
                    message: "the window is gone".to_owned(),
                })
            }));
        }
    })
    .detach();
}
