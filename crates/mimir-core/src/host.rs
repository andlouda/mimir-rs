//! The one way the core reaches a machine.
//!
//! Everything Mimir wants to know about a host or do on it goes through
//! [`Host`]: open a session, take one up again, end it, list the sessions,
//! and later upload a file, read a file or a directory, run a command. The
//! interface, the detection of agents, the timeline and the approvals never
//! call `ssh`, `tmux` or a path on a host themselves.
//!
//! What a host can do is asked, not assumed ([`Capabilities`]): a host
//! says "can take sessions up again" only if it can, and what is not built
//! yet is refused with [`HostError::NotSupported`] instead of pretended.
//!
//! Today there is one host: this machine ([`LocalHost`]), with programs in
//! a terminal of their own or in a session of Mimir's own tmux server. SSH
//! without and with tmux become two more.

use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::process::Stdio;
use std::time::Duration;

use tokio::sync::mpsc;
use tokio::time::timeout;

use crate::core::{TmuxServer, TmuxSocket};
use crate::pane::{Backend, Closing};
use crate::pty::{Pty, PtyCommand, PtyError, PtyEvent, PtySize};
use crate::tmux::{check_session, Tmux, TmuxCommand, TmuxError};

/// How long tmux gets to answer a question about its sessions.
const TMUX_PATIENCE: Duration = Duration::from_secs(5);

/// An answer of a host that may take a moment.
pub type Answer<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// What a host can do. Every part is `false` until the host has said
/// otherwise; the interface hides what a host cannot do.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Capabilities {
    /// Sessions outlive their panes and can be taken up again.
    pub resume: bool,
    /// Hooks of agents can be installed and reach Mimir.
    pub hooks: bool,
    /// Files and directories can be read.
    pub read_files: bool,
    /// Files can be put on the host.
    pub upload: bool,
    /// A command can be run beside the sessions.
    pub run: bool,
}

/// What to start, and how.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionSpec {
    /// The session to open or to take up again. Without a name the program
    /// runs in a terminal of its own and ends with its pane.
    pub session: Option<String>,
    /// The program and its arguments; the user's shell if there is none. A
    /// session that exists already keeps the program it has.
    pub command: Option<Vec<String>>,
    pub directory: Option<PathBuf>,
    pub size: PtySize,
    /// Rows of history the host keeps for a session.
    pub scrollback: usize,
}

/// Why a host did not do what it was asked.
#[derive(Debug, thiserror::Error)]
pub enum HostError {
    /// The request itself is wrong, such as a session name tmux would read
    /// as something else.
    #[error("{0}")]
    Invalid(String),
    /// The program or the session could not be started.
    #[error("{0}")]
    Spawn(String),
    /// The host cannot do this, or Mimir cannot do it on this kind of host
    /// yet.
    #[error("this host cannot {0}")]
    NotSupported(&'static str),
    /// There is no connection to the host. Only a session in a terminal
    /// makes one.
    #[error("the host is not connected")]
    NotConnected,
    /// A command on the host ended with this code.
    #[error("the command on the host ended with {0}")]
    Failed(i32),
}

/// A program that runs on a host, and what it writes.
pub struct Session {
    backend: Backend,
    /// Output and the end of the program.
    pub events: mpsc::Receiver<PtyEvent>,
}

impl Session {
    pub(crate) fn new(backend: Backend, events: mpsc::Receiver<PtyEvent>) -> Self {
        Self { backend, events }
    }

    pub(crate) fn into_parts(self) -> (Backend, mpsc::Receiver<PtyEvent>) {
        (self.backend, self.events)
    }

    /// Queues input for the program without waiting.
    pub fn try_write(&self, bytes: Vec<u8>) -> Result<(), PtyError> {
        self.backend.try_write(bytes)
    }

    pub fn resize(&self, size: PtySize) -> Result<(), PtyError> {
        self.backend.resize(size)
    }

    /// Ends the program, and its session if it has one.
    pub fn end(self) {
        self.backend.close(Closing::End);
    }

    /// Lets go of the program. In a session it runs on; a program in a
    /// terminal of its own has nothing to run on in and ends.
    pub fn leave(self) {
        self.backend.close(Closing::Leave);
    }
}

/// A machine that programs run on.
pub trait Host: Send + Sync + 'static {
    /// What the machine calls itself.
    fn name(&self) -> String;

    /// What the host can do, found out now.
    fn capabilities(&self) -> Answer<'_, Capabilities>;

    /// Starts a program, or takes up the session of that name if it exists.
    fn open(&self, spec: SessionSpec) -> Result<Session, HostError>;

    /// The names of the sessions on the host, sorted; none where sessions
    /// cannot be kept.
    fn sessions(&self) -> Answer<'_, Vec<String>>;

    /// Ends a session by its name, whether a pane shows it or not. A
    /// session that is not there is gone already: that is no failure.
    fn end_session<'a>(&'a self, name: &'a str) -> Answer<'a, Result<(), HostError>>;

    /// Puts a file on the host.
    fn upload<'a>(&'a self, _from: &'a Path, _to: &'a str) -> Answer<'a, Result<(), HostError>> {
        Box::pin(async { Err(HostError::NotSupported("take files yet")) })
    }

    /// Reads a file on the host.
    fn read_file<'a>(&'a self, _path: &'a str) -> Answer<'a, Result<Vec<u8>, HostError>> {
        Box::pin(async { Err(HostError::NotSupported("give files yet")) })
    }

    /// Runs a command beside the sessions and gives back what it printed.
    fn run<'a>(&'a self, _command: &'a [String]) -> Answer<'a, Result<Vec<u8>, HostError>> {
        Box::pin(async { Err(HostError::NotSupported("run commands yet")) })
    }
}

/// This machine: programs in a terminal of their own, or in a session of
/// Mimir's own tmux server, which never is the one the user works with.
pub struct LocalHost {
    shell: PathBuf,
    tmux: TmuxServer,
    environment: Vec<(String, Option<String>)>,
}

impl LocalHost {
    /// `shell` is the program of a pane opened without a command;
    /// `environment` says where the environment of the programs differs
    /// from the one of this process (a value, or `None` to take a variable
    /// away).
    pub fn new(
        shell: PathBuf,
        tmux: TmuxServer,
        environment: Vec<(String, Option<String>)>,
    ) -> Self {
        Self {
            shell,
            tmux,
            environment,
        }
    }

    /// The variables every program of a pane gets, apart from the name of
    /// the terminal.
    fn pane_environment(&self) -> Vec<(String, Option<String>)> {
        let mut environment = self.environment.clone();
        for (name, value) in [
            ("COLORTERM", "truecolor"),
            ("TERM_PROGRAM", "mimir"),
            ("TERM_PROGRAM_VERSION", env!("CARGO_PKG_VERSION")),
        ] {
            environment.push((name.to_owned(), Some(value.to_owned())));
        }
        environment
    }

    /// A tmux command line for Mimir's own server, without the user's
    /// configuration. It asks a server that runs and starts none.
    fn tmux(&self, arguments: &[&str]) -> tokio::process::Command {
        let mut tmux = tokio::process::Command::new(&self.tmux.program);
        match &self.tmux.socket {
            TmuxSocket::Name(name) => tmux.arg("-L").arg(name),
            TmuxSocket::Path(path) => tmux.arg("-S").arg(path),
        };
        tmux.args(["-f", "/dev/null"])
            .args(arguments)
            .env_remove("TMUX")
            .env_remove("TMUX_PANE")
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        tmux
    }

    fn open_plain(&self, spec: SessionSpec) -> Result<Session, HostError> {
        let mut process = match spec.command.as_deref() {
            Some([program, arguments @ ..]) => arguments
                .iter()
                .fold(PtyCommand::new(program), |process, argument| {
                    process.arg(argument)
                }),
            _ => PtyCommand::new(&self.shell),
        };
        for (name, value) in self.pane_environment() {
            process = match value {
                Some(value) => process.env(name, value),
                None => process.env_remove(name),
            };
        }
        process = process.env("TERM", "xterm-256color");
        if let Some(directory) = spec.directory {
            process = process.current_dir(directory);
        }
        let (pty, events) = Pty::spawn(process, spec.size)
            .map_err(|failure| HostError::Spawn(failure.to_string()))?;
        Ok(Session::new(Backend::Pty(pty), events))
    }

    fn open_in_tmux(&self, session: &str, spec: SessionSpec) -> Result<Session, HostError> {
        let shell = self.shell.to_string_lossy().into_owned();
        let mut tmux = TmuxCommand::new(session)
            .tmux_program(&self.tmux.program)
            .program(spec.command.unwrap_or_else(|| vec![shell]))
            .history_limit(spec.scrollback);
        tmux = match &self.tmux.socket {
            TmuxSocket::Name(name) => tmux.socket_name(name.clone()),
            TmuxSocket::Path(path) => tmux.socket_path(path),
        };
        // The name of the terminal is tmux's to set inside its sessions.
        for (name, value) in self.pane_environment() {
            tmux = match value {
                Some(value) => tmux.env(name, value),
                None => tmux.env_remove(name),
            };
        }
        if let Some(directory) = spec.directory {
            tmux = tmux.current_dir(directory);
        }
        let (tmux, events) = Tmux::spawn(tmux, spec.size).map_err(|failure| match failure {
            TmuxError::NotFound { .. } | TmuxError::Spawn { .. } => {
                HostError::Spawn(failure.to_string())
            }
            _ => HostError::Invalid(failure.to_string()),
        })?;
        Ok(Session::new(Backend::Tmux(tmux), events))
    }
}

impl Host for LocalHost {
    fn name(&self) -> String {
        std::fs::read_to_string("/proc/sys/kernel/hostname")
            .ok()
            .map(|name| name.trim().to_owned())
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| "localhost".to_owned())
    }

    fn capabilities(&self) -> Answer<'_, Capabilities> {
        Box::pin(async move {
            // Sessions are kept by tmux: without it nothing is taken up
            // again. The rest is not built yet for any host.
            let mut tmux = tokio::process::Command::new(&self.tmux.program);
            tmux.arg("-V")
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .kill_on_drop(true);
            let resume = matches!(
                timeout(TMUX_PATIENCE, tmux.status()).await,
                Ok(Ok(status)) if status.success()
            );
            Capabilities {
                resume,
                ..Capabilities::default()
            }
        })
    }

    fn open(&self, spec: SessionSpec) -> Result<Session, HostError> {
        if spec.command.as_ref().is_some_and(Vec::is_empty) {
            return Err(HostError::Invalid("the command is empty".to_owned()));
        }
        let mut spec = spec;
        // Without a directory a program starts at home.
        spec.directory = spec.directory.or_else(|| {
            std::env::var_os("HOME")
                .map(PathBuf::from)
                .filter(|home| home.is_dir())
        });
        match spec.session.clone() {
            Some(session) => self.open_in_tmux(&session, spec),
            None => self.open_plain(spec),
        }
    }

    fn sessions(&self) -> Answer<'_, Vec<String>> {
        Box::pin(async move {
            let mut tmux = self.tmux(&["list-sessions", "-F", "#{session_name}"]);
            let output = match timeout(TMUX_PATIENCE, tmux.output()).await {
                Ok(Ok(output)) if output.status.success() => output,
                // No server, no tmux: no sessions.
                _ => return Vec::new(),
            };
            let mut sessions: Vec<String> = String::from_utf8_lossy(&output.stdout)
                .lines()
                .filter(|name| !name.is_empty())
                .map(str::to_owned)
                .collect();
            sessions.sort();
            sessions
        })
    }

    fn end_session<'a>(&'a self, name: &'a str) -> Answer<'a, Result<(), HostError>> {
        Box::pin(async move {
            // The name goes into a tmux target: only a plain one may.
            check_session(name).map_err(|failure| HostError::Invalid(failure.to_string()))?;
            let target = format!("={name}");
            let mut tmux = self.tmux(&["kill-session", "-t", &target]);
            tmux.stdout(Stdio::null());
            // tmux says no when the session or the server is not there:
            // then it is gone already, which is what was asked for.
            match timeout(TMUX_PATIENCE, tmux.status()).await {
                Ok(_) => Ok(()),
                Err(_) => Err(HostError::Spawn("tmux did not answer in time".to_owned())),
            }
        })
    }
}
