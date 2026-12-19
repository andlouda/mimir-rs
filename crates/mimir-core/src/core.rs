//! The core: owns the panes and answers the requests of its clients.

use std::collections::HashMap;
use std::future::Future;
use std::path::PathBuf;
use std::sync::Arc;

use mimir_proto::{ErrorCode, Event, HostCapabilities, PaneId, Request, Response};

use mimir_term::{Terminal, TerminalOptions, MAX_COLUMNS, MAX_SCREEN_LINES};
use tokio::sync::{mpsc, oneshot};

use crate::host::{Host, HostError, LocalHost, SessionSpec};
use crate::pane::{self, Closing, Command, PaneHandle};
use crate::profiles::Profiles;
use crate::pty::PtySize;

/// Requests waiting for the core.
const REQUEST_QUEUE: usize = 256;
/// Events waiting for the client. While the queue is full the panes hold
/// their events back and stop reading from their programs.
const EVENT_QUEUE: usize = 256;
/// Longest text a single paste may have, in bytes.
const MAX_PASTE: usize = 8 << 20;

/// Settings of a core.
#[derive(Debug, Clone)]
pub struct CoreOptions {
    /// The program of a pane that is opened without a command.
    pub shell: PathBuf,
    /// Rows of history per pane.
    pub scrollback: usize,
    /// Where the environment of the programs differs from the one of this
    /// process: a variable with its value, or `None` to take it away.
    pub environment: Vec<(String, Option<String>)>,
    /// The tmux that keeps the sessions of panes opened with one.
    pub tmux: TmuxServer,
    /// Where the core keeps its data as single entries (SSH profiles
    /// first). Without it everything that needs stored data is refused.
    pub data: Option<PathBuf>,
    /// Where the user's private SSH keys are looked for, to offer them for
    /// a profile. Without it none are offered.
    pub ssh_directory: Option<PathBuf>,
}

/// Mimir's own tmux server: never the one the user works with.
#[derive(Debug, Clone)]
pub struct TmuxServer {
    /// The tmux to start.
    pub program: PathBuf,
    pub socket: TmuxSocket,
}

/// Which socket Mimir's tmux server listens on.
#[derive(Debug, Clone)]
pub enum TmuxSocket {
    /// A name in tmux's own directory (`tmux -L`).
    Name(String),
    /// A full path (`tmux -S`).
    Path(PathBuf),
}

impl Default for TmuxServer {
    fn default() -> Self {
        Self {
            program: PathBuf::from("tmux"),
            socket: TmuxSocket::Name("mimir".to_owned()),
        }
    }
}

impl Default for CoreOptions {
    fn default() -> Self {
        Self {
            shell: PathBuf::from("/bin/sh"),
            scrollback: 10_000,
            environment: Vec::new(),
            tmux: TmuxServer::default(),
            data: None,
            ssh_directory: None,
        }
    }
}

impl CoreOptions {
    /// The settings for the user of this process: their login shell from
    /// `SHELL`, if that names a program by its full path.
    pub fn from_environment() -> Self {
        let shell = std::env::var_os("SHELL")
            .map(PathBuf::from)
            .filter(|shell| shell.is_absolute() && shell.is_file());
        Self {
            shell: shell.unwrap_or_else(|| PathBuf::from("/bin/sh")),
            ..Self::default()
        }
    }
}

enum Envelope {
    Request(Request, oneshot::Sender<Response>),
    Stop(oneshot::Sender<()>),
}

/// A handle to the running core. The core runs until `stop` is called or
/// the last handle is dropped.
#[derive(Clone)]
pub struct Core {
    envelopes: mpsc::Sender<Envelope>,
}

impl Core {
    /// Starts the core on the current tokio runtime. The receiver gets all
    /// events; whoever holds it must keep reading.
    pub fn start(options: CoreOptions) -> (Self, mpsc::Receiver<Event>) {
        let host = LocalHost::new(
            options.shell.clone(),
            options.tmux.clone(),
            options.environment.clone(),
        );
        Self::start_on(options, Arc::new(host))
    }

    /// Starts the core with the host its programs run on. Everything the
    /// core does on a machine, it asks of this host.
    pub fn start_on(options: CoreOptions, host: Arc<dyn Host>) -> (Self, mpsc::Receiver<Event>) {
        let (envelopes, receiver) = mpsc::channel(REQUEST_QUEUE);
        let (events, events_receiver) = mpsc::channel(EVENT_QUEUE);
        let state = State {
            profiles: Profiles::open(options.data.as_deref()),
            ssh_directory: options.ssh_directory.clone(),
            options,
            host,
            events,
            panes: HashMap::new(),
            sessions: HashMap::new(),
            next_pane: 1,
        };
        tokio::spawn(run(state, receiver));
        (Self { envelopes }, events_receiver)
    }

    /// Queues a request now and returns the future of its response, for
    /// clients that cannot wait, like a user interface. Requests sent this
    /// way reach the core in the order of the calls, whether or not anyone
    /// awaits the responses. If too many requests are waiting already, the
    /// response is an error.
    pub fn send(&self, request: Request) -> impl Future<Output = Response> + Send + 'static {
        let (reply, response) = oneshot::channel();
        let queued = self.envelopes.try_send(Envelope::Request(request, reply));
        async move {
            match queued {
                Ok(()) => response.await.unwrap_or_else(|_| stopped()),
                Err(mpsc::error::TrySendError::Full(_)) => {
                    error(ErrorCode::Busy, "the core has too many requests waiting")
                }
                Err(mpsc::error::TrySendError::Closed(_)) => stopped(),
            }
        }
    }

    /// Sends a request and waits for its response. Waits, too, while many
    /// requests are queued already.
    pub async fn request(&self, request: Request) -> Response {
        let (reply, response) = oneshot::channel();
        if self
            .envelopes
            .send(Envelope::Request(request, reply))
            .await
            .is_err()
        {
            return stopped();
        }
        response.await.unwrap_or_else(|_| stopped())
    }

    /// Ends all programs and returns when they are gone.
    pub async fn stop(self) {
        let (done, finished) = oneshot::channel();
        if self.envelopes.send(Envelope::Stop(done)).await.is_ok() {
            let _ = finished.await;
        }
    }
}

fn stopped() -> Response {
    error(ErrorCode::Stopped, "the core has stopped")
}

fn error(code: ErrorCode, message: impl Into<String>) -> Response {
    Response::Error {
        code,
        message: message.into(),
    }
}

struct State {
    options: CoreOptions,
    /// The SSH profiles on disk.
    profiles: Profiles,
    ssh_directory: Option<PathBuf>,
    /// The machine the programs run on.
    host: Arc<dyn Host>,
    events: mpsc::Sender<Event>,
    panes: HashMap<PaneId, PaneHandle>,
    /// The tmux sessions that panes of this core show, by pane.
    sessions: HashMap<PaneId, String>,
    next_pane: u64,
}

async fn run(mut state: State, mut envelopes: mpsc::Receiver<Envelope>) {
    let done = loop {
        match envelopes.recv().await {
            Some(Envelope::Request(request, reply)) => state.handle(request, reply),
            Some(Envelope::Stop(done)) => break Some(done),
            // The last handle is gone.
            None => break None,
        }
    };
    let closing: Vec<_> = state
        .panes
        .into_values()
        .map(|pane| {
            let (reply, closed) = oneshot::channel();
            // Programs in tmux sessions go on without this core.
            pane.close(Closing::Leave, reply);
            closed
        })
        .collect();
    for closed in closing {
        let _ = closed.await;
    }
    if let Some(done) = done {
        let _ = done.send(());
    }
}

impl State {
    /// Answers a request, or hands it to the pane that answers it. Never
    /// waits, so that one pane cannot hold up the others.
    fn handle(&mut self, request: Request, reply: oneshot::Sender<Response>) {
        let (pane, command) = match request {
            Request::OpenPane {
                command,
                directory,
                session,
                columns,
                rows,
            } => {
                let _ = reply.send(self.open_pane(command, directory, session, columns, rows));
                return;
            }
            Request::ClosePane { pane } => {
                self.sessions.remove(&pane);
                match self.panes.remove(&pane) {
                    Some(handle) => handle.close(Closing::End, reply),
                    None => {
                        let _ = reply.send(unknown(pane));
                    }
                }
                return;
            }
            Request::Input { pane, bytes } => (pane, Command::Input { bytes, reply }),
            Request::Paste {
                pane,
                text,
                confirmed,
            } => {
                if text.len() > MAX_PASTE {
                    let _ = reply.send(error(
                        ErrorCode::Invalid,
                        format!("pasted text is longer than {MAX_PASTE} bytes"),
                    ));
                    return;
                }
                (
                    pane,
                    Command::Paste {
                        text,
                        confirmed,
                        reply,
                    },
                )
            }
            Request::Resize {
                pane,
                columns,
                rows,
                cell_width,
                cell_height,
            } => {
                if let Err(response) = check_size(columns, rows) {
                    let _ = reply.send(response);
                    return;
                }
                (
                    pane,
                    Command::Resize {
                        size: PtySize { columns, rows },
                        cell_size: (cell_width, cell_height),
                        reply,
                    },
                )
            }
            Request::ReadPane { pane, scope } => (pane, Command::Read { scope, reply }),
            Request::ListSessions {} => {
                // Asking the host takes a moment; the core does not wait.
                let host = Arc::clone(&self.host);
                tokio::spawn(async move {
                    let sessions = host.sessions().await;
                    let _ = reply.send(Response::Sessions { sessions });
                });
                return;
            }
            Request::Host {} => {
                let host = Arc::clone(&self.host);
                tokio::spawn(async move {
                    let can = host.capabilities().await;
                    let _ = reply.send(Response::Host {
                        name: host.name(),
                        capabilities: HostCapabilities {
                            resume: can.resume,
                            hooks: can.hooks,
                            read_files: can.read_files,
                            upload: can.upload,
                            run: can.run,
                        },
                    });
                });
                return;
            }
            Request::ListProfiles {} => {
                let profiles = self.profiles.clone();
                answer_later(reply, move || profiles.list());
                return;
            }
            Request::SaveProfile { profile } => {
                let profiles = self.profiles.clone();
                answer_later(reply, move || profiles.save(&profile));
                return;
            }
            Request::DeleteProfile { id } => {
                let profiles = self.profiles.clone();
                answer_later(reply, move || profiles.delete(&id));
                return;
            }
            Request::ListKeys {} => {
                let directory = self.ssh_directory.clone();
                answer_later(reply, move || Response::Keys {
                    keys: directory
                        .map(|directory| crate::ssh_profile::list_keys(&directory))
                        .unwrap_or_default(),
                });
                return;
            }
            Request::ListPanes {} => {
                let mut panes: Vec<PaneId> = self.panes.keys().copied().collect();
                // Ids are given in the order of opening.
                panes.sort_unstable();
                let _ = reply.send(Response::Panes { panes });
                return;
            }
        };
        match self.panes.get(&pane) {
            Some(handle) => handle.send(command),
            None => command.reply(unknown(pane)),
        }
    }

    fn open_pane(
        &mut self,
        command: Option<Vec<String>>,
        directory: Option<String>,
        session: Option<String>,
        columns: u16,
        rows: u16,
    ) -> Response {
        if let Err(response) = check_size(columns, rows) {
            return response;
        }
        if command.as_ref().is_some_and(Vec::is_empty) {
            return error(ErrorCode::Invalid, "the command is empty");
        }
        // Two panes on one session would fight over its size.
        if let Some(session) = &session {
            if let Some((pane, _)) = self.sessions.iter().find(|(_, name)| *name == session) {
                return error(
                    ErrorCode::Invalid,
                    format!("pane {pane} shows the session {session} already"),
                );
            }
        }
        let spec = SessionSpec {
            session: session.clone(),
            command,
            directory: directory.map(PathBuf::from),
            size: PtySize { columns, rows },
            scrollback: self.options.scrollback,
        };
        let (backend, backend_events) = match self.host.open(spec) {
            Ok(opened) => opened.into_parts(),
            Err(HostError::Spawn(message)) => return error(ErrorCode::Spawn, message),
            Err(refused) => return error(ErrorCode::Invalid, refused.to_string()),
        };

        let options = TerminalOptions {
            scrollback: self.options.scrollback,
            ..TerminalOptions::default()
        };
        let terminal = Terminal::with_options(columns.into(), rows.into(), options);
        let pane = PaneId(self.next_pane);
        self.next_pane += 1;
        let handle = pane::start(pane, terminal, backend, backend_events, self.events.clone());
        self.panes.insert(pane, handle);
        if let Some(session) = session {
            self.sessions.insert(pane, session);
        }
        Response::PaneOpened { pane }
    }
}

/// Answers a request with work that reads or writes files, off the core's
/// own task: the core never waits for a disk.
fn answer_later(
    reply: oneshot::Sender<Response>,
    work: impl FnOnce() -> Response + Send + 'static,
) {
    tokio::spawn(async move {
        let response = tokio::task::spawn_blocking(work).await.unwrap_or_else(|_| {
            error(
                ErrorCode::Unavailable,
                "the work on the stored data did not finish",
            )
        });
        let _ = reply.send(response);
    });
}

fn unknown(pane: PaneId) -> Response {
    error(ErrorCode::UnknownPane, format!("there is no pane {pane}"))
}

fn check_size(columns: u16, rows: u16) -> Result<(), Response> {
    let fits = (1..=MAX_COLUMNS).contains(&usize::from(columns))
        && (1..=MAX_SCREEN_LINES).contains(&usize::from(rows));
    if fits {
        Ok(())
    } else {
        Err(error(
            ErrorCode::Invalid,
            format!(
                "a pane has 1 to {MAX_COLUMNS} columns and 1 to {MAX_SCREEN_LINES} rows, \
                 not {columns} by {rows}"
            ),
        ))
    }
}
