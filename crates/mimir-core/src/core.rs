//! The core: owns the panes and answers the requests of its clients.

use std::collections::HashMap;
use std::future::Future;
use std::path::PathBuf;

use mimir_proto::{ErrorCode, Event, PaneId, Request, Response};
use mimir_term::{Terminal, TerminalOptions, MAX_COLUMNS, MAX_SCREEN_LINES};
use tokio::sync::{mpsc, oneshot};

use crate::pane::{self, Command, PaneHandle};
use crate::pty::{Pty, PtyCommand, PtySize};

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
}

impl Default for CoreOptions {
    fn default() -> Self {
        Self {
            shell: PathBuf::from("/bin/sh"),
            scrollback: 10_000,
            environment: Vec::new(),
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
        let (envelopes, receiver) = mpsc::channel(REQUEST_QUEUE);
        let (events, events_receiver) = mpsc::channel(EVENT_QUEUE);
        let state = State {
            options,
            events,
            panes: HashMap::new(),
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
    events: mpsc::Sender<Event>,
    panes: HashMap<PaneId, PaneHandle>,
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
            pane.close(reply);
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
                columns,
                rows,
            } => {
                let _ = reply.send(self.open_pane(command, directory, columns, rows));
                return;
            }
            Request::ClosePane { pane } => {
                match self.panes.remove(&pane) {
                    Some(handle) => handle.close(reply),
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
        columns: u16,
        rows: u16,
    ) -> Response {
        if let Err(response) = check_size(columns, rows) {
            return response;
        }
        let mut process = match &command {
            Some(command) => match command.split_first() {
                Some((program, arguments)) => arguments
                    .iter()
                    .fold(PtyCommand::new(program), |process, argument| {
                        process.arg(argument)
                    }),
                None => return error(ErrorCode::Invalid, "the command is empty"),
            },
            None => PtyCommand::new(&self.options.shell),
        };
        for (name, value) in &self.options.environment {
            process = match value {
                Some(value) => process.env(name, value),
                None => process.env_remove(name),
            };
        }
        process = process
            .env("TERM", "xterm-256color")
            .env("COLORTERM", "truecolor")
            .env("TERM_PROGRAM", "mimir")
            .env("TERM_PROGRAM_VERSION", env!("CARGO_PKG_VERSION"));
        let directory = directory.map(PathBuf::from).or_else(|| {
            std::env::var_os("HOME")
                .map(PathBuf::from)
                .filter(|home| home.is_dir())
        });
        if let Some(directory) = directory {
            process = process.current_dir(directory);
        }

        let size = PtySize { columns, rows };
        let (pty, pty_events) = match Pty::spawn(process, size) {
            Ok(started) => started,
            Err(failure) => return error(ErrorCode::Spawn, failure.to_string()),
        };
        let options = TerminalOptions {
            scrollback: self.options.scrollback,
            ..TerminalOptions::default()
        };
        let terminal = Terminal::with_options(columns.into(), rows.into(), options);
        let pane = PaneId(self.next_pane);
        self.next_pane += 1;
        let handle = pane::start(pane, terminal, pty, pty_events, self.events.clone());
        self.panes.insert(pane, handle);
        Response::PaneOpened { pane }
    }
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
