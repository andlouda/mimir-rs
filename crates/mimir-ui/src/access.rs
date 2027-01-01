//! The program's side of AI access.
//!
//! The gate in the core decides about every call of an AI client. What it
//! needs from the program it asks of an `Executor`; this one hands every
//! question to the window, which knows the panes and is where the user
//! answers. The window may be busy or gone: then the answer is a refusal,
//! and for a question to the user it is "no". Nothing here ever turns
//! silence into a yes.

use std::os::unix::fs::{DirBuilderExt, FileTypeExt};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::Duration;

use mimir_core::access::{
    use_gate_for_hooks, Carried, Clicked, Confirmation, Executor, Gate, Offer, Refusal, Reply,
    Shown, Unconfirmed, UserChange, Verdict, Void,
};
use mimir_core::access_server::{AccessServer, Connected, Limits};
use mimir_core::audit::AuditLog;
use mimir_core::audit::ReadOutcome;
use mimir_core::between_programs::BetweenPrograms;
use mimir_core::limits::MachineItem;
use mimir_core::security_log::SecurityLogState;
use mimir_core::talk_permit::TalkPermit;
use mimir_proto::control::{Change, Level, Levels, PaneInfo, RefusalCode, Tool};
use mimir_proto::{InFront, PaneId, PaneRuntime, Request, Response};
use rust_i18n::t;
use tokio::sync::{mpsc, oneshot};

use crate::ai_page::{AiState, ClientRow, LogOutcome, LogRow};
use crate::audit_page::AuditState;
use crate::workspace::Ask;

/// How long the window gets to name its panes or to carry out a tool.
pub const WINDOW_PATIENCE: Duration = Duration::from_secs(30);
/// What a client is told where no core can hand its text to an agent. For a
/// client of the control interface: English, as their siblings in the gate.
const NO_CORE_TO_TALK: &str =
    "Mimir could not hand this to the agent in the pane, so it sent nothing.";

/// The executor of the gate: everything goes to the window.
pub struct WindowExecutor {
    asks: mpsc::Sender<Ask>,
    patience: Duration,
    /// The name of the next question to the user.
    next_question: AtomicU64,
    /// Asked for what only the system of a pane's host says; the window has
    /// no part in it. Without it nothing of that is known.
    core: Option<mimir_core::Core>,
}

impl WindowExecutor {
    /// `asks` is read by the window; `patience` is how long it gets for
    /// what is no question to the user (the gate bounds those itself).
    pub fn new(asks: mpsc::Sender<Ask>, patience: Duration) -> Self {
        Self {
            asks,
            patience,
            next_question: AtomicU64::new(1),
            core: None,
        }
    }

    /// The same with the core behind it.
    fn with_core(self, core: Option<mimir_core::Core>) -> Self {
        Self { core, ..self }
    }

    /// Sends an ask and waits for the window's answer.
    async fn ask<T>(&self, ask: Ask, answer: oneshot::Receiver<T>) -> Result<T, Refusal> {
        let silent = || Refusal {
            code: RefusalCode::Busy,
            message: "Mimir's window did not answer.".to_owned(),
        };
        let exchange = async {
            self.asks.send(ask).await.map_err(|_| silent())?;
            answer.await.map_err(|_| silent())
        };
        tokio::time::timeout(self.patience, exchange)
            .await
            .unwrap_or_else(|_| Err(silent()))
    }
}

/// Takes a question back when the gate stops waiting for its answer.
struct Asked<'a> {
    asks: &'a mpsc::Sender<Ask>,
    id: u64,
    answered: bool,
}

impl Drop for Asked<'_> {
    fn drop(&mut self) {
        if !self.answered {
            // The window may be gone or full; then there is no question
            // left to take back, or it dies with its sender.
            let _ = self.asks.try_send(Ask::Withdraw { id: self.id });
        }
    }
}

impl Executor for WindowExecutor {
    fn panes(&self) -> Reply<'_, Result<Vec<PaneInfo>, Refusal>> {
        Box::pin(async move {
            let (reply, answer) = oneshot::channel();
            self.ask(Ask::Panes(reply), answer).await
        })
    }

    fn carry_out(&self, tool: Tool) -> Reply<'_, Result<Carried, Refusal>> {
        Box::pin(async move {
            let (reply, answer) = oneshot::channel();
            self.ask(Ask::CarryOut(tool, reply), answer).await?
        })
    }

    fn no_more_than_once(&self, why: Void) -> Reply<'_, ()> {
        Box::pin(async move {
            // A window that is gone has nobody to tell.
            let _ = self.asks.send(Ask::NoMoreThanOnce(why)).await;
        })
    }

    fn open_in(&self, tool: Tool, directory: String) -> Reply<'_, Result<Carried, Refusal>> {
        Box::pin(async move {
            let (reply, answer) = oneshot::channel();
            let ask = Ask::OpenIn {
                tool,
                directory,
                reply,
            };
            self.ask(ask, answer).await?
        })
    }

    fn confirm_offer(&self, question: Confirmation, offer: Offer) -> Reply<'_, Verdict> {
        self.ask_user(question, offer, Shown::default())
    }

    /// The window says through `shown` when the question stands before the
    /// user: at the front of its bar while it is the active window.
    fn ask_user(&self, question: Confirmation, offer: Offer, shown: Shown) -> Reply<'_, Verdict> {
        Box::pin(async move {
            let id = self.next_question.fetch_add(1, Ordering::Relaxed);
            let (answer, verdict) = oneshot::channel();
            let ask = Ask::ConfirmOffer {
                id,
                question,
                offer,
                answer,
                shown,
            };
            if self.asks.send(ask).await.is_err() {
                return Verdict::Refuse;
            }
            let mut asked = Asked {
                asks: &self.asks,
                id,
                answered: false,
            };
            // The gate bounds this wait. Whatever is not an answer of the
            // user, also a window that went away, is no.
            let verdict = verdict.await;
            asked.answered = verdict.is_ok();
            verdict.unwrap_or(Verdict::Refuse)
        })
    }

    fn remotes(&self, panes: Vec<u64>) -> Reply<'_, Vec<(u64, String)>> {
        Box::pin(async move {
            let (reply, answer) = oneshot::channel();
            self.ask(
                Ask::Remotes {
                    panes,
                    answer: reply,
                },
                answer,
            )
            .await
            .unwrap_or_default()
        })
    }

    fn shell_waits(&self, pane: u64) -> Reply<'_, Option<bool>> {
        Box::pin(async move {
            let (reply, answer) = oneshot::channel();
            self.ask(
                Ask::ShellWaits {
                    pane,
                    answer: reply,
                },
                answer,
            )
            .await
            .ok()
            .flatten()
        })
    }

    fn agent_in_front(&self, pane: u64) -> Reply<'_, InFront> {
        Box::pin(async move {
            let Some(core) = self.core.as_ref() else {
                return InFront::Unknown;
            };
            let asked = Request::AgentInFront { pane: PaneId(pane) };
            match core.request(asked).await {
                Response::AgentInFront { front } => front,
                _ => InFront::Unknown,
            }
        })
    }

    /// Asked of the core itself, as the proof is: between the proof the
    /// core makes and the bytes it writes lies no window and no queue of
    /// the window's (finding M1 of the review of `w-auto6`). The core holds
    /// the call to `permit` until its last byte. The answer says how much went
    /// in, never what; and the window is told that something did, for the
    /// user to see as for every other way in.
    fn talk_to(
        &self,
        pane: u64,
        text: Option<String>,
        enter: bool,
        permit: TalkPermit,
    ) -> Reply<'_, Result<Carried, Refusal>> {
        Box::pin(async move {
            let Some(core) = self.core.as_ref() else {
                return Err(Refusal {
                    code: RefusalCode::Busy,
                    message: NO_CORE_TO_TALK.to_owned(),
                });
            };
            let change = match &text {
                Some(text) => Change::TextWritten {
                    pane,
                    bytes: u64::try_from(text.len() + usize::from(enter)).unwrap_or(u64::MAX),
                    enter,
                },
                None => Change::Entered { pane },
            };
            let wrote = text.is_some();
            match core.talk_to(PaneId(pane), text, enter, permit).await {
                Response::Done => {
                    // A window that is gone has nobody to tell.
                    let _ = self.asks.send(Ask::Talked { pane, wrote }).await;
                    Ok(Carried::Changed(change))
                }
                // Fixed words of the core: nothing of the text or the pane.
                Response::Error { code, message } => Err(Refusal {
                    code: match code {
                        mimir_proto::ErrorCode::UnknownPane => RefusalCode::UnknownPane,
                        mimir_proto::ErrorCode::Busy => RefusalCode::Busy,
                        _ => RefusalCode::Invalid,
                    },
                    message,
                }),
                _ => Err(Refusal {
                    code: RefusalCode::Invalid,
                    message: NO_CORE_TO_TALK.to_owned(),
                }),
            }
        })
    }

    fn shell_place(&self, pane: u64) -> Reply<'_, Option<(String, Vec<String>)>> {
        Box::pin(async move {
            let asked = Request::ShellPlace { pane: PaneId(pane) };
            match self.core.as_ref()?.request(asked).await {
                Response::ShellPlace {
                    directory: Some(directory),
                    homes,
                } => Some((directory, homes)),
                _ => None,
            }
        })
    }

    fn boxed_panes(&self) -> Reply<'_, Vec<u64>> {
        Box::pin(async move {
            let Some(core) = self.core.as_ref() else {
                return Vec::new();
            };
            let Response::PaneRuntimes { panes, .. } = core.request(Request::PaneRuntimes {}).await
            else {
                return Vec::new();
            };
            panes
                .into_iter()
                .filter(|one| one.runtime == PaneRuntime::Box)
                .map(|one| one.pane.0)
                .collect()
        })
    }

    fn pane_of_process(&self, number: u32) -> Reply<'_, Option<u64>> {
        Box::pin(async move {
            let asked = Request::PaneOfProcess { pid: number };
            match self.core.as_ref()?.request(asked).await {
                Response::PaneOfProcess { pane } => pane.map(|pane| pane.0),
                _ => None,
            }
        })
    }

    fn held_calls(&self) -> Reply<'_, Vec<mimir_proto::HeldCall>> {
        Box::pin(async move {
            let Some(core) = self.core.as_ref() else {
                return Vec::new();
            };
            match core.request(Request::HeldCalls {}).await {
                Response::HeldCalls { calls } => calls,
                _ => Vec::new(),
            }
        })
    }

    fn answer_held(
        &self,
        question: u64,
        pane: u64,
        yes: bool,
        client_pane: Option<u64>,
    ) -> Reply<'_, mimir_proto::HeldOutcome> {
        Box::pin(async move {
            // An AI client answers here, and never the user: the user's own
            // answer goes from the bar of the window (`workspace::held_calls`).
            let asked = Request::AnswerHeld {
                question,
                yes,
                by_client: true,
                named_pane: Some(PaneId(pane)),
                client_pane: client_pane.map(PaneId),
            };
            let Some(core) = self.core.as_ref() else {
                return mimir_proto::HeldOutcome::Gone;
            };
            match core.request(asked).await {
                Response::HeldAnswered { outcome } => outcome,
                _ => mimir_proto::HeldOutcome::Gone,
            }
        })
    }

    fn admit_enter(
        &self,
        pane: u64,
        client_pane: Option<u64>,
        bind: bool,
    ) -> Reply<'_, mimir_proto::HeldOutcome> {
        Box::pin(async move {
            let asked = Request::AdmitEnter {
                pane: PaneId(pane),
                client_pane: client_pane.map(PaneId),
                bind,
            };
            let Some(core) = self.core.as_ref() else {
                return mimir_proto::HeldOutcome::Gone;
            };
            // Anything but the core's own "it goes" lets nothing through.
            match core.request(asked).await {
                Response::HeldAnswered { outcome } => outcome,
                _ => mimir_proto::HeldOutcome::Gone,
            }
        })
    }

    fn cursor_line(&self, pane: u64) -> Reply<'_, Option<String>> {
        Box::pin(async move {
            let (reply, answer) = oneshot::channel();
            self.ask(
                Ask::CursorLine {
                    pane,
                    answer: reply,
                },
                answer,
            )
            .await
            .ok()
            .flatten()
        })
    }

    fn bracketed_paste(&self, pane: u64) -> Reply<'_, Option<bool>> {
        Box::pin(async move {
            let (reply, answer) = oneshot::channel();
            self.ask(
                Ask::BracketedPaste {
                    pane,
                    answer: reply,
                },
                answer,
            )
            .await
            .ok()
            .flatten()
        })
    }

    fn alternate_screen(&self, pane: u64) -> Reply<'_, Option<bool>> {
        Box::pin(async move {
            let (reply, answer) = oneshot::channel();
            self.ask(
                Ask::AlternateScreen {
                    pane,
                    answer: reply,
                },
                answer,
            )
            .await
            .ok()
            .flatten()
        })
    }

    fn write_as_paste(&self, pane: u64, text: String) -> Reply<'_, Result<Carried, Refusal>> {
        Box::pin(async move {
            let (reply, answer) = oneshot::channel();
            self.ask(Ask::WriteAsPaste { pane, text, reply }, answer)
                .await?
        })
    }

    fn forward_of_a_client(&self, profile: String, local_port: u16) -> Reply<'_, bool> {
        Box::pin(async move {
            let (reply, answer) = oneshot::channel();
            self.ask(
                Ask::ForwardOfAClient {
                    profile,
                    local_port,
                    answer: reply,
                },
                answer,
            )
            .await
            .unwrap_or(false)
        })
    }

    fn confirm(&self, question: Confirmation) -> Reply<'_, bool> {
        Box::pin(async move {
            let id = self.next_question.fetch_add(1, Ordering::Relaxed);
            let (answer, verdict) = oneshot::channel();
            let ask = Ask::Confirm {
                id,
                question,
                answer,
                shown: Shown::default(),
            };
            if self.asks.send(ask).await.is_err() {
                return false;
            }
            let mut asked = Asked {
                asks: &self.asks,
                id,
                answered: false,
            };
            // The gate bounds this wait. Whatever is not the user's yes,
            // also a window that went away, is no.
            let verdict = verdict.await;
            asked.answered = verdict.is_ok();
            verdict.unwrap_or(false)
        })
    }
}

/// Makes the place of the control socket free if what is there is a
/// socket nobody listens on, left behind by a run that ended badly. A
/// socket in use belongs to another Mimir and stays; what is no socket is
/// never removed.
///
/// The error is said in Mimir's words, in the language of the interface
/// ([`socket_problem_text`]); the page "AI" shows it as the reason.
pub fn claim_socket(path: &Path) -> Result<(), String> {
    claim_socket_problem(path).map_err(|problem| socket_problem_text(&problem, None))
}

/// Why the place of the control socket cannot be taken.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SocketProblem {
    /// Another Mimir listens there.
    InUse(PathBuf),
    /// Something that is no socket is there.
    InTheWay(PathBuf),
    /// The system said no; its words, as data.
    Io { path: PathBuf, reason: String },
}

/// [`claim_socket`], with the problem as it is rather than in words.
pub fn claim_socket_problem(path: &Path) -> Result<(), SocketProblem> {
    let io = |error: std::io::Error| SocketProblem::Io {
        path: path.to_owned(),
        reason: error.to_string(),
    };
    let found = match std::fs::symlink_metadata(path) {
        Ok(found) => found,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(io(error)),
    };
    if !found.file_type().is_socket() {
        return Err(SocketProblem::InTheWay(path.to_owned()));
    }
    match UnixStream::connect(path) {
        Ok(_) => Err(SocketProblem::InUse(path.to_owned())),
        Err(error) if error.kind() == std::io::ErrorKind::ConnectionRefused => {
            std::fs::remove_file(path).map_err(io)
        }
        Err(error) => Err(io(error)),
    }
}

/// A problem with the control socket in Mimir's own words: in the language
/// of the interface, or with `Some(locale)` in that one (for tests). The
/// path and the system's words stay as they are: they are data.
pub fn socket_problem_text(problem: &SocketProblem, locale: Option<&str>) -> String {
    let (key, path, reason) = match problem {
        SocketProblem::InUse(path) => ("ai.unavailable_in_use", path, ""),
        SocketProblem::InTheWay(path) => ("ai.unavailable_in_the_way", path, ""),
        SocketProblem::Io { path, reason } => ("ai.unavailable_io", path, reason.as_str()),
    };
    let path = path.display().to_string();
    localized(key, locale, &path, reason)
}

/// Why the access could not start, past the socket, in Mimir's words.
fn start_failed(reason: impl std::fmt::Display) -> String {
    localized("ai.unavailable_start", None, "", &reason.to_string())
}

fn localized(key: &str, locale: Option<&str>, path: &str, reason: &str) -> String {
    match locale {
        Some(locale) => t!(key, locale = locale, path = path, reason = reason).into_owned(),
        None => t!(key, path = path, reason = reason).into_owned(),
    }
}

/// AI access as the program runs it: the gate, its log and the socket its
/// clients connect to. Access is off until the user switches it on.
pub struct Access {
    pub gate: Arc<Gate>,
    pub log: Arc<AuditLog>,
    /// The server, until the program ends it.
    server: Mutex<Option<AccessServer>>,
    pub socket: PathBuf,
    /// Counts the isolations of this run, as the window hears them
    /// (`mimir_core::peer_lineage`): the server looks at its clients again
    /// when it changes, and the test interface is narrowed once it is not
    /// zero (`crate::test_gate`).
    pub isolation_seen: Arc<mimir_core::peer_lineage::IsolationSeen>,
}

impl Access {
    /// Starts the gate, opens its log in `log_directory` and listens on
    /// `socket`. Must be called inside a tokio runtime. `asks` is read by
    /// the window.
    ///
    /// An error says why AI clients cannot connect in this run; the
    /// program goes on without them.
    pub fn start(
        asks: mpsc::Sender<Ask>,
        log_directory: &Path,
        socket: &Path,
    ) -> Result<Self, String> {
        Self::start_inner(asks, log_directory, socket, None)
    }

    /// [`Access::start`] as the program calls it: with the core, which is
    /// asked for every client whether its process runs inside an isolated
    /// pane (`mimir_core::peer_lineage`; `docs/SPEC.md`, "Isolation: was über ein
    /// Terminal hinaus gilt", T10). `start` itself looks at no peer: it is
    /// for tests, which have no panes.
    pub fn start_with_core(
        asks: mpsc::Sender<Ask>,
        log_directory: &Path,
        socket: &Path,
        core: mimir_core::Core,
    ) -> Result<Self, String> {
        Self::start_inner(asks, log_directory, socket, Some(core))
    }

    fn start_inner(
        asks: mpsc::Sender<Ask>,
        log_directory: &Path,
        socket: &Path,
        core: Option<mimir_core::Core>,
    ) -> Result<Self, String> {
        // The socket lives in a directory of the user's alone.
        if let Some(directory) = socket.parent() {
            std::fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(directory)
                .map_err(|error| {
                    socket_problem_text(
                        &SocketProblem::Io {
                            path: directory.to_owned(),
                            reason: error.to_string(),
                        },
                        None,
                    )
                })?;
        }
        claim_socket(socket)?;
        let log = Arc::new(AuditLog::open(log_directory).map_err(start_failed)?);
        let executor = WindowExecutor::new(asks, WINDOW_PATIENCE).with_core(core.clone());
        let gate = Arc::new(Gate::new(Arc::new(executor), log.clone()));
        // A question about a command in a pane in auto mode stands on without
        // the call it was put for.
        gate.answers_at_once();
        // The checking hooks of the agents in the panes ask it as well; only
        // in the program, where the core that answers them is this one.
        if core.is_some() {
            use_gate_for_hooks(&gate);
        }
        let isolation_seen = Arc::new(mimir_core::peer_lineage::IsolationSeen::default());
        let peers = core.map(|core| {
            let check = mimir_core::peer_lineage::LineageCheck::new(
                core,
                isolation_seen.clone(),
                log.clone(),
            );
            Arc::new(check) as Arc<dyn mimir_core::peer_lineage::PeerCheck>
        });
        let limits = Limits {
            peers,
            ..Limits::default()
        };
        let server = AccessServer::bind_with(socket, gate.clone(), limits).map_err(start_failed)?;
        Ok(Self {
            gate,
            log,
            server: Mutex::new(Some(server)),
            socket: socket.to_owned(),
            isolation_seen,
        })
    }

    fn server<T>(&self, ask: impl FnOnce(&AccessServer) -> T) -> Option<T> {
        self.server
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
            .map(ask)
    }

    /// The clients connected right now, in the order they came.
    pub fn clients(&self) -> Vec<Connected> {
        self.server(AccessServer::clients).unwrap_or_default()
    }

    /// Changes whenever a client is admitted or gone; `None` once the
    /// server has ended.
    pub fn watch_clients(&self) -> Option<tokio::sync::watch::Receiver<Vec<Connected>>> {
        self.server(AccessServer::watch_clients)
    }

    /// Ends every connection now. For the moment the user switches access
    /// off: switch the gate off first, then call this.
    ///
    /// It is a no of the user's: a yes that still waits is void.
    pub fn disconnect_all(&self) {
        self.gate.taken_away();
        self.server(AccessServer::disconnect_all);
    }

    /// The same where access is off by now: the user's one switch had given
    /// it, and took it back with its end (`docs/SPEC.md`, "Aus nimmt alles
    /// zurück"). What ended it was the no.
    pub fn disconnect_if_off(&self) {
        if !self.gate.settings().enabled {
            self.server(AccessServer::disconnect_all);
        }
    }

    /// Ends the server and removes its socket. For the end of the program:
    /// nothing is left where clients knock.
    pub async fn close(&self) {
        let server = self
            .server
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(server) = server {
            server.close().await;
        }
    }
}

/// The thread that finishes what the user changes about the access of
/// clients: it writes the log and the store, one change after the other in
/// the order of the user's, and is the one that waits if another Mimir
/// holds the log or the disk is slow. The window never does
/// (`mimir_core::access::UserChange`).
pub struct GateWork {
    jobs: std::sync::mpsc::Sender<Job>,
    /// Told of every yes of the user's that came to nothing
    /// ([`GateWork::tell_void`]).
    void: Arc<OnceLock<TellVoid>>,
}

type Job = Box<dyn FnOnce() + Send>;
/// Handed why the yes came to nothing.
type TellVoid = Box<dyn Fn(Void) + Send + Sync>;

impl GateWork {
    /// Starts the thread. An error if the system gives none.
    pub fn start() -> std::io::Result<Self> {
        let (jobs, waiting) = std::sync::mpsc::channel::<Job>();
        std::thread::Builder::new()
            .name("mimir-gate".to_owned())
            .spawn(move || {
                for job in waiting {
                    // One that panics takes only itself along: the changes
                    // after it are the user's, too.
                    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(job));
                }
            })?;
        Ok(Self {
            jobs,
            void: Arc::default(),
        })
    }

    /// Has `tell` called whenever the user confirmed that an AI is given
    /// more and the gate did not do it, with why (`mimir_core::access::Void`).
    /// Called on the thread, before the line about it is in the log. An
    /// isolation that stays is told by its own answer ([`GateWork::lift`]).
    /// The first one who asks for it is told.
    pub fn tell_void(&self, tell: impl Fn(Void) + Send + Sync + 'static) {
        let _ = self.void.set(Box::new(tell));
    }

    /// Hands the thread something to do after everything before it.
    pub fn push(&self, job: impl FnOnce() + Send + 'static) {
        let _ = self.jobs.send(Box::new(job));
    }

    /// Begins a change of the user's now and has the thread finish it; then
    /// `after` is called there.
    ///
    /// A change that gives an AI more (`mimir_core::access::Widening`) is
    /// begun on the thread as well, after everything before it, and only
    /// with the ticket the user confirmed: the confirmation is finished
    /// there too ([`GateWork::confirm`]), so it comes first. Without it the
    /// gate begins nothing, and nothing changes. What takes a right away
    /// holds at once, as ever.
    pub fn change(
        &self,
        gate: &Arc<Gate>,
        change: UserChange,
        after: impl FnOnce() + Send + 'static,
    ) {
        if gate.widens(&change) {
            // The moment of the click: what the user takes away before the
            // turn of this one comes is the later word.
            let clicked = gate.clicked();
            let gate = Arc::clone(gate);
            let void = Arc::clone(&self.void);
            self.push(move || {
                let why = carried_out(&gate, change, clicked).err();
                came_to_nothing(&void, why.as_ref());
                after();
                log_it(&gate, why.as_ref());
            });
            return;
        }
        let begun = gate.begin(change);
        let gate = Arc::clone(gate);
        self.push(move || {
            gate.finish(begun);
            after();
        });
    }

    /// The user confirmed that the isolation of a pane ends. `after` hears
    /// on the thread whether the gate has let it go, or why not: until then,
    /// and where it has not, the pane is isolated everywhere (finding M4 of
    /// the review of 26 December 2026).
    ///
    /// The isolation counts as the user's own from here on, whatever the
    /// window took it for when it made it: they were asked, so the gate
    /// wants the ticket as well (finding L1).
    pub fn lift(
        &self,
        gate: &Arc<Gate>,
        pane: u64,
        after: impl FnOnce(Result<(), Void>) + Send + 'static,
    ) {
        self.lift_clicked(gate, pane, gate.clicked(), after);
    }

    /// The same where the yes came a moment ago and something had to be
    /// done first (`crate::gate_changes::lift`): `clicked` is the moment
    /// of the yes, and what the user took away since is the later word.
    pub fn lift_clicked(
        &self,
        gate: &Arc<Gate>,
        pane: u64,
        clicked: Clicked,
        after: impl FnOnce(Result<(), Void>) + Send + 'static,
    ) {
        gate.isolation_is_the_windows_own(pane, false);
        let gate = Arc::clone(gate);
        let change = UserChange::Isolated {
            pane,
            isolated: false,
        };
        self.push(move || {
            let lifted = carried_out(&gate, change, clicked);
            let why = lifted.clone().err();
            after(lifted);
            log_it(&gate, why.as_ref());
        });
    }

    /// Hands the thread a change that gives, with the moment of the click:
    /// call it on the window's thread when the user has chosen, and use the
    /// [`Clicked`] it hands over. What the user takes away before its turn
    /// comes is then not written over (`Gate::clicked`). Where the gate says
    /// why it came to nothing the user hears it ([`GateWork::tell_void`]).
    pub fn give(&self, gate: &Arc<Gate>, change: impl FnOnce(&Gate, Clicked) + Send + 'static) {
        let void = Arc::clone(&self.void);
        self.give_and_say(gate, change, move |(), why| came_to_nothing(&void, why));
    }

    /// The same for a yes whose answer has words of its own: `say` gets what
    /// `change` answered, and why nothing came of it if the gate said so.
    pub fn give_and_say<T>(
        &self,
        gate: &Arc<Gate>,
        change: impl FnOnce(&Gate, Clicked) -> T + Send + 'static,
        say: impl FnOnce(T, Option<&Void>) + Send + 'static,
    ) {
        let clicked = gate.clicked();
        let gate = Arc::clone(gate);
        self.push(move || {
            gate.a_yes_begins();
            let answer = change(&gate, clicked);
            let why = gate.take_void();
            say(answer, why.as_ref());
            log_it(&gate, why.as_ref());
        });
    }

    /// The same for a yes whose answer nobody waits for: where `change` says
    /// that nothing came of it, the user hears why.
    pub fn give_or_tell(
        &self,
        gate: &Arc<Gate>,
        change: impl FnOnce(&Gate, Clicked) -> bool + Send + 'static,
    ) {
        let clicked = gate.clicked();
        let gate = Arc::clone(gate);
        let void = Arc::clone(&self.void);
        self.push(move || {
            gate.a_yes_begins();
            if !change(&gate, clicked) {
                let why = gate.take_void_or(clicked);
                came_to_nothing(&void, Some(&why));
                log_it(&gate, Some(&why));
            }
        });
    }

    /// The same for an entry of the page "AI" the user takes away: a taking
    /// from this moment on, where it is one (`Gate::clicked_away`).
    pub fn take_away(
        &self,
        gate: &Arc<Gate>,
        shown: &Unconfirmed,
        change: impl FnOnce(&Gate, Clicked) + Send + 'static,
    ) {
        let clicked = gate.clicked_away(shown);
        let gate = Arc::clone(gate);
        self.push(move || change(&gate, clicked));
    }

    /// The user said yes to the bar that asks before an AI is given more:
    /// the gate checks the ticket, writes its entry and grants the
    /// widening, on the thread, before the change that follows it there.
    /// A ticket the gate does not take grants nothing, and the change is
    /// refused when it comes: the gate keeps why until then, and that is what
    /// the user is told.
    pub fn confirm(
        &self,
        gate: &Arc<Gate>,
        ticket: mimir_core::access::Ticket,
        way: mimir_core::access::AnswerWay,
    ) {
        let gate = Arc::clone(gate);
        self.push(move || {
            let _ = gate.confirm_widening(ticket, way);
        });
    }

    /// Access or a level switched by the user: switching on is a widening
    /// and waits on the thread for its ticket; switching off holds at once.
    /// `settings` says what the settings become from what they are when it
    /// is their turn.
    pub fn switch(
        &self,
        gate: &Arc<Gate>,
        widens: bool,
        settings: impl FnOnce(mimir_core::access::AccessSettings) -> mimir_core::access::AccessSettings
            + Send
            + 'static,
        after: impl FnOnce() + Send + 'static,
    ) {
        if !widens {
            gate.set_settings(settings(gate.settings()));
            after();
            // The end of the user's one switch may be among it.
            self.log_what_is_owed(gate);
            return;
        }
        let clicked = gate.clicked();
        let gate = Arc::clone(gate);
        let void = Arc::clone(&self.void);
        self.push(move || {
            let done = gate.set_settings_ticketed(settings(gate.settings()), clicked);
            let why = (!done).then(|| gate.take_void_or(clicked));
            came_to_nothing(&void, why.as_ref());
            after();
            log_it(&gate, why.as_ref());
        });
    }

    /// The user said yes to these levels, to one by its switch or to several
    /// with one yes: the gate takes it only with a grant for each that goes
    /// on, and switches all of them on in one write or none. A level that is
    /// not among them is left as it is when their turn comes.
    pub fn levels_on(
        &self,
        gate: &Arc<Gate>,
        levels: &[Level],
        after: impl FnOnce() + Send + 'static,
    ) {
        let now = gate.settings().levels;
        let widens = levels.iter().any(|level| !now.allows(*level));
        let wanted = levels.to_vec();
        let settings = move |now: mimir_core::access::AccessSettings| {
            let on = |all, level: &Level| with_level(all, *level, true);
            mimir_core::access::AccessSettings {
                levels: wanted.iter().fold(now.levels, on),
                ..now
            }
        };
        self.switch(gate, widens, settings, after);
    }

    /// The user switched all levels off: off for this machine from this moment
    /// on (`Gate::take_on_machine`), and in the log once the thread gets to it.
    /// All at once, every one there is, whatever this
    /// window has on or its page shows: another window may have them on, and
    /// the register is where it hears of it.
    pub fn levels_off(&self, gate: &Arc<Gate>, after: impl FnOnce() + Send + 'static) {
        self.take_levels(gate, &Level::ALL, after);
    }

    /// All of them are off before anything else is done, in one taking.
    fn take_levels(
        &self,
        gate: &Arc<Gate>,
        levels: &[Level],
        after: impl FnOnce() + Send + 'static,
    ) {
        let items: Vec<MachineItem> = levels.iter().copied().map(MachineItem::Level).collect();
        gate.take_on_machine(&items);
        let gate = Arc::clone(gate);
        self.push(move || {
            gate.log_machine_takings();
            after();
        });
    }

    /// What the user took away and the log refused is tried again: every minute
    /// and at the end of the run. Without it the line came only with the next
    /// taking, or never.
    pub fn log_what_is_owed(&self, gate: &Arc<Gate>) {
        let gate = Arc::clone(gate);
        self.push(move || gate.log_machine_takings());
    }

    /// Has the gate bring the seals in line with what the user took away
    /// while the vault was locked, in this run or an earlier one
    /// (`Gate::settle_seals`), after everything before it; then `after` is
    /// called there. For the start and for every time the vault opened or
    /// locked, in the run that keeps the window: nothing a client may do
    /// depends on it, it only ends the time in which an old file put back
    /// would count again.
    pub fn settle(&self, gate: &Arc<Gate>, after: impl FnOnce() + Send + 'static) {
        let gate = Arc::clone(gate);
        self.push(move || {
            gate.settle_seals();
            after();
        });
    }

    /// Waits until everything handed over so far is done, for at most
    /// `wait`. `false` if it was not by then.
    pub fn done_within(&self, wait: Duration) -> bool {
        let (done, answer) = std::sync::mpsc::channel();
        self.push(move || {
            let _ = done.send(());
        });
        answer.recv_timeout(wait).is_ok()
    }
}

/// Tells the window, if a yes came to nothing.
fn came_to_nothing(void: &OnceLock<TellVoid>, why: Option<&Void>) {
    if let (Some(tell), Some(why)) = (void.get(), why) {
        tell(why.clone());
    }
}

/// The line about it in the log. Last, for it may wait: also where the log
/// itself is why.
fn log_it(gate: &Gate, why: Option<&Void>) {
    if let Some(why) = why {
        gate.note_void(why);
    }
}

/// Carries a change out that gives an AI more and that the user confirmed at
/// `clicked`. Why not, if it is still to be given afterwards: the gate did
/// not begin it, or did not finish it.
fn carried_out(gate: &Gate, change: UserChange, clicked: Clicked) -> Result<(), Void> {
    if let Some(begun) = gate.begin_ticketed(change.clone(), clicked) {
        gate.finish(begun);
        if !gate.widens(&change) {
            return Ok(());
        }
    }
    Err(gate.take_void_or(clicked))
}

/// What the page about AI shows: what is true of the gate and the server
/// at this moment. Without access the reason says why.
///
/// No entry of the log is among it, and the log is not read for it: what
/// clients did is the page "Log"'s to show ([`audit_state`]).
pub fn ai_state(
    access: Result<&Access, &str>,
    isolated: usize,
    test_interface: bool,
    command: Option<String>,
) -> AiState {
    let access = match access {
        Ok(access) => access,
        Err(reason) => {
            return AiState {
                unavailable: Some(reason.to_owned()),
                isolated,
                between_programs: BetweenPrograms::here(),
                test_interface,
                command,
                ..AiState::default()
            }
        }
    };
    // First what may end something: the look at the user's one switch and
    // at auto mode. The end of the switch takes access and levels back.
    let open = access.gate.open_mode();
    let auto_inherit = access.gate.auto_heirs();
    let settings = access.gate.settings();
    // The switches as the user left them; whether the mode holds is said
    // beside them.
    let developer = access.gate.developer_switches();
    let taken_over = access.gate.taken_over();
    let clients = access
        .clients()
        .into_iter()
        .map(|connected| ClientRow {
            role: connected.client.role.name().to_owned(),
            name: connected.client.name,
            since: connected.since,
        })
        .collect();
    AiState {
        unavailable: None,
        enabled: settings.enabled,
        levels: settings.levels,
        socket: Some(access.socket.clone()),
        command,
        clients,
        ai_clients: access.gate.ai_clients(),
        client_commands: Default::default(),
        clients_in_doubt: access.gate.clients_in_doubt(),
        isolated,
        between_programs: BetweenPrograms::here(),
        test_interface,
        rules: access.gate.rules_as_left(),
        rules_place: access.gate.rules_place(),
        developer,
        developer_withheld: developer.on && !access.gate.developer().on,
        seals: Some(access.gate.seal_state()),
        levels_wait: access.gate.levels_wait(),
        unconfirmed: access.gate.unconfirmed(),
        kept_limits: access.gate.kept_limits(),
        limits_lost: access.gate.limits_lost(),
        limits_not_kept: access.gate.limits_not_kept(),
        taken_over: taken_over.entries,
        taken_over_at: taken_over.at,
        noted: access.gate.noted_unconfirmed(),
        withheld_panes: access.gate.withheld_panes(),
        isolated_elsewhere: access.gate.isolated_elsewhere(),
        isolated_by_seal: access.gate.isolated_by_seal(),
        released_sessions: access.gate.released_sessions(),
        own_patterns: access.gate.own_patterns(),
        patterns_place: access.gate.patterns_place(),
        // Said by the owner, who knows the settings of Claude Code.
        presets: None,
        simple_commands_unasked: access.gate.simple_commands_panes(),
        // Every pane it is switched on in, after the look above ended it
        // where it had to end: what is on can be switched off.
        auto_mode: access.gate.auto_switched().into_iter().collect(),
        open,
        levels_since: access.gate.levels_since(),
        agents_talked_to: access.gate.agents_talked_to(),
        auto_rests: !access.gate.standing_counts(),
        auto_ended: access.gate.auto_ended(),
        auto_inherit,
        pane_permissions: access.gate.pane_permissions(),
        pane_levels: access.gate.pane_levels(),
        sets: access.gate.sets(),
        pane_sets: access.gate.pane_sets(),
        bars: access.gate.bar_lists(),
        local_hook: access.gate.local_hook_mode(),
        seals_left: access.gate.seals_left(),
        seals_full: access.gate.seals_full(),
    }
}

/// The levels with one of them switched. Each level has its own switch: a
/// higher one does not include a lower one.
pub fn with_level(levels: Levels, level: Level, on: bool) -> Levels {
    match level {
        Level::Read => Levels { read: on, ..levels },
        Level::Navigate => Levels {
            navigate: on,
            ..levels
        },
        Level::Write => Levels {
            write: on,
            ..levels
        },
        Level::Run => Levels { run: on, ..levels },
    }
}

/// The command line that adds this Mimir to Claude Code, with the path of
/// the program and that of the file with the key each as one word for a
/// shell. The key itself never stands there: a command line is read by every
/// program on the machine and kept by the shell.
pub fn mcp_command(program: &Path, key_file: Option<&Path>) -> String {
    let command = format!("claude mcp add mimir -- {} mcp", one_word(program));
    match key_file {
        Some(file) => format!("{command} {} {}", crate::startup::KEY_FILE, one_word(file)),
        None => command,
    }
}

/// Where Mimir writes the key files of this instance: beside its settings.
pub fn key_directory(settings: Option<&Path>) -> Option<PathBuf> {
    Some(
        settings?
            .parent()?
            .join(mimir_core::client_keys::KEY_DIRECTORY),
    )
}

/// The state with the command lines of this program in it: one for each
/// client whose key file is there, and as the one of the page that of the
/// client made last. Without a client there is none: an agent without a key
/// gets nowhere.
pub fn with_commands(state: AiState, program: Option<&Path>) -> AiState {
    let Some(program) = program else {
        return state;
    };
    let made = |client: &&mimir_core::access::ListedClient| client.made;
    let with_file = state
        .ai_clients
        .iter()
        .filter(|client| client.key_file.is_some());
    let last = with_file.clone().max_by_key(made);
    let command = last.map(|client| mcp_command(program, client.key_file.as_deref()));
    let client_commands = with_file
        .map(|client| {
            let command = mcp_command(program, client.key_file.as_deref());
            (client.id.clone(), command)
        })
        .collect();
    AiState {
        command,
        client_commands,
        ..state
    }
}

/// A path as one word for a shell.
fn one_word(path: &Path) -> String {
    let path = path.to_string_lossy();
    let plain = |character: char| character.is_ascii_alphanumeric() || "/._-+".contains(character);
    if !path.is_empty() && path.chars().all(plain) {
        path.into_owned()
    } else {
        format!("'{}'", path.replace('\'', r"'\''"))
    }
}

/// How many entries of the core's own log the page "Log" always has room
/// for: they are few, and the events of the hooks are many.
pub const CORE_LOG_SHARE: usize = 250;

/// The newest entries of all logs in `directory` as rows for the page "Log",
/// the newest last, and how many lines could not be read. `clients` is the log
/// of AI clients where this run has it open. A log that cannot be read at all
/// is said as one line that could not be read: a page shows no entries it does
/// not have.
fn read_logs(directory: &Path, clients: Option<&AuditLog>, count: usize) -> (Vec<LogRow>, usize) {
    // A log that was never made is no damage, and reading makes none.
    let beside = |name: &str, count: usize| {
        let place = directory.join(name);
        if place.is_dir() {
            rows_of(AuditLog::open(&place).and_then(|log| log.recent(count)))
        } else {
            (Vec::new(), 0)
        }
    };
    let (mut rows, mut damaged) = match clients {
        Some(log) => rows_of(log.recent(count)),
        None => beside("", count),
    };
    // The events of hooks stand in a log of their own beside it
    // (`mimir_core::hook_server::LOG_DIRECTORY`), and so do the stored
    // secrets the password helper gave `ssh` or withheld
    // (`mimir_core::askpass::LOG_DIRECTORY`), and what the core says about the
    // vault, the seals and the record
    // (`mimir_core::security_log::LOG_DIRECTORY`).
    let (core, broken) = beside(
        mimir_core::security_log::LOG_DIRECTORY,
        CORE_LOG_SHARE.min(count),
    );
    damaged += broken;
    for name in [
        mimir_core::hook_server::LOG_DIRECTORY,
        mimir_core::askpass::LOG_DIRECTORY,
    ] {
        let (more, broken) = beside(name, count);
        rows.extend(more);
        damaged += broken;
    }
    // The newest last, and no more than one log would give. What the core
    // says is never pushed out by the others.
    rows.sort_by_key(|row| row.time);
    let over = (rows.len() + core.len()).saturating_sub(count);
    rows.drain(..over.min(rows.len()));
    rows.extend(core);
    rows.sort_by_key(|row| row.time);
    // An entry "allowed" before a question the user did not confirm
    // reads "asked": it did not go through.
    crate::audit_page::mark_asked(&mut rows);
    (rows, damaged)
}

/// The entries of one log as rows, and how many lines could not be read.
fn rows_of(
    recent: Result<mimir_core::audit::Recent, mimir_core::audit::AuditOpenError>,
) -> (Vec<LogRow>, usize) {
    match recent {
        Ok(recent) => {
            let rows = recent
                .entries
                .into_iter()
                .map(|entry| LogRow {
                    time: entry.time,
                    role: entry.role,
                    client: entry.client,
                    // A check of the checking hook says what was checked
                    // and decided beside its word, in fixed words.
                    tool: match &entry.check {
                        Some(check) => format!(
                            "{} {} {} {}",
                            entry.tool, check.checked, check.verdict, check.rule
                        ),
                        None => entry.tool,
                    },
                    level: entry.level,
                    pane: entry.pane,
                    profile: entry.profile,
                    key: entry.key,
                    size: entry.size,
                    address: entry.address,
                    allowed_by: entry.allowed_by,
                    named: entry.named,
                    local_port: entry.local_port,
                    remote_port: entry.remote_port,
                    host_key: entry.host_key,
                    way: entry.way,
                    void: entry.void,
                    keyring: entry.keyring,
                    count: entry.count,
                    outcome: match entry.outcome {
                        ReadOutcome::Allowed => LogOutcome::Allowed,
                        ReadOutcome::Done => LogOutcome::Done,
                        ReadOutcome::Refused(code) => LogOutcome::Refused(code),
                        ReadOutcome::ClientLeft => LogOutcome::ClientLeft,
                        ReadOutcome::Unknown => LogOutcome::Unknown,
                    },
                })
                .collect();
            (rows, recent.damaged)
        }
        Err(_) => (Vec::new(), 1),
    }
}

/// What the page "Log" shows: the logs as far as they are read at once, and
/// where they are. It reads the disk, so it is not for a thread that must not
/// wait.
///
/// `access` is the access of AI clients, or why this run has none; `core` is
/// how the core's own log stands. The logs are read either way where their
/// place is known. Only a run without a place for them has none, and says why.
pub fn audit_state(access: Result<&Access, &str>, core: SecurityLogState) -> AuditState {
    let (clients, place) = match access {
        Ok(access) => (Some(&*access.log), Some(access.log.directory().to_owned())),
        Err(_) => (None, core.audit),
    };
    let state = AuditState {
        core_waiting: core.waiting,
        core_lost: core.lost,
        ..AuditState::default()
    };
    match (place, access) {
        (Some(directory), _) => {
            let (entries, damaged) = read_logs(&directory, clients, mimir_core::audit::MAX_READ);
            AuditState {
                directory: Some(directory),
                entries,
                damaged,
                ..state
            }
        }
        (None, access) => AuditState {
            unavailable: Some(access.err().unwrap_or_default().to_owned()),
            ..state
        },
    }
}
