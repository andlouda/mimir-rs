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
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use mimir_core::access::{Carried, Confirmation, Executor, Gate, Refusal, Reply};
use mimir_core::access_server::{AccessServer, Connected};
use mimir_core::audit::AuditLog;
use mimir_proto::control::{PaneInfo, RefusalCode, Tool};
use tokio::sync::{mpsc, oneshot};

use crate::workspace::Ask;

/// How long the window gets to name its panes or to carry out a tool.
pub const WINDOW_PATIENCE: Duration = Duration::from_secs(30);

/// The executor of the gate: everything goes to the window.
pub struct WindowExecutor {
    asks: mpsc::Sender<Ask>,
    patience: Duration,
    /// The name of the next question to the user.
    next_question: AtomicU64,
}

impl WindowExecutor {
    /// `asks` is read by the window; `patience` is how long it gets for
    /// what is no question to the user (the gate bounds those itself).
    pub fn new(asks: mpsc::Sender<Ask>, patience: Duration) -> Self {
        Self {
            asks,
            patience,
            next_question: AtomicU64::new(1),
        }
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

    fn confirm(&self, question: Confirmation) -> Reply<'_, bool> {
        Box::pin(async move {
            let id = self.next_question.fetch_add(1, Ordering::Relaxed);
            let (answer, verdict) = oneshot::channel();
            let ask = Ask::Confirm {
                id,
                question,
                answer,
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
pub fn claim_socket(path: &Path) -> Result<(), String> {
    let found = match std::fs::symlink_metadata(path) {
        Ok(found) => found,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(format!("{}: {error}", path.display())),
    };
    if !found.file_type().is_socket() {
        return Err(format!("{} is in the way and is no socket", path.display()));
    }
    match UnixStream::connect(path) {
        Ok(_) => Err(format!("another Mimir is listening on {}", path.display())),
        Err(error) if error.kind() == std::io::ErrorKind::ConnectionRefused => {
            std::fs::remove_file(path).map_err(|error| format!("{}: {error}", path.display()))
        }
        Err(error) => Err(format!("{}: {error}", path.display())),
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
        // The socket lives in a directory of the user's alone.
        if let Some(directory) = socket.parent() {
            std::fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(directory)
                .map_err(|error| format!("{}: {error}", directory.display()))?;
        }
        claim_socket(socket)?;
        let log = Arc::new(AuditLog::open(log_directory).map_err(|error| error.to_string())?);
        let executor = Arc::new(WindowExecutor::new(asks, WINDOW_PATIENCE));
        let gate = Arc::new(Gate::new(executor, log.clone()));
        let server = AccessServer::bind(socket, gate.clone()).map_err(|error| error.to_string())?;
        Ok(Self {
            gate,
            log,
            server: Mutex::new(Some(server)),
            socket: socket.to_owned(),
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
    pub fn disconnect_all(&self) {
        self.server(AccessServer::disconnect_all);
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
