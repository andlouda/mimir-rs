//! A program in a tmux session, driven through tmux's control mode.
//!
//! tmux keeps the session and its program alive while Mimir is away; it is
//! the persistence layer and nothing else. Mimir uses a tmux server of its
//! own (its own socket, no configuration file) with one session per pane and
//! one pane per session, and talks to it through `tmux -C`: tmux hands over
//! the raw output of the pane and takes input and sizes as commands.
//! History, selection and the mouse stay with Mimir.
//!
//! A consumer that does not read must not fill memory, neither here nor in
//! tmux. tmux does not slow the program down for a client that is behind;
//! it keeps the output. So this client lets tmux pause the pane for it:
//! once it is a second behind, tmux drops what it kept and sends nothing
//! more. When the consumer has taken everything that was waiting, the pane
//! is continued and the consumer's terminal is rebuilt from tmux's: a
//! reset, then history and screen as on entering a session that existed.
//! What the program wrote in between reaches the consumer only as far as
//! tmux's history and screen still show it.
//!
//! Pasted text goes to the program through a paste buffer of tmux and not
//! as keys, because of the paste marks: only tmux knows at all times whether
//! the program asked for them. The consumer's terminal has forgotten it
//! after coming back to a session and after its picture was rebuilt.
//!
//! What this module knows about control mode was measured in probe 5
//! (docs/PROBE-RESULTS.md) with `crates/mimir-term/tests/tmux_control.rs`.
//! Pausing and pasting were not part of the probe; they follow tmux's
//! manual.
//!
//! [`Tmux`] has the shape of [`crate::pty::Pty`], with the same events, sizes
//! and errors, so that a pane can use either.

use std::collections::{HashMap, VecDeque};
use std::ffi::{OsStr, OsString};
use std::future::pending;
use std::io;
use std::ops::Range;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock, PoisonError};
use std::time::Duration;

use mimir_proto::PaneMark;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::{Child, ChildStderr, ChildStdin, ChildStdout, Command};
use tokio::sync::{mpsc, oneshot, watch, OwnedMutexGuard};
use tokio::time::{sleep_until, timeout, Instant};

use crate::pty::{Exit, OutputPiece, PtyError, PtyEvent, PtySize};

/// Output chunks waiting for the consumer. Reading from tmux stops while the
/// queue is full, so a program that floods the terminal cannot fill memory
/// here. tmux does not hold the program back for that; it keeps what it
/// cannot hand over, and `PAUSE_AFTER` limits for how long.
const EVENT_QUEUE: usize = 64;
/// How many seconds this client may be behind before tmux stops keeping the
/// output of the pane for it. tmux counts in whole seconds. One is the
/// least, so what tmux holds for a consumer that does not read is what the
/// program writes in about a second, and a consumer has to stand still for
/// that long before its picture is rebuilt.
const PAUSE_AFTER: u32 = 1;
/// Writes waiting for the session.
const INPUT_QUEUE: usize = 64;
const READ_BUFFER: usize = 1 << 16;
/// Bytes of input in one `send-keys` command, as in probe 5.
const KEYS_PER_COMMAND: usize = 256;
/// The longest command line this client writes. A `send-keys` line with
/// `KEYS_PER_COMMAND` bytes is a little shorter, and the pieces of a paste
/// keep to the same length: longer lines were never tried on tmux.
const LINE_LIMIT: usize = 800;
/// No further command is put together while this many bytes of commands
/// wait to be written to tmux.
const COMMAND_BUFFER: usize = 1 << 14;
/// Nor while this many commands are without an answer. tmux answers a
/// command behind the output it has queued already, so a consumer that does
/// not read holds the answers back, and with them further input.
const MAX_UNANSWERED: usize = 128;
/// How long tmux gets to let a client into the session.
const START_PATIENCE: Duration = Duration::from_secs(30);
/// How long a client waits for tmux to speak first before it asks where it
/// is all the same.
const ASK_PATIENCE: Duration = Duration::from_secs(2);
/// How long tmux gets to take the input that is left and to end a client.
const LEAVE_PATIENCE: Duration = Duration::from_secs(5);
/// How long a client gets to end by itself once its pipes are closed.
const EXIT_PATIENCE: Duration = Duration::from_millis(300);
/// How long tmux gets to take what the clients wrote before they heard
/// that another client signs on.
const SETTLE: Duration = Duration::from_millis(30);
/// How often a new session is tried when the server went away under its
/// client, and how long the first pause before another try is; each later
/// pause is longer by as much.
const START_TRIES: u32 = 4;
const START_PAUSE: Duration = Duration::from_millis(150);

/// Whether tmux turned a client away because its server went away at that
/// moment. The words are tmux's own.
fn met_a_starting_server(reason: &str) -> bool {
    [
        "server exited unexpectedly",
        "no server running",
        "lost server",
    ]
    .iter()
    .any(|words| reason.contains(words))
}
/// After the client has ended: how long to wait for more of what it wrote,
/// and how much of it to take at most. What a client that has ended wrote
/// is in the pipe already, and a pipe does not hold much.
const DRAIN_IDLE: Duration = Duration::from_millis(50);
const DRAIN_LIMIT: usize = 1 << 20;
/// The longest line of tmux that is looked at as a whole. `%output` and the
/// answers of `capture-pane` can be far longer and are passed on in pieces.
const HEAD_LIMIT: usize = 512;
/// How much of an answer is kept when it is read as text.
const KEPT_TEXT: usize = 512;
/// More digits than the number of a pane has.
const PANE_NUMBER_LIMIT: usize = 16;
/// More bytes than tmux puts between the number of the pane and its output.
const OUTPUT_HEADER_LIMIT: usize = 64;
const MAX_SESSION_NAME: usize = 64;
/// A limit that still fits the C `int` tmux takes for numbers.
const MAX_HISTORY: usize = i32::MAX as usize;

const OUTPUT: &[u8] = b"%output %";
/// The form output has once tmux may pause it: the number of the pane, the
/// age of the output and a colon that stands alone come before the data.
const EXTENDED_OUTPUT: &[u8] = b"%extended-output %";
/// Empties screen and scrollback of the consumer's terminal and puts its
/// modes back to what a new terminal has.
const RESET: &[u8] = b"\x1bc";
/// Asks which session and pane this client is in.
const IDENTITY_QUERY: &[u8] = b"display-message -p '#{session_id} #{pane_id} #{session_name}'\n";
/// Asks for the paste buffers of the server, one per line with its size.
const BUFFER_QUERY: &[u8] = b"list-buffers -F '#{buffer_name} #{buffer_size}'\n";
/// A fixed script for `sh -c` that starts the words after it as a program.
const RUN_ARGUMENTS: &str = r#"exec "$0" "$@""#;

/// Runs the tmux client on another machine: in the directory `$1` if that
/// is named, outside any tmux the login may be in, and then the words
/// after it.
const REMOTE_CLIENT: &str =
    r#"unset TMUX TMUX_PANE; if [ -n "$1" ]; then cd -- "$1" || exit 125; fi; shift; exec "$@""#;

/// How a session is found or started: which tmux, which server, which
/// session, and what a new session runs.
#[derive(Debug, Clone)]
pub struct TmuxCommand {
    tmux: OsString,
    socket_name: String,
    socket_path: Option<PathBuf>,
    session: String,
    program: Option<Vec<String>>,
    current_dir: Option<PathBuf>,
    /// The session is only entered, and never made ([`TmuxCommand::only_enter`]).
    only_enter: bool,
    /// Changes to the environment in order: a value, or `None` to remove.
    env: Vec<(OsString, Option<OsString>)>,
    history_limit: usize,
    /// The words of a command that reaches another machine and runs what
    /// follows them there as one line for a shell. With it the session is
    /// on that machine.
    transport: Option<Vec<OsString>>,
    /// Variables the transport does not get from this process's
    /// environment.
    transport_withheld: Vec<&'static str>,
    /// What every client and every end of a session on this server keeps
    /// to: see [`ServerGate`].
    gate: Arc<ServerGate>,
}

impl TmuxCommand {
    /// The session `session` on Mimir's own tmux server: the program `tmux`
    /// and the socket of this instance (`mimir`, [`crate::instance`]), never the user's default server.
    ///
    /// The name may consist of ASCII letters, digits, dashes and underscores
    /// only; tmux reads other characters as something else in one place or
    /// another. `Tmux::spawn` refuses any other name.
    ///
    /// `gate` is the one of the server the session is on
    /// ([`ServerGate::local`], [`ServerGate::on_host`]). There is no
    /// command without one: a client that signs on past it can cost every
    /// session of the server.
    pub fn new(session: impl Into<String>, gate: Arc<ServerGate>) -> Self {
        Self {
            tmux: OsString::from("tmux"),
            socket_name: crate::instance::current().tmux_server(),
            socket_path: None,
            session: session.into(),
            program: None,
            current_dir: None,
            only_enter: false,
            env: Vec::new(),
            history_limit: 10_000,
            transport: None,
            transport_withheld: Vec::new(),
            gate,
        }
    }

    /// Puts the session on another machine: `transport` is a command that
    /// reaches it and runs its last argument there as a line for a shell,
    /// such as `ssh` with its options and the host. tmux, its socket and
    /// the directory of the session are then those of that machine. What
    /// is taken away from the environment here stays as it is there: it is
    /// another environment.
    pub fn via(mut self, transport: Vec<OsString>) -> Self {
        self.transport = Some(transport);
        self
    }

    /// Starts the transport without these variables of this process's
    /// environment, such as those that name the user's SSH agent for an
    /// `ssh` that may not ask it (`crate::ssh::AGENT_VARIABLES`).
    pub fn transport_withholds(mut self, names: &[&'static str]) -> Self {
        self.transport_withheld.extend_from_slice(names);
        self
    }

    /// The tmux to start instead of the `tmux` on the search path.
    pub fn tmux_program(mut self, program: impl AsRef<OsStr>) -> Self {
        self.tmux = program.as_ref().to_owned();
        self
    }

    /// The name of the server's socket in tmux's own directory (`tmux -L`).
    pub fn socket_name(mut self, name: impl Into<String>) -> Self {
        self.socket_name = name.into();
        self
    }

    /// The full path of the server's socket (`tmux -S`). Wins over the name.
    pub fn socket_path(mut self, path: impl AsRef<Path>) -> Self {
        self.socket_path = Some(path.as_ref().to_owned());
        self
    }

    /// What a new session runs: the program and its arguments. Without this
    /// it is tmux's default shell. A session that exists keeps its program.
    pub fn program(mut self, argv: Vec<String>) -> Self {
        self.program = Some(argv);
        self
    }

    /// Where the program of a new session starts. Without this it is the
    /// directory of this process.
    pub fn current_dir(mut self, directory: impl AsRef<Path>) -> Self {
        self.current_dir = Some(directory.as_ref().to_owned());
        self
    }

    /// Enters the session if it is there, and starts nothing if it is not.
    pub fn only_enter(mut self) -> Self {
        self.only_enter = true;
        self
    }

    /// Sets a variable for the program of a new session. The name has to be
    /// a plain one: letters, digits and underscores, no digit first.
    ///
    /// `TERM`, `TMUX` and `TMUX_PANE` are tmux's to set.
    pub fn env(mut self, key: impl AsRef<OsStr>, value: impl AsRef<OsStr>) -> Self {
        self.env
            .push((key.as_ref().to_owned(), Some(value.as_ref().to_owned())));
        self
    }

    /// Takes a variable out of the environment of the program of a new
    /// session. tmux keeps one environment for all sessions of its server,
    /// so the variable is gone for the sessions started later as well.
    pub fn env_remove(mut self, key: impl AsRef<OsStr>) -> Self {
        self.env.push((key.as_ref().to_owned(), None));
        self
    }

    /// How many rows of history tmux keeps for a new session, so that the
    /// grid can be filled again after coming back. The default is 10,000.
    pub fn history_limit(mut self, rows: usize) -> Self {
        self.history_limit = rows.min(MAX_HISTORY);
        self
    }

    /// Refuses everything tmux or a shell could read as something other
    /// than a name.
    fn check(&self) -> Result<(), TmuxError> {
        check_session(&self.session)?;
        let name = &self.socket_name;
        if self.socket_path.is_none() && (name.is_empty() || name.contains(['/', '\0'])) {
            return Err(TmuxError::InvalidSocket { name: name.clone() });
        }
        if self.program.as_ref().is_some_and(Vec::is_empty) {
            return Err(TmuxError::EmptyProgram);
        }
        match self.env.iter().find(|(name, _)| !is_variable_name(name)) {
            Some((name, _)) => Err(TmuxError::InvalidVariable {
                name: name.to_string_lossy().into_owned(),
            }),
            None => Ok(()),
        }
    }

    /// Whether a new session has a place to start in.
    fn has_directory(&self) -> bool {
        // A directory on another machine cannot be looked at from here.
        self.transport.is_some()
            || self
                .current_dir
                .as_ref()
                .is_none_or(|directory| directory.is_dir())
    }

    /// Whether the program that is to be started is there: tmux, or with a
    /// transport the program that reaches the other machine. A program
    /// without a directory in its name is looked for where the system
    /// looks for programs.
    fn find_program(&self) -> Result<(), TmuxError> {
        let program: &OsStr = match &self.transport {
            Some(transport) => transport
                .first()
                .map_or(OsStr::new(""), OsString::as_os_str),
            None => &self.tmux,
        };
        let named = Path::new(program);
        let found = if named.components().count() > 1 {
            named.is_file()
        } else {
            std::env::var_os("PATH").is_some_and(|paths| {
                std::env::split_paths(&paths).any(|directory| directory.join(named).is_file())
            })
        };
        if found {
            Ok(())
        } else {
            Err(TmuxError::NotFound {
                program: program.to_string_lossy().into_owned(),
            })
        }
    }

    /// The changes to the environment with the last word on every variable.
    fn environment(&self) -> Vec<(&OsString, Option<&OsString>)> {
        let mut changes: Vec<(&OsString, Option<&OsString>)> = Vec::new();
        for (name, value) in &self.env {
            changes.retain(|(known, _)| *known != name);
            changes.push((name, value.as_ref()));
        }
        changes
    }

    /// How many commands `client` gives tmux to start with.
    fn start_commands(&self, start: Start) -> usize {
        match start {
            Start::Attach => 1,
            Start::Create => {
                let environment = self.environment();
                let removed = environment.iter().filter(|(_, value)| value.is_none());
                // The three settings and the new session.
                4 + removed.count()
            }
        }
    }

    /// The tmux client that starts the session or enters it.
    ///
    /// Everything that comes from outside is an argument of its own for the
    /// process, never part of a command line that tmux or a shell takes
    /// apart, with one exception that `argument` takes care of.
    fn client(&self, start: Start, size: PtySize) -> Command {
        let mut command = Command::new(&self.tmux);
        match &self.socket_path {
            Some(path) => command.arg("-S").arg(path),
            None => command.arg("-L").arg(&self.socket_name),
        };
        // No configuration file, so that the user's settings stay out of
        // Mimir's server, and UTF-8 whatever the locale says.
        command.args(["-f", "/dev/null", "-u", "-C"]);
        let environment = self.environment();
        match start {
            Start::Attach => {
                // `=`: this session and no other whose name starts like it.
                command.args(["attach-session", "-t"]);
                command.arg(format!("={}", self.session));
            }
            Start::Create => {
                // A new window gets the history limit that is set at that
                // moment, so the limit comes first (probe 5).
                command.args(["set-option", "-g", "history-limit"]);
                command.arg(self.history_limit.to_string());
                // tmux only keeps the session; it shows and handles nothing.
                command.args([";", "set-option", "-g", "status", "off"]);
                command.args([";", "set-option", "-g", "mouse", "off", ";"]);
                for (name, _) in environment.iter().filter(|(_, value)| value.is_none()) {
                    command.args(["set-environment", "-g", "-u"]);
                    command.arg(name).arg(";");
                }
                command.args(["new-session", "-s", self.session.as_str(), "-x"]);
                command.arg(size.columns.to_string());
                command.arg("-y").arg(size.rows.to_string());
                for (name, value) in &environment {
                    if let Some(value) = value {
                        let mut assignment = name.as_bytes().to_vec();
                        assignment.push(b'=');
                        assignment.extend_from_slice(value.as_bytes());
                        command.arg("-e").arg(argument(&assignment));
                    }
                }
                if let Some(program) = &self.program {
                    if program.len() == 1 {
                        // tmux hands a single word to a shell as a command
                        // line and starts several words as they are. With
                        // this script in front the word is never read by a
                        // shell.
                        command.args(["/bin/sh", "-c", RUN_ARGUMENTS]);
                    } else if program.first().is_some_and(|word| word.starts_with('-')) {
                        command.arg("--");
                    }
                    for word in program {
                        command.arg(argument(word.as_bytes()));
                    }
                }
                // A new session starts where its client is.
                if let Some(directory) = &self.current_dir {
                    command.current_dir(directory);
                }
            }
        }
        // Mimir may run inside a tmux of the user's. This client has nothing
        // to do with that one.
        command.env_remove("TMUX").env_remove("TMUX_PANE");
        // A server that this client starts takes over its environment.
        for (name, _) in environment.iter().filter(|(_, value)| value.is_none()) {
            command.env_remove(name);
        }
        let mut command = match &self.transport {
            None => command,
            Some(transport) => self.over(transport, &command, start),
        };
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            // If the runtime goes down, only the client goes with it.
            .kill_on_drop(true);
        command
    }

    /// The same client on another machine: the words of the local command
    /// become one line for the shell there, each word quoted, run by
    /// `/bin/sh` whatever the login shell is.
    fn over(&self, transport: &[OsString], local: &Command, start: Start) -> Command {
        let local = local.as_std();
        // A new session starts in its directory, which is one of that
        // machine.
        let directory = match (start, &self.current_dir) {
            (Start::Create, Some(directory)) => directory.to_string_lossy().into_owned(),
            _ => String::new(),
        };
        let mut words = vec![
            directory,
            local.get_program().to_string_lossy().into_owned(),
        ];
        words.extend(
            local
                .get_args()
                .map(|argument| argument.to_string_lossy().into_owned()),
        );
        let words: Vec<&str> = words.iter().map(String::as_str).collect();
        // A word that cannot be handed over makes a line that fails at
        // once, never one that leaves the shell of the host reading what
        // is meant for tmux.
        let line = crate::ssh::remote_command(REMOTE_CLIENT, &words)
            .unwrap_or_else(|_| "exit 126".to_owned());
        let mut command = Command::new(transport.first().cloned().unwrap_or_default());
        command.args(transport.iter().skip(1)).arg(line);
        for name in &self.transport_withheld {
            command.env_remove(name);
        }
        command
    }
}

/// Why `Tmux::spawn` did not even try to reach the session.
#[derive(Debug, thiserror::Error)]
pub enum TmuxError {
    #[error("invalid tmux session name {name:?}: {reason}")]
    InvalidSession { name: String, reason: &'static str },
    #[error("invalid tmux socket name {name:?}")]
    InvalidSocket { name: String },
    #[error("invalid name of an environment variable: {name:?}")]
    InvalidVariable { name: String },
    #[error("the program of the session has no name")]
    EmptyProgram,
    #[error("tmux is not installed: {program} was not found")]
    NotFound { program: String },
    #[error("cannot start {program}: {source}")]
    Spawn {
        program: String,
        #[source]
        source: io::Error,
    },
}

/// Why `Tmux::paste` did not take a text.
#[derive(Debug, thiserror::Error)]
pub enum PasteError {
    /// The text has something in it that tmux cannot carry or that must not
    /// reach a program as pasted text. The caller is expected to have
    /// removed it.
    #[error("the text cannot be pasted: {0}")]
    Refused(&'static str),
    /// The session did not take it: `PtyError::Busy` or `PtyError::Closed`,
    /// as for `Tmux::try_write`.
    #[error(transparent)]
    Session(PtyError),
}

/// A tmux session with a program in it, as its control mode client.
///
/// The events are those of a PTY and end with `PtyEvent::Exited`, so that a
/// consumer written for `Pty` works unchanged. tmux does not say how a
/// program ended, and after a detach it has not ended at all, so the event
/// carries `Exit::Unknown` whenever the session is over or was left: the
/// program ended by itself, the session was killed, the handle was
/// detached or dropped. It carries `Exit::Lost` when nothing says that the
/// session is over: it could not be entered, tmux said something that
/// makes no sense, or the client ended without tmux sending it away, as
/// it does when the connection to a host breaks. One line of output says
/// why first.
///
/// The output is what the program wrote, byte for byte, as long as the
/// consumer keeps up. A consumer that stands still for about a second while
/// the program writes gets, once it reads again, a reset of its terminal
/// (`ESC c`) and then history and screen as tmux has them, instead of the
/// output it did not take.
///
/// Dropping the handle is the same as `detach`.
pub struct Tmux {
    input: mpsc::Sender<Input>,
    size: watch::Sender<PtySize>,
    /// Carries the wish to end the session. Dropped without a word it says
    /// that the owner has left.
    end: oneshot::Sender<()>,
    /// Set by the client once tmux has taken the line that ends the
    /// session and has then ended the client itself: see
    /// [`Tmux::kill_witness`].
    killed: Arc<AtomicBool>,
    /// What this client entered, once tmux has said it.
    entered: watch::Receiver<Option<Entered>>,
}

/// The session a client has entered, in tmux's own words to that client.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Entered {
    /// The number in tmux's id of the session.
    pub(crate) session: u32,
    /// This client made the session. `false`: it was there already.
    pub(crate) created: bool,
}

impl Tmux {
    /// Attaches to the session, creating it if it does not exist. Must be
    /// called inside a tokio runtime; the events arrive from a task of that
    /// runtime.
    ///
    /// For a session that existed, the first output is what rebuilds its
    /// history, screen and cursor in an empty terminal of the given size;
    /// then follows what the program writes from that moment on. For a new
    /// session there is only what the program writes.
    ///
    /// Only what can be told at once is an error here: a name tmux would
    /// misread, or no tmux. What goes wrong later ends the events.
    pub fn spawn(
        command: TmuxCommand,
        size: PtySize,
    ) -> Result<(Self, mpsc::Receiver<PtyEvent>), TmuxError> {
        command.check()?;
        // Creating comes first: it also starts the server, and it fails
        // without touching the session if that is there already. Without
        // its directory no session can start, but one that exists can still
        // be entered.
        let start = if command.has_directory() && !command.only_enter {
            Start::Create
        } else {
            Start::Attach
        };
        // The client waits for its turn to sign on (see `ServerGate`); here it
        // is only made sure that the program to start is there at all.
        command.find_program()?;

        let (events, events_receiver) = mpsc::channel(EVENT_QUEUE);
        let (input, input_receiver) = mpsc::channel(INPUT_QUEUE);
        let (size_sender, size_receiver) = watch::channel(size);
        let (end, end_receiver) = oneshot::channel();
        let killed = Arc::new(AtomicBool::new(false));
        let (says_entered, entered) = watch::channel(None);
        let links = Links {
            input: input_receiver,
            size: size_receiver,
            end: end_receiver,
            events,
            wish: None,
            turn: None,
            killed: Arc::clone(&killed),
            entered: says_entered,
        };
        tokio::spawn(run(command, start, size, links));
        Ok((
            Self {
                input,
                size: size_sender,
                end,
                killed,
                entered,
            },
            events_receiver,
        ))
    }

    /// The witness of [`Tmux::kill`], to be taken before it: `true` once
    /// this client has written tmux the line that ends its session by
    /// tmux's own id of it (never by its name, which another program can
    /// change) and tmux has then ended the client, before the events of
    /// this session end. `false` where the line could not be written or
    /// tmux did not end the client in time: then nobody knows whether the
    /// session is over (finding IK3-3 of the third review of the record of
    /// the isolated panes).
    pub(crate) fn kill_witness(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.killed)
    }

    /// What this client entered: `None` until tmux has said it, and for good
    /// if the other end is gone before. The one word that tells a session
    /// that was made for this pane from one that was there: what tmux lists
    /// under a name before or after can be another session's (finding M6 of
    /// the review of 27 December 2026).
    pub(crate) fn entered(&self) -> watch::Receiver<Option<Entered>> {
        self.entered.clone()
    }

    /// Sends input to the program. Waits while too much input is queued
    /// already.
    pub async fn write(&self, bytes: Vec<u8>) -> Result<(), PtyError> {
        let input = Input::Keys(bytes);
        self.input.send(input).await.map_err(|_| PtyError::Closed)
    }

    /// Like `write`, but never waits: if too much input is queued already,
    /// the bytes are refused with `PtyError::Busy`.
    pub fn try_write(&self, bytes: Vec<u8>) -> Result<(), PtyError> {
        self.queue(Input::Keys(bytes))
    }

    /// Hands text to the program as pasted text. tmux puts it between the
    /// paste marks (`ESC [ 200 ~` and `ESC [ 201 ~`) if and only if the
    /// program asked for them. tmux knows that also after this client came
    /// back to a session or had its pane rebuilt, when the consumer's
    /// terminal does not.
    ///
    /// Never waits, and keeps its place among the writes before and after
    /// it. The program gets the text whole or not at all; which of the two,
    /// the caller does not learn.
    ///
    /// The text has to be what `mimir_term::encode_paste` leaves: UTF-8
    /// without control characters other than tab and carriage return. Any
    /// other text is refused; nothing of it is sent. An empty text is taken
    /// and sends nothing.
    pub fn paste(&self, text: Vec<u8>) -> Result<(), PasteError> {
        let text = pasteable(text)?;
        if text.is_empty() {
            return Ok(());
        }
        self.queue(Input::Paste(text)).map_err(PasteError::Session)
    }

    /// Whether the queue of `try_write` and `paste` is empty. While the way
    /// to tmux stalls it is not: the session stops taking from it once too
    /// many commands are without an answer.
    pub(crate) fn input_drained(&self) -> bool {
        self.input.capacity() == self.input.max_capacity()
    }

    fn queue(&self, input: Input) -> Result<(), PtyError> {
        self.input.try_send(input).map_err(|error| match error {
            mpsc::error::TrySendError::Full(_) => PtyError::Busy,
            mpsc::error::TrySendError::Closed(_) => PtyError::Closed,
        })
    }

    /// Tells tmux the new size of the terminal. Never waits; of several
    /// sizes in quick succession the last one counts. tmux gets a size
    /// before input that was sent after it. It resizes its own grid at once
    /// and the terminal of the program up to a quarter of a second later.
    pub fn resize(&self, size: PtySize) -> Result<(), PtyError> {
        self.size.send(size).map_err(|_| PtyError::Closed)
    }

    /// Leaves the session; the program keeps running. Input that was handed
    /// over before still goes to the program, as far as tmux takes it within
    /// a few seconds.
    pub fn detach(self) {}

    /// Ends the session: tmux closes the terminal of the program, which gets
    /// a hangup. Input that is still waiting is dropped.
    pub fn kill(self) {
        let _ = self.end.send(());
    }
}

/// Which of the two ways into a session a client takes.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Start {
    Create,
    Attach,
}

/// What the owner wants once it has let go of the handle.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Wish {
    Detach,
    Kill,
}

/// What the owner hands over for the program. It goes to tmux in the order
/// it was handed over.
enum Input {
    /// Bytes as a keyboard sends them.
    Keys(Vec<u8>),
    /// Text for the program to take as pasted, checked by `pasteable`.
    Paste(String),
}

impl Input {
    /// Whether all of it is with tmux once `sent` bytes of it are in
    /// commands. A paste is not: it stays in hand until tmux has been told
    /// what to do with its buffer, and makes room for the next input then.
    fn is_done(&self, sent: usize) -> bool {
        matches!(self, Self::Keys(bytes) if sent == bytes.len())
    }
}

/// The ends of the channels that the session task holds.
struct Links {
    input: mpsc::Receiver<Input>,
    size: watch::Receiver<PtySize>,
    end: oneshot::Receiver<()>,
    events: mpsc::Sender<PtyEvent>,
    /// `None` as long as the owner holds the handle.
    wish: Option<Wish>,
    /// Held while this client signs on, until tmux has named its session:
    /// see [`ServerGate`].
    turn: Option<Turn>,
    /// See [`Tmux::kill_witness`].
    killed: Arc<AtomicBool>,
    /// See [`Tmux::entered`].
    entered: watch::Sender<Option<Entered>>,
}

/// What the clients this program has on one tmux server share, and what
/// every end of a session there keeps to.
///
/// tmux can crash when it tells a control client something at the moment
/// that client is still signing on: between saying that it is a control
/// client and being set up as one. Every session of the server ends with
/// such a crash (probe 10; seen with tmux 3.3a, read in the source up to
/// 3.6). Not all news is told to a client that is in no session yet. What
/// is: a session was made, has ended or was renamed, a client has left,
/// and from tmux 3.4 on a paste buffer was set or deleted. News about
/// sizes and about the names of windows is not. Ending a session while a
/// client signs on was measured on 23 December 2026 with tmux 3.3a: about
/// one start in ten lost the server.
///
/// Mimir causes such news itself, so one of its clients can hit another
/// that is just signing on: two panes that are opened at once, a pane
/// that is closed while another comes back, a session that is ended from
/// the list while a pane is opened, a paste into one pane while another
/// is opened. So the clients of one server keep out of each other's way:
///
/// - One client at a time signs on or ends, and no session is ended
///   otherwise while one signs on ([`Turn`], [`ServerGate::ending`]): no
///   session is made or ended and no client leaves while another signs
///   on. A turn to sign on is held from just before the client starts
///   until tmux has named its session, or the client has failed or ended;
///   that takes at most the patience of the gate, so that a client that
///   hangs cannot hold back every end for good. Signing on excludes
///   signing on too: a session that is made is news as well.
/// - While one signs on, no other client writes anything to the server,
///   so none sets a paste buffer. What they have to say waits a moment.
///   (This part cannot be tried with tmux 3.3a, which has no news about
///   paste buffers.)
///
/// There is one gate per server in this program, whichever host value
/// asks for it: a host that is made anew for a changed profile still
/// shares the gate with the sessions the one before it opened. What
/// happens to the server from elsewhere at that moment is not Mimir's to
/// hold back: a program that ends by itself and takes its session with
/// it, or a client another program starts.
pub struct ServerGate {
    turn: Arc<tokio::sync::Mutex<()>>,
    /// Whether a client is signing on right now.
    signing_on: watch::Sender<bool>,
    /// How long a client that signs on gets until tmux has named its
    /// session; it gives the turn back then at the latest.
    patience: Duration,
}

impl std::fmt::Debug for ServerGate {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ServerGate")
            .field("signing_on", &*self.signing_on.borrow())
            .field("patience", &self.patience)
            .finish_non_exhaustive()
    }
}

impl ServerGate {
    /// The gate of Mimir's tmux server on this machine at that socket.
    pub fn local(socket: &crate::core::TmuxSocket) -> Arc<Self> {
        let key = match socket {
            crate::core::TmuxSocket::Name(name) => format!("local\0name\0{name}"),
            crate::core::TmuxSocket::Path(path) => format!("local\0path\0{path:?}"),
        };
        Self::of(key)
    }

    /// The gate of Mimir's tmux server (`tmux -L mimir`) of the user `user`
    /// on the host `host`. Whatever way leads there (which of the shared
    /// connections, which jump host, which profile), it is one server and
    /// one gate. Two names for one machine are two gates: that cannot be
    /// told from here.
    pub fn on_host(user: &str, host: &str, port: u16) -> Arc<Self> {
        let server = crate::instance::current().tmux_server();
        Self::of(format!("ssh\0{user}\0{host}\0{port}\0{server}"))
    }

    /// One gate per server for the whole program.
    fn of(key: String) -> Arc<Self> {
        static GATES: OnceLock<std::sync::Mutex<HashMap<String, Arc<ServerGate>>>> =
            OnceLock::new();
        let mut gates = GATES
            .get_or_init(Default::default)
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let gate = gates
            .entry(key)
            .or_insert_with(|| Self::with_patience(START_PATIENCE));
        Arc::clone(gate)
    }

    /// A gate of its own, shared with nobody: for tests that need a server
    /// that no other test knows of, or a shorter patience.
    fn with_patience(patience: Duration) -> Arc<Self> {
        Arc::new(Self {
            turn: Arc::default(),
            signing_on: watch::channel(false).0,
            patience,
        })
    }

    /// Waits until no client of this program signs on to the server or
    /// ends there, and keeps every other one from starting until the
    /// answer is dropped. Whoever ends a session or the server holds it
    /// from before the command goes out until tmux has answered it (or a
    /// short time has passed), and does not wait on another client of the
    /// server meanwhile.
    pub async fn ending(self: &Arc<Self>) -> Ending {
        Ending {
            _turn: Turn::take(self, false).await,
        }
    }
}

/// The turn of one who ends a session: see [`ServerGate::ending`].
#[must_use = "the turn is over when it is dropped"]
pub struct Ending {
    _turn: Turn,
}

/// The turn to sign on to a server or to end a client there. While it is
/// held nobody else of this program does either.
struct Turn {
    gate: Arc<ServerGate>,
    /// Whether this turn is one to sign on: then the others are silent
    /// until it is given back.
    signs_on: bool,
    _held: OwnedMutexGuard<()>,
}

impl Turn {
    /// Waits for the turn. One that signs on also tells the other clients
    /// to be silent and gives tmux a moment to take what they wrote before
    /// they heard.
    async fn take(gate: &Arc<ServerGate>, signs_on: bool) -> Self {
        let held = Arc::clone(&gate.turn).lock_owned().await;
        let turn = Self {
            gate: Arc::clone(gate),
            signs_on,
            _held: held,
        };
        if signs_on {
            gate.signing_on.send_replace(true);
            tokio::time::sleep(SETTLE).await;
        }
        turn
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        if self.signs_on {
            self.gate.signing_on.send_replace(false);
        }
    }
}

/// Starts a client when it is its turn, and works with it until it has
/// ended.
async fn begin(command: &TmuxCommand, start: Start, size: PtySize, links: &mut Links) -> Served {
    links.turn = Some(Turn::take(&command.gate, true).await);
    let served = match Client::start(command, start, size) {
        Ok(client) => serve(command, client, start, size, links).await,
        Err(error) => Served::NotStarted(error.to_string()),
    };
    links.turn = None;
    served
}

/// A running tmux client in control mode and its three pipes.
struct Client {
    child: Child,
    stdin: ChildStdin,
    stdout: ChildStdout,
    stderr: ChildStderr,
}

impl Client {
    fn start(command: &TmuxCommand, start: Start, size: PtySize) -> Result<Self, TmuxError> {
        let failed = |source: io::Error| {
            let program = command.tmux.to_string_lossy().into_owned();
            match source.kind() {
                io::ErrorKind::NotFound => TmuxError::NotFound { program },
                _ => TmuxError::Spawn { program, source },
            }
        };
        let mut child = crate::spawn::start(&mut command.client(start, size)).map_err(&failed)?;
        match (child.stdin.take(), child.stdout.take(), child.stderr.take()) {
            (Some(stdin), Some(stdout), Some(stderr)) => Ok(Self {
                child,
                stdin,
                stdout,
                stderr,
            }),
            _ => Err(failed(io::Error::other("tmux has no pipes"))),
        }
    }
}

/// How the work with one client ended.
enum Served {
    /// The session was entered, and it has ended or was left.
    Over,
    /// The session was entered, and the client ended without tmux having
    /// sent it away: the way to the session is gone, the session is not.
    Cut,
    /// This client did not get into the session.
    NotStarted(String),
    /// tmux said something in the session that makes no sense here.
    Confused(String),
    /// Nobody takes the events any more.
    Unheard,
}

/// Why the loop over one client ended.
enum End {
    /// The client ended by itself: the session is over, or tmux is.
    Gone,
    Kill(Identity),
    Detach,
    Failed(String),
    /// The owner stopped reading the events.
    Unheard,
}

async fn run(command: TmuxCommand, start: Start, size: PtySize, mut links: Links) {
    let mut failures = Vec::new();
    if start == Start::Attach {
        // Only a missing directory makes `Tmux::spawn` skip the new session.
        if let Some(directory) = &command.current_dir {
            failures.push(format!("{} is not a directory", directory.display()));
        }
    }
    let mut served = begin(&command, start, size, &mut links).await;
    let mut tries = 1;
    let served = loop {
        let reason = match (start, served) {
            (Start::Create, Served::NotStarted(reason)) => reason,
            (_, served) => break served,
        };
        if links.wish == Some(Wish::Detach) {
            // The owner has left; there is nothing to leave running.
            break Served::Over;
        }
        // The server went away under this client: something told it news
        // while the client signed on (see `ServerGate`; the turns keep the
        // clients of this program apart, not those of another). The
        // session is not there, and after a moment a server takes it.
        if tries < START_TRIES && met_a_starting_server(&reason) && links.wish.is_none() {
            tokio::time::sleep(START_PAUSE * tries).await;
            tries += 1;
            served = begin(&command, Start::Create, size, &mut links).await;
            continue;
        }
        failures.push(reason);
        // Most of the time the session is there already.
        break begin(&command, Start::Attach, size, &mut links).await;
    };
    let trouble = match served {
        Served::Over => None,
        Served::Cut => {
            let how = if command.transport.is_some() {
                "the connection to it ended"
            } else {
                "its client ended"
            };
            Some(format!(
                "\r\nlost the tmux session: {how}; the session may run on\r\n"
            ))
        }
        Served::NotStarted(reason) => {
            failures.push(reason);
            let reasons = failures.join("; ");
            Some(format!("cannot start the tmux session: {reasons}\r\n"))
        }
        Served::Confused(reason) => Some(format!("\r\nlost the tmux session: {reason}\r\n")),
        Served::Unheard => return,
    };
    // With trouble, nothing says that the session is over.
    let exit = match trouble {
        Some(_) => Exit::Lost,
        None => Exit::Unknown,
    };
    if let Some(trouble) = trouble {
        // The consumer only has output to learn from why its pane is empty.
        // An owner that has let go does not read it.
        let told = PtyEvent::Output(trouble.into_bytes());
        if links.wish.is_none() && links.events.send(told).await.is_err() {
            return;
        }
    }
    let _ = links.events.send(PtyEvent::Exited(exit)).await;
}

/// Works with one client until it has ended, whichever side ends it.
async fn serve(
    command: &TmuxCommand,
    client: Client,
    start: Start,
    size: PtySize,
    links: &mut Links,
) -> Served {
    let Client {
        mut child,
        mut stdin,
        mut stdout,
        mut stderr,
    } = client;
    let live = start == Start::Create;
    let mut stream = Stream::new(&command.session, live, command.start_commands(start));
    let mut buffer = vec![0; READ_BUFFER];
    let mut note = [0u8; 256];
    // What tmux wrote to its standard error, as far as it is kept.
    let mut complaint: Vec<u8> = Vec::new();
    let mut complaining = true;
    // Output of the pane that is not in the event queue yet.
    let mut outgoing: Vec<u8> = Vec::new();
    // Command lines that are not written to tmux yet, from `written` on.
    let mut commands: Vec<u8> = Vec::new();
    let mut written = 0;
    let mut stdin_open = true;
    // The input in hand: accepted, but not in commands yet from `sent` on.
    let mut current = Input::Keys(Vec::new());
    let mut sent = 0;
    // A paste whose pieces are all in commands waits here, with its length,
    // for tmux to say what its buffer holds.
    let mut checking: Option<usize> = None;
    let mut input_open = true;
    let mut size_open = true;
    // The size tmux knows of. A new session was started with one.
    let mut told_size = (start == Start::Create).then_some(size);
    // The first thing tmux is told in the session: how long it may keep
    // output for this client.
    let mut pacing_due = true;
    // A session that existed has to be shown before its output makes sense,
    // and so has a pane that was paused before it gives output again.
    let mut seed_due = start == Start::Attach;
    // The turn of this client is given back at this time at the latest.
    let start_deadline = Instant::now() + command.gate.patience;
    let ask_deadline = Instant::now() + ASK_PATIENCE;
    let mut leave_deadline: Option<Instant> = None;
    let server = Arc::clone(&command.gate);
    let mut silence = server.signing_on.subscribe();
    let mut silence_open = true;

    let end = loop {
        if let Some(reason) = stream.failure.take() {
            break End::Failed(reason);
        }
        if links.wish.is_some() {
            // An owner that has let go takes no more output.
            outgoing.clear();
        }
        // The wish to end waits until tmux has named the session: before
        // that there is nothing to kill, and nothing left half started.
        let identity = stream.identity;
        if let Some(identity) = identity {
            // tmux has named the session: this client has signed on, and
            // the others may speak again.
            links.turn = None;
            links.entered.send_if_modified(|entered| {
                let news = entered.is_none();
                entered.get_or_insert(Entered {
                    session: identity.session,
                    created: start == Start::Create,
                });
                news
            });
        }
        // While another client signs on, this one writes nothing.
        let may_write = links.turn.is_some() || !*silence.borrow();
        match (identity, links.wish) {
            (None, _) => {
                let now = Instant::now();
                if now >= start_deadline {
                    break End::Failed("tmux did not answer in time".to_owned());
                }
                if now >= ask_deadline {
                    stream.ask_unprompted();
                }
            }
            (Some(identity), Some(Wish::Kill)) => break End::Kill(identity),
            (Some(_), Some(Wish::Detach)) => {
                // What the owner handed over before it left still goes to
                // the program. tmux has taken it when it has answered.
                let deadline =
                    *leave_deadline.get_or_insert_with(|| Instant::now() + LEAVE_PATIENCE);
                let flushed = !input_open
                    && current.is_done(sent)
                    && written == commands.len()
                    && stream.unanswered() == 0;
                if flushed || !stdin_open || Instant::now() >= deadline {
                    break End::Detach;
                }
            }
            (Some(_), None) => {}
        }

        if stream.wants_identity() {
            commands.extend_from_slice(IDENTITY_QUERY);
            stream.expect(Reply::Identity);
        }
        if let Some(identity) = identity {
            while commands.len() - written < COMMAND_BUFFER && stream.unanswered() < MAX_UNANSWERED
            {
                // The size is looked at before every piece of input, so a
                // size is on its way to tmux before input sent after it.
                let wanted = *links.size.borrow_and_update();
                if pacing_due {
                    commands.extend_from_slice(pacing_command().as_bytes());
                    stream.expect(Reply::Pacing);
                    pacing_due = false;
                } else if told_size != Some(wanted) {
                    refresh_size(&mut commands, wanted);
                    stream.expect(Reply::Ignored);
                    told_size = Some(wanted);
                } else if seed_due && links.wish.is_none() {
                    // A paused pane is continued on the same command line:
                    // tmux reads no output of the program between the
                    // commands of one line, so none falls between the
                    // continue and what rebuilds the pane.
                    if stream.resume() {
                        commands.extend_from_slice(continue_command(identity.pane).as_bytes());
                    }
                    commands.extend_from_slice(seed_query(identity.pane).as_bytes());
                    for reply in SEED_REPLIES {
                        stream.expect(reply);
                    }
                    seed_due = false;
                } else if let Some(length) = checking {
                    // The buffer is pasted only if it holds the text and
                    // nothing else. It goes in any case, on a line of its
                    // own: a command that fails stops the rest of its line.
                    let Some(whole) = stream.buffer_is_whole(length) else {
                        break;
                    };
                    if whole {
                        paste_buffer(&mut commands, &stream.buffer, identity.pane);
                        stream.expect(Reply::Ignored);
                    }
                    delete_buffer(&mut commands, &stream.buffer);
                    stream.expect(Reply::Ignored);
                    checking = None;
                    current = Input::Keys(Vec::new());
                    sent = 0;
                } else {
                    match &current {
                        Input::Keys(bytes) if sent < bytes.len() => {
                            let end = bytes.len().min(sent + KEYS_PER_COMMAND);
                            send_keys(&mut commands, identity.pane, &bytes[sent..end]);
                            stream.expect(Reply::Ignored);
                            sent = end;
                        }
                        Input::Keys(_) => break,
                        Input::Paste(text) if sent < text.len() => {
                            // The first piece replaces what the buffer
                            // held, the others are added to it.
                            let piece = &text[sent..];
                            sent += set_buffer(&mut commands, &stream.buffer, piece, sent > 0);
                            stream.expect(Reply::PastePiece);
                        }
                        Input::Paste(text) => {
                            commands.extend_from_slice(BUFFER_QUERY);
                            stream.expect(Reply::BufferSize);
                            checking = Some(text.len());
                        }
                    }
                }
            }
        }

        // Leaving begins when the start is over, so only one of them runs.
        let deadline = match identity {
            None if stream.heard => Some(start_deadline),
            None => Some(ask_deadline.min(start_deadline)),
            Some(_) => leave_deadline,
        };
        let alarm = async {
            match deadline {
                Some(deadline) => sleep_until(deadline).await,
                None => pending().await,
            }
        };
        // In this order, not at random: the wish to end gets through
        // whatever else is going on, and input gets through while output
        // floods. Output is only read while there is room for it.
        tokio::select! {
            biased;
            wish = &mut links.end, if links.wish.is_none() => {
                links.wish = Some(match wish {
                    Ok(()) => Wish::Kill,
                    // The handle was dropped.
                    Err(_) => Wish::Detach,
                });
            }
            _ = child.wait() => break End::Gone,
            () = alarm => {}
            changed = links.size.changed(), if size_open => size_open = changed.is_ok(),
            // Only to look again at whether this client may write.
            changed = silence.changed(), if silence_open => silence_open = changed.is_ok(),
            result = stdin.write(&commands[written..]),
                if stdin_open && may_write && written < commands.len() =>
            {
                match result {
                    Ok(count) if count > 0 => written += count,
                    // tmux is going away; the end of its output follows.
                    _ => {
                        stdin_open = false;
                        written = commands.len();
                    }
                }
                if written == commands.len() {
                    commands.clear();
                    written = 0;
                }
            }
            next = links.input.recv(),
                if input_open && identity.is_some() && current.is_done(sent) =>
            {
                match next {
                    Some(input) => {
                        current = input;
                        sent = 0;
                    }
                    None => input_open = false,
                }
            }
            permit = links.events.reserve(), if !outgoing.is_empty() => match permit {
                Ok(permit) => permit.send(stream.event(std::mem::take(&mut outgoing))),
                Err(_) => break End::Unheard,
            },
            // A paused pane stays paused while the consumer does not read.
            // All places of the queue being free says that it has taken
            // everything there was; the places themselves are not needed.
            places = links.events.reserve_many(EVENT_QUEUE),
                if stream.is_paused()
                    && !seed_due
                    && links.wish.is_none()
                    && outgoing.is_empty() =>
            {
                match places {
                    Ok(_) => seed_due = true,
                    Err(_) => break End::Unheard,
                }
            }
            read = stdout.read(&mut buffer), if outgoing.is_empty() => match read {
                Ok(count) if count > 0 => stream.feed(&buffer[..count], &mut outgoing),
                // End of file: the client has ended.
                _ => break End::Gone,
            },
            read = stderr.read(&mut note), if complaining => match read {
                Ok(count) if count > 0 => keep(&mut complaint, &note[..count]),
                _ => complaining = false,
            },
        }
    };

    // A client that ends is news for every other client of the server. It
    // ends when no client is signing on, and none signs on until it has
    // gone. A client that has ended by itself is past that.
    let _turn = match (links.turn.take(), &end) {
        (Some(own), _) => Some(own),
        (None, End::Gone) => None,
        (None, _) => Some(Turn::take(&server, false).await),
    };

    // A paste that did not get to its end may have left its buffer on the
    // server, and buffers belong to the server, not to the session.
    let unfinished_paste = matches!(current, Input::Paste(_));
    if unfinished_paste && stdin_open && matches!(end, End::Detach | End::Unheard) {
        // Whether tmux still reads this line from a client that leaves is
        // not known. If it does not, the next paste into the session
        // replaces what is left.
        drop_unwritten(&mut commands, written);
        delete_buffer(&mut commands, &stream.buffer);
        let _ = timeout(LEAVE_PATIENCE, stdin.write_all(&commands[written..])).await;
    }

    let served = match end {
        End::Gone => {
            // What tmux wrote before the client ended is still on its way.
            let mut drained = 0;
            let mut heard = true;
            loop {
                if !outgoing.is_empty() {
                    let event = stream.event(std::mem::take(&mut outgoing));
                    if links.wish.is_none() && links.events.send(event).await.is_err() {
                        heard = false;
                        break;
                    }
                }
                if drained >= DRAIN_LIMIT {
                    break;
                }
                match timeout(DRAIN_IDLE, stdout.read(&mut buffer)).await {
                    Ok(Ok(count)) if count > 0 => {
                        drained += count;
                        stream.feed(&buffer[..count], &mut outgoing);
                    }
                    _ => break,
                }
            }
            if !heard {
                Served::Unheard
            } else if stream.identity.is_some() || stream.entered() {
                // tmux says so before it ends a client. A client that ends
                // without that, and without the owner wanting it, was cut
                // off from a session that goes on.
                if stream.exit.is_none() && links.wish.is_none() {
                    Served::Cut
                } else {
                    Served::Over
                }
            } else {
                if complaining {
                    if let Ok(Ok(count)) = timeout(DRAIN_IDLE, stderr.read(&mut note)).await {
                        keep(&mut complaint, &note[..count]);
                    }
                }
                Served::NotStarted(stream.last_words(&complaint))
            }
        }
        End::Kill(identity) => {
            drop_unwritten(&mut commands, written);
            if unfinished_paste {
                delete_buffer(&mut commands, &stream.buffer);
            }
            commands.extend_from_slice(kill_command(identity.session).as_bytes());
            let farewell = async {
                if stdin_open && stdin.write_all(&commands[written..]).await.is_ok() {
                    // The session takes its client with it. What tmux says
                    // until then is of no interest any more.
                    loop {
                        tokio::select! {
                            _ = child.wait() => break,
                            read = stdout.read(&mut buffer) => {
                                if !matches!(read, Ok(count) if count > 0) {
                                    break;
                                }
                            }
                        }
                    }
                    true
                } else {
                    false
                }
            };
            // tmux took the line and ended the client: said to whoever
            // asked for the end, before the events end.
            if matches!(timeout(LEAVE_PATIENCE, farewell).await, Ok(true)) {
                links.killed.store(true, Ordering::SeqCst);
            }
            Served::Over
        }
        End::Detach => Served::Over,
        End::Failed(reason) if stream.identity.is_some() => Served::Confused(reason),
        End::Failed(reason) => Served::NotStarted(reason),
        End::Unheard => Served::Unheard,
    };

    // Without its pipes the client leaves. A session goes on without it.
    // A client that does not leave at once is ended: nothing it could
    // still do is of use, and while it is there no other client of the
    // server signs on.
    drop(stdin);
    drop(stdout);
    drop(stderr);
    if timeout(EXIT_PATIENCE, child.wait()).await.is_err() {
        let _ = child.start_kill();
        let _ = child.wait().await;
    }
    served
}

/// The session and the pane of a client, by the numbers tmux gives them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Identity {
    session: u32,
    pane: u32,
}

/// What the answer to a command of this client is for.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Reply {
    /// Nobody waits for it: input, a size, the end of the session.
    Ignored,
    Identity,
    /// tmux takes the limit for how far this client may fall behind.
    Pacing,
    /// A paused pane gives output again.
    Continue,
    /// A piece of a paste went into the buffer.
    PastePiece,
    /// The buffers of the server with their sizes.
    BufferSize,
    /// Alternate screen, size of the history and the two cursors.
    PaneState,
    /// History and screen as lines.
    Everything,
    /// The history alone.
    History,
    /// The screen that the alternate screen covers.
    SavedScreen,
    /// The rows of the screen as they are.
    AlternateScreen,
    /// The modes the program has switched on.
    Modes,
}

/// The answers to `seed_query`, in its order.
const SEED_REPLIES: [Reply; 6] = [
    Reply::PaneState,
    Reply::Everything,
    Reply::History,
    Reply::SavedScreen,
    Reply::AlternateScreen,
    Reply::Modes,
];

/// Asks for everything that rebuilds the pane in an empty terminal, on one
/// command line: tmux reads no output of the program between the commands
/// of one line. So output that arrived before the answers is part of them,
/// and output after them is new (probe 5).
fn seed_query(pane: u32) -> String {
    format!(
        "display-message -p -t %{pane} '#{{alternate_on}} #{{history_size}} \
         #{{cursor_x}} #{{cursor_y}} #{{alternate_saved_x}} #{{alternate_saved_y}}' ; \
         capture-pane -p -e -J -t %{pane} -S - -E - ; \
         capture-pane -p -e -J -t %{pane} -S - -E -1 ; \
         capture-pane -p -e -J -q -a -t %{pane} ; \
         capture-pane -p -e -N -t %{pane} ; \
         display-message -p -t %{pane} '#{{cursor_flag}} #{{keypad_cursor_flag}} \
         #{{keypad_flag}} #{{mouse_standard_flag}} #{{mouse_button_flag}} \
         #{{mouse_all_flag}} #{{mouse_sgr_flag}}'\n"
    )
}

/// Lets tmux pause the pane for this client once it is `PAUSE_AFTER` seconds
/// behind, instead of keeping all the output it does not take.
fn pacing_command() -> String {
    format!("refresh-client -f pause-after={PAUSE_AFTER}\n")
}

/// The start of a command line that makes a paused pane give output again.
/// `seed_query` goes behind it, on the same line.
fn continue_command(pane: u32) -> String {
    format!("refresh-client -A '%{pane}:continue' ; ")
}

fn refresh_size(commands: &mut Vec<u8>, size: PtySize) {
    let line = format!("refresh-client -C {}x{}\n", size.columns, size.rows);
    commands.extend_from_slice(line.as_bytes());
}

/// Input goes to the program as bytes, exactly as given.
fn send_keys(commands: &mut Vec<u8>, pane: u32, bytes: &[u8]) {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    commands.extend_from_slice(format!("send-keys -t %{pane} -H").as_bytes());
    for byte in bytes {
        let high = DIGITS[usize::from(byte >> 4)];
        let low = DIGITS[usize::from(byte & 0x0f)];
        commands.extend_from_slice(&[b' ', high, low]);
    }
    commands.push(b'\n');
}

fn kill_command(session: u32) -> String {
    format!("kill-session -t '${session}'\n")
}

/// Cuts off the command lines that are not written to tmux yet. A line that
/// is half written stays, so that what comes next begins a line.
fn drop_unwritten(commands: &mut Vec<u8>, written: usize) {
    let whole = match commands[..written].last() {
        Some(byte) if *byte != b'\n' => commands[written..]
            .iter()
            .position(|byte| *byte == b'\n')
            .map_or(commands.len(), |end| written + end + 1),
        _ => written,
    };
    commands.truncate(whole);
}

/// The paste buffer of a client on its server. Buffers belong to the
/// server, so the name has the session in it: no other pane uses it. A
/// session name has nothing in it that tmux's parser reads as anything but
/// a name (`check_session`), so the buffer name needs no quotes.
fn buffer_name(session: &str) -> String {
    format!("mimir-{session}")
}

/// Checks a text before it goes to tmux as a paste: UTF-8 without control
/// characters other than tab and carriage return. This is the second fence
/// behind the caller's cleaning (`mimir_term::encode_paste`), with the same
/// rule. A line feed would end the command line the text travels in, a NUL
/// would end the text for tmux, and an escape could close the paste marks
/// from inside the text.
fn pasteable(text: Vec<u8>) -> Result<String, PasteError> {
    let text = String::from_utf8(text).map_err(|_| PasteError::Refused("it is not UTF-8"))?;
    let plain = |character: char| !character.is_control() || matches!(character, '\t' | '\r');
    if text.chars().all(plain) {
        Ok(text)
    } else {
        Err(PasteError::Refused(
            "it has a control character other than tab and carriage return",
        ))
    }
}

/// Appends the command line that puts the start of `text` into the buffer,
/// as much of it as a line takes, and returns how many bytes that is. With
/// `append` the piece is added to the buffer; without, it replaces what the
/// buffer held, so that nothing left over from another paste goes along.
///
/// The piece stands in single quotes, and this is why tmux can only read it
/// as one argument that is the piece (tmux(1), PARSING SYNTAX):
///
/// The replacements tmux makes in an argument, for `$`, `~` and backslash,
/// are made "outside of quotes and inside double quotes", so inside single
/// quotes there are none. A `;` ends a command and a `#` starts a comment
/// only where they are not quoted. What single quotes cannot hold is a
/// single quote: it goes between two quoted parts as `\'`, which outside of
/// quotes is the character itself ("any other characters preceded by \ are
/// replaced by themselves"). Parts with no blank between them are one
/// argument. A quoted string "cannot span multiple lines", and a backslash
/// as "the last character of a line" would join it to the next one: the
/// text has no line feed (`pasteable`), and every line ends with the quote
/// that closes it.
///
/// `--` stands in front so that a piece that begins with a dash is not read
/// as flags of `set-buffer`.
fn set_buffer(commands: &mut Vec<u8>, buffer: &str, text: &str, append: bool) -> usize {
    let start = commands.len();
    let flags = if append { "-a " } else { "" };
    commands.extend_from_slice(format!("set-buffer {flags}-b {buffer} -- '").as_bytes());
    let mut taken = 0;
    for character in text.chars() {
        let quote = character == '\'';
        let cost = if quote { 4 } else { character.len_utf8() };
        // Two more bytes close the quotes and end the line.
        if taken > 0 && commands.len() - start + cost + 2 > LINE_LIMIT {
            break;
        }
        if quote {
            commands.extend_from_slice(b"'\\''");
        } else {
            let mut bytes = [0; 4];
            commands.extend_from_slice(character.encode_utf8(&mut bytes).as_bytes());
        }
        taken += character.len_utf8();
    }
    commands.extend_from_slice(b"'\n");
    taken
}

/// Has tmux hand the buffer to the program as pasted text. `-p`: between
/// the paste marks if and only if the program asked for them. `-r`: no byte
/// is replaced; without it tmux turns line feeds into carriage returns, and
/// the text has none.
fn paste_buffer(commands: &mut Vec<u8>, buffer: &str, pane: u32) {
    let line = format!("paste-buffer -p -r -b {buffer} -t %{pane}\n");
    commands.extend_from_slice(line.as_bytes());
}

fn delete_buffer(commands: &mut Vec<u8>, buffer: &str) {
    commands.extend_from_slice(format!("delete-buffer -b {buffer}\n").as_bytes());
}

/// Reads a line of the answer to `BUFFER_QUERY`: the size of the buffer
/// `name`, if the line is about that one.
fn buffer_size_in(line: &[u8], name: &str) -> Option<usize> {
    let (listed, size) = std::str::from_utf8(line).ok()?.rsplit_once(' ')?;
    if listed == name {
        size.parse().ok()
    } else {
        None
    }
}

/// A word for a command of tmux on the command line of its client. tmux
/// takes a semicolon at the end of a word for the end of the command, unless
/// a backslash stands before it.
fn argument(word: &[u8]) -> OsString {
    let mut bytes = word.to_vec();
    if bytes.last() == Some(&b';') {
        bytes.insert(bytes.len() - 1, b'\\');
    }
    OsString::from_vec(bytes)
}

pub(crate) fn check_session(name: &str) -> Result<(), TmuxError> {
    let plain = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_';
    let reason = if name.is_empty() {
        "it is empty"
    } else if name.len() > MAX_SESSION_NAME {
        "it is too long"
    } else if name.starts_with('-') {
        "it starts with a dash"
    } else if !name.bytes().all(plain) {
        "it may only have ASCII letters, digits, dashes and underscores"
    } else {
        return Ok(());
    };
    Err(TmuxError::InvalidSession {
        name: name.to_owned(),
        reason,
    })
}

fn is_variable_name(name: &OsStr) -> bool {
    let bytes = name.as_bytes();
    bytes
        .first()
        .is_some_and(|first| first.is_ascii_alphabetic() || *first == b'_')
        && bytes
            .iter()
            .all(|byte| byte.is_ascii_alphanumeric() || *byte == b'_')
}

/// Adds to a text of tmux that is kept for reading, up to a limit.
fn keep(text: &mut Vec<u8>, bytes: &[u8]) {
    let room = KEPT_TEXT.saturating_sub(text.len());
    text.extend_from_slice(&bytes[..room.min(bytes.len())]);
}

/// What tmux said, as one line that is safe to show.
fn one_line(text: &[u8]) -> String {
    String::from_utf8_lossy(text)
        .split(mimir_proto::hidden::is_hidden)
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// Reads the answer to `IDENTITY_QUERY`. It only counts if it names the
/// session `name`: asked too early, tmux answers for no session at all or
/// for another one of its server.
fn identity_in(text: &[u8], name: &str) -> Option<Identity> {
    let mut words = std::str::from_utf8(text).ok()?.split_whitespace();
    let session = words.next()?.strip_prefix('$')?.parse().ok()?;
    let pane = words.next()?.strip_prefix('%')?.parse().ok()?;
    let named = words.next()? == name && words.next().is_none();
    named.then_some(Identity { session, pane })
}

/// What a pane is like at the moment it is shown again.
#[derive(Clone, Copy)]
struct PaneState {
    alternate: bool,
    /// Rows of history above the screen.
    history: u64,
    /// Column and row, counted from zero.
    cursor: (u64, u64),
    /// The cursor of the screen that the alternate screen covers.
    saved_cursor: (u64, u64),
}

fn pane_state_in(text: &[u8]) -> Option<PaneState> {
    let numbers: Vec<u64> = std::str::from_utf8(text)
        .ok()?
        .split_whitespace()
        .map(|number| number.parse().ok())
        .collect::<Option<_>>()?;
    match numbers[..] {
        [alternate, history, x, y, saved_x, saved_y] => Some(PaneState {
            alternate: alternate == 1,
            history,
            cursor: (x, y),
            saved_cursor: (saved_x, saved_y),
        }),
        _ => None,
    }
}

fn move_cursor(out: &mut Vec<u8>, (column, row): (u64, u64)) {
    let row = row.saturating_add(1);
    let column = column.saturating_add(1);
    out.extend_from_slice(format!("\x1b[{row};{column}H").as_bytes());
}

/// Switches on in the consumer's terminal what the program had switched on
/// in tmux's. Nothing is touched unless tmux answered with a flag for each
/// mode. tmux has no flag for bracketed paste and focus reports.
fn restore_modes(text: &[u8], out: &mut Vec<u8>) {
    let flags: Option<Vec<bool>> = String::from_utf8_lossy(text)
        .split_whitespace()
        .map(|flag| match flag {
            "0" => Some(false),
            "1" => Some(true),
            _ => None,
        })
        .collect();
    let Some(flags) = flags else {
        return;
    };
    if let [cursor, cursor_keys, keypad, standard, button, all, sgr] = flags[..] {
        let modes = [
            (!cursor, "\x1b[?25l"),
            (cursor_keys, "\x1b[?1h"),
            (keypad, "\x1b="),
            (standard, "\x1b[?1000h"),
            (button, "\x1b[?1002h"),
            (all, "\x1b[?1003h"),
            (sgr, "\x1b[?1006h"),
        ];
        for (on, sequence) in modes {
            if on {
                out.extend_from_slice(sequence.as_bytes());
            }
        }
    }
}

/// What the start of a line says about output of the pane in it.
enum OutputHeader {
    /// Not a line with output, or not enough of it yet to tell.
    Open,
    /// Output of the pane whose number stands at `pane`, from `data` on.
    Found { pane: Range<usize>, data: usize },
    /// A line with output that is not put together the way tmux does it.
    Broken,
}

/// Finds the output in `%output %<pane> <data>` and in the form tmux uses
/// once it may pause the pane, `%extended-output %<pane> <age> ... : <data>`.
fn output_header(head: &[u8]) -> OutputHeader {
    let (rest, extended) = match (
        head.strip_prefix(OUTPUT),
        head.strip_prefix(EXTENDED_OUTPUT),
    ) {
        (Some(rest), _) => (rest, false),
        (None, Some(rest)) => (rest, true),
        (None, None) => return OutputHeader::Open,
    };
    let start = head.len() - rest.len();
    let Some(number) = rest.iter().position(|byte| *byte == b' ') else {
        return if rest.len() > PANE_NUMBER_LIMIT {
            OutputHeader::Broken
        } else {
            OutputHeader::Open
        };
    };
    let pane = start..start + number;
    if !extended {
        let data = start + number + 1;
        return OutputHeader::Found { pane, data };
    }
    // The age and whatever tmux adds one day end at a colon that stands
    // alone. The first one counts: the output may have such colons too.
    let colon = rest[number..]
        .windows(3)
        .position(|window| window == b" : ");
    match colon {
        Some(colon) => {
            let data = start + number + colon + 3;
            OutputHeader::Found { pane, data }
        }
        None if rest.len() > OUTPUT_HEADER_LIMIT => OutputHeader::Broken,
        None => OutputHeader::Open,
    }
}

/// Whether tmux sends this client the output of the pane.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Pause {
    Flowing,
    /// tmux has paused the pane for this client: it dropped the output it
    /// had kept and sends none until it is asked to continue.
    Paused,
    /// The continue is on its way, with the commands that rebuild the pane.
    Resuming,
}

/// How the current line of tmux is treated.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Line {
    /// Its start is collected until it is clear what the line is.
    Head,
    /// Data of an `%output` line for the consumer.
    Output,
    /// A line of the answer in the open block.
    Body,
    /// The rest of the line is of no interest.
    Skipped,
}

/// How the lines of an answer are used.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Use {
    Dropped,
    /// Kept as text, to be read when the answer is complete.
    Kept,
    /// Lines of the pane, to be written one below the other.
    Joined,
    /// Rows of the screen, each to be written at its place.
    Rows,
    /// Lines of a list, each read by itself when it is complete.
    Listed,
}

/// An answer of tmux, between its `%begin` line and its `%end` or `%error`.
struct Block {
    /// `<time> <number> <flags>`: the closing line repeats it.
    guard: Vec<u8>,
    /// `None` for a command the client was started with.
    reply: Option<Reply>,
    /// Complete lines so far.
    lines: u64,
    line_open: bool,
    text: Vec<u8>,
}

/// Reads what tmux writes in control mode, in pieces of any size, and turns
/// it into the output for the consumer.
struct Stream {
    /// The name of the session the client is meant to be in.
    session: String,
    /// What Mimir says about the output it has made since the last
    /// event, each with the number of bytes that stand before it. Said
    /// beside the output and never in it: the output holds what a program
    /// on the host wrote, and that must not be able to say the same.
    marks: Vec<(usize, PaneMark)>,
    line: Line,
    /// The start of the current line while it is `Line::Head`.
    head: Vec<u8>,
    /// An escape in the data of `%output` that is not complete yet.
    escape: Vec<u8>,
    block: Option<Block>,
    /// What the answers to the commands sent so far are for, oldest first.
    replies: VecDeque<Reply>,
    /// Whether output of the pane goes to the consumer: not before a session
    /// that existed has been shown, and not while the pane is paused.
    live: bool,
    pause: Pause,
    /// Whether the first question was made due, by tmux speaking or by its
    /// silence.
    heard: bool,
    /// Whether it is time to ask for the identity, and whether the question
    /// is on its way.
    ask: bool,
    asked: bool,
    /// How many commands the client was started with, and how many of them
    /// went through so far.
    start_commands: usize,
    started: usize,
    identity: Option<Identity>,
    pane_state: Option<PaneState>,
    /// The name of the paste buffer of this client.
    buffer: String,
    /// Whether tmux refused a piece of the paste in hand.
    piece_refused: bool,
    /// The size tmux gave for the buffer in its list of buffers, and whether
    /// that list is complete.
    buffer_size: Option<usize>,
    buffer_listed: bool,
    /// The reason tmux gave when it sent the client away.
    exit: Option<String>,
    /// Why this client is of no use any more.
    failure: Option<String>,
}

impl Stream {
    /// The output made since the last event (`feed` wrote it into
    /// `bytes`) as the event that carries it to the pane, with what Mimir
    /// says about it at its places.
    fn event(&mut self, bytes: Vec<u8>) -> PtyEvent {
        if self.marks.is_empty() {
            return PtyEvent::Output(bytes);
        }
        let mut pieces = Vec::new();
        let mut from = 0;
        for (at, mark) in self.marks.drain(..) {
            let at = at.clamp(from, bytes.len());
            if at > from {
                pieces.push(OutputPiece::Bytes(bytes[from..at].to_vec()));
                from = at;
            }
            pieces.push(OutputPiece::Mark(mark));
        }
        if from < bytes.len() {
            pieces.push(OutputPiece::Bytes(bytes[from..].to_vec()));
        }
        PtyEvent::Marked(pieces)
    }

    /// `live`: whether output goes to the consumer from the start, as in a
    /// new session, or only once the pane has been shown.
    fn new(session: &str, live: bool, start_commands: usize) -> Self {
        Self {
            session: session.to_owned(),
            marks: Vec::new(),
            line: Line::Head,
            head: Vec::new(),
            escape: Vec::new(),
            block: None,
            replies: VecDeque::new(),
            live,
            pause: Pause::Flowing,
            heard: false,
            ask: false,
            asked: false,
            start_commands,
            started: 0,
            identity: None,
            pane_state: None,
            buffer: buffer_name(session),
            piece_refused: false,
            buffer_size: None,
            buffer_listed: false,
            exit: None,
            failure: None,
        }
    }

    /// Notes what the answer to the next command is for.
    fn expect(&mut self, reply: Reply) {
        self.replies.push_back(reply);
    }

    /// Commands whose answer is not complete yet.
    fn unanswered(&self) -> usize {
        let open = self
            .block
            .as_ref()
            .is_some_and(|block| block.reply.is_some());
        self.replies.len() + usize::from(open)
    }

    /// Whether to ask now which session and pane the client is in.
    ///
    /// A command that is typed before tmux has started on the command it
    /// was started with can be answered first, outside the session (probe 5
    /// saw that order in one attach of forty). So the question waits for the
    /// first sign of life, and is asked again after a command of the start
    /// when the answer did not name the session.
    fn wants_identity(&mut self) -> bool {
        let due = self.ask && !self.asked && self.identity.is_none();
        if due {
            self.ask = false;
            self.asked = true;
        }
        due
    }

    /// Makes the question due although tmux has not said a word yet. Probe 5
    /// always typed its first command at once and always got an answer;
    /// whether tmux speaks first when nothing is typed was not measured.
    fn ask_unprompted(&mut self) {
        if !self.heard {
            self.heard = true;
            self.ask = true;
        }
    }

    /// Whether tmux has paused the pane and nothing has been done about it
    /// yet. The consumer's terminal then no longer shows what the pane does.
    fn is_paused(&self) -> bool {
        self.pause == Pause::Paused
    }

    /// Notes that a paused pane is being continued, and that the answer to
    /// that command comes next. Returns `false` if the pane is not paused:
    /// then there is nothing to continue.
    fn resume(&mut self) -> bool {
        let paused = self.is_paused();
        if paused {
            self.pause = Pause::Resuming;
            self.expect(Reply::Continue);
        }
        paused
    }

    /// Whether the buffer holds the paste in hand and nothing else: tmux took
    /// every piece, and the buffer has as many bytes as the text. `None` as
    /// long as tmux has not said what the buffer holds. A piece that tmux's
    /// parser read as something shorter or longer than it is shows here,
    /// before anything reaches the program.
    fn buffer_is_whole(&mut self, length: usize) -> Option<bool> {
        if !self.buffer_listed {
            return None;
        }
        self.buffer_listed = false;
        let refused = std::mem::take(&mut self.piece_refused);
        Some(!refused && self.buffer_size.take() == Some(length))
    }

    /// Whether tmux let the client into the session: all the commands it
    /// was started with went through. A client that ends after that, before
    /// it could ask where it is, was in a session that has ended already.
    fn entered(&self) -> bool {
        self.started >= self.start_commands && self.failure.is_none()
    }

    /// Why the client ended, in tmux's words where it had any.
    fn last_words(&self, complaint: &[u8]) -> String {
        let failure = self.failure.clone().unwrap_or_default();
        let exit = self.exit.clone().unwrap_or_default();
        [failure, exit, one_line(complaint)]
            .into_iter()
            .find(|words| !words.is_empty())
            .unwrap_or_else(|| "tmux ended without a word".to_owned())
    }

    /// Takes the next bytes from tmux and adds to `out` what they mean for
    /// the consumer's terminal.
    fn feed(&mut self, bytes: &[u8], out: &mut Vec<u8>) {
        if !self.heard && !bytes.is_empty() {
            self.heard = true;
            self.ask = true;
        }
        let mut rest = bytes;
        while !rest.is_empty() {
            match rest.iter().position(|byte| *byte == b'\n') {
                Some(end) => {
                    self.line_bytes(&rest[..end], out);
                    self.line_end(out);
                    rest = &rest[end + 1..];
                }
                None => {
                    self.line_bytes(rest, out);
                    rest = &[];
                }
            }
        }
    }

    /// How much of a line is collected before it is clear what the line is.
    /// In a block only the closing line matters, and it has a known length.
    fn head_limit(&self) -> usize {
        match &self.block {
            Some(block) => block.guard.len() + "%error ".len() + 1,
            None => HEAD_LIMIT,
        }
    }

    fn line_bytes(&mut self, mut bytes: &[u8], out: &mut Vec<u8>) {
        if self.line == Line::Head {
            let room = self.head_limit().saturating_sub(self.head.len());
            let (first, rest) = bytes.split_at(room.min(bytes.len()));
            self.head.extend_from_slice(first);
            bytes = rest;
            self.sort(out);
        }
        match self.line {
            // Still undecided: there was room for all of the bytes.
            Line::Head | Line::Skipped => {}
            Line::Output => self.unescape(bytes, out),
            Line::Body => self.body_bytes(bytes, out),
        }
    }

    /// Decides what the line is as soon as its start says so. A line that
    /// stays undecided is short and is looked at when it ends.
    fn sort(&mut self, out: &mut Vec<u8>) {
        let limit = self.head_limit();
        if self.block.is_some() {
            // Only a line that can still be the closing one has to wait.
            if self.head.first() != Some(&b'%') || self.head.len() >= limit {
                let head = std::mem::take(&mut self.head);
                self.line = Line::Body;
                self.body_bytes(&head, out);
            }
            return;
        }
        match output_header(&self.head) {
            OutputHeader::Found { pane, data } => {
                let wanted = self.live && self.is_pane(&self.head[pane]);
                let data = self.head[data..].to_vec();
                self.head.clear();
                if wanted {
                    self.line = Line::Output;
                    self.unescape(&data, out);
                } else {
                    self.line = Line::Skipped;
                }
            }
            OutputHeader::Broken => {
                self.line = Line::Skipped;
                self.head.clear();
            }
            // No line that matters here is that long.
            OutputHeader::Open if self.head.len() >= limit => {
                self.line = Line::Skipped;
                self.head.clear();
            }
            OutputHeader::Open => {}
        }
    }

    fn line_end(&mut self, out: &mut Vec<u8>) {
        match self.line {
            Line::Head => {
                let head = std::mem::take(&mut self.head);
                if self.block.is_none() {
                    self.notification(&head);
                } else if let Some(done) = self.closing(&head) {
                    self.close_block(done, out);
                } else {
                    self.body_bytes(&head, out);
                    self.body_line_end(out);
                }
            }
            // An escape that the line cut short was none.
            Line::Output => out.append(&mut self.escape),
            Line::Body => self.body_line_end(out),
            Line::Skipped => {}
        }
        self.line = Line::Head;
        self.head.clear();
    }

    /// A complete line outside of a block.
    fn notification(&mut self, line: &[u8]) {
        if let Some(guard) = line.strip_prefix(b"%begin ") {
            // The last field tells the commands this client typed (1) from
            // those it was started with (0), whose block can come late.
            let typed = guard.rsplit(|byte| *byte == b' ').next() == Some(&b"1"[..]);
            let reply = typed.then(|| self.replies.pop_front().unwrap_or(Reply::Ignored));
            self.block = Some(Block {
                guard: guard.to_vec(),
                reply,
                lines: 0,
                line_open: false,
                text: Vec::new(),
            });
        } else if line == b"%exit" {
            self.exit = Some(String::new());
        } else if let Some(reason) = line.strip_prefix(b"%exit ") {
            self.exit = Some(one_line(reason));
        } else if let Some(number) = line.strip_prefix(b"%pause %") {
            // This client was too far behind: tmux has dropped the output
            // it kept for it and sends none until it is asked to. What the
            // consumer has no longer leads to what the pane shows.
            if self.pause == Pause::Flowing && self.is_pane(number) {
                self.pause = Pause::Paused;
                self.live = false;
                self.pane_state = None;
            }
        }
    }

    /// Whether the line closes the open block, and if so, whether the
    /// command went through. The guard has to be the one of the block:
    /// what a program wrote into its pane can look like a closing line.
    fn closing(&self, line: &[u8]) -> Option<bool> {
        let guard = self.block.as_ref()?.guard.as_slice();
        if line.strip_prefix(b"%end ") == Some(guard) {
            Some(true)
        } else if line.strip_prefix(b"%error ") == Some(guard) {
            Some(false)
        } else {
            None
        }
    }

    fn usage(&self) -> Use {
        let Some(block) = &self.block else {
            return Use::Dropped;
        };
        let state = self.pane_state;
        match block.reply {
            None => Use::Kept,
            Some(Reply::Identity | Reply::Pacing | Reply::PaneState | Reply::Modes) => Use::Kept,
            Some(Reply::BufferSize) => Use::Listed,
            Some(Reply::Everything) if state.is_some_and(|state| !state.alternate) => Use::Joined,
            Some(Reply::History)
                if state.is_some_and(|state| state.alternate && state.history > 0) =>
            {
                Use::Joined
            }
            Some(Reply::SavedScreen) if state.is_some_and(|state| state.alternate) => Use::Joined,
            Some(Reply::AlternateScreen) if state.is_some_and(|state| state.alternate) => Use::Rows,
            Some(_) => Use::Dropped,
        }
    }

    /// A piece of a line of the answer in the open block.
    fn body_bytes(&mut self, bytes: &[u8], out: &mut Vec<u8>) {
        let usage = self.usage();
        let Some(block) = self.block.as_mut() else {
            return;
        };
        if !block.line_open {
            block.line_open = true;
            match usage {
                Use::Joined if block.lines > 0 => out.extend_from_slice(b"\r\n"),
                // Row by row: a full row must not make the screen scroll.
                Use::Rows => {
                    out.extend_from_slice(format!("\x1b[{};1H", block.lines + 1).as_bytes());
                }
                Use::Kept if block.lines > 0 => keep(&mut block.text, b" "),
                _ => {}
            }
        }
        match usage {
            Use::Joined | Use::Rows => out.extend_from_slice(bytes),
            Use::Kept | Use::Listed => keep(&mut block.text, bytes),
            Use::Dropped => {}
        }
    }

    fn body_line_end(&mut self, out: &mut Vec<u8>) {
        // An empty line is a line as well.
        self.body_bytes(&[], out);
        let listed = self.usage() == Use::Listed;
        if let Some(block) = self.block.as_mut() {
            block.line_open = false;
            block.lines += 1;
            if listed {
                // One buffer on every line; only that of this client counts.
                let line = std::mem::take(&mut block.text);
                if let Some(size) = buffer_size_in(&line, &self.buffer) {
                    self.buffer_size = Some(size);
                }
            }
        }
    }

    /// The open block is complete; `done` says whether its command went
    /// through. The pane is rebuilt the way probe 5 did it: history and
    /// screen as lines, or with the alternate screen on, history and the
    /// covered screen as lines and the alternate screen on top of them.
    fn close_block(&mut self, done: bool, out: &mut Vec<u8>) {
        let usage = self.usage();
        let Some(block) = self.block.take() else {
            return;
        };
        match (block.reply, done) {
            (None, true) => {
                self.started += 1;
                self.ask = true;
            }
            (None, false) => {
                let reason = one_line(&block.text);
                self.failure = Some(if reason.is_empty() {
                    "tmux refused the session".to_owned()
                } else {
                    reason
                });
            }
            (Some(Reply::Ignored), _) => {}
            (Some(Reply::Identity), _) => {
                self.asked = false;
                if done {
                    self.identity = identity_in(&block.text, &self.session);
                }
            }
            (Some(Reply::Pacing), true) => {}
            (Some(Reply::Pacing), false) => {
                // Without the limit tmux keeps all the output a consumer
                // does not take. This client is not for such a tmux.
                let reason = one_line(&block.text);
                self.failure = Some(format!("tmux cannot pause output: {reason}"));
            }
            // What the consumer's terminal shows is out of date by what
            // tmux dropped. It is emptied before the pane is shown again.
            (Some(Reply::Continue), true) => out.extend_from_slice(RESET),
            (Some(Reply::PastePiece), true) => {}
            (Some(Reply::PastePiece), false) => self.piece_refused = true,
            // A list that tmux refused counts like one without the buffer
            // of this client: there is nothing to paste then.
            (Some(Reply::BufferSize), _) => {
                if !done {
                    self.buffer_size = None;
                }
                self.buffer_listed = true;
            }
            (Some(Reply::PaneState), true) => {
                self.pane_state = pane_state_in(&block.text);
                if self.pane_state.is_none() {
                    self.failure = Some("tmux did not tell the state of the pane".to_owned());
                }
                self.marks.push((out.len(), PaneMark::PictureBegins));
            }
            (Some(Reply::Everything | Reply::AlternateScreen), true) => {}
            (Some(Reply::History), true) => {
                if usage == Use::Joined {
                    out.extend_from_slice(b"\r\n");
                }
            }
            (Some(Reply::SavedScreen), true) => {
                if let Some(state) = self.pane_state.filter(|state| state.alternate) {
                    out.extend_from_slice(b"\x1b[0m");
                    move_cursor(out, state.saved_cursor);
                    out.extend_from_slice(b"\x1b[?1049h");
                }
            }
            (Some(Reply::Modes), _) => {
                if let Some(state) = self.pane_state {
                    out.extend_from_slice(b"\x1b[0m");
                    move_cursor(out, state.cursor);
                    if done {
                        restore_modes(&block.text, out);
                    }
                    self.marks.push((out.len(), PaneMark::PictureEnds));
                    // The pane gives output from here on, unless tmux
                    // paused it before these commands and nothing in them
                    // continued it.
                    if self.pause == Pause::Resuming {
                        self.pause = Pause::Flowing;
                    }
                    self.live = self.pause == Pause::Flowing;
                }
            }
            (Some(_), false) => {
                self.failure = Some("tmux did not show the content of the pane".to_owned());
            }
        }
    }

    /// Whether `%output` with this pane number is for the consumer.
    fn is_pane(&self, number: &[u8]) -> bool {
        let pane = std::str::from_utf8(number)
            .ok()
            .and_then(|number| number.parse::<u32>().ok());
        match (pane, self.identity) {
            (Some(pane), Some(identity)) => pane == identity.pane,
            // Until tmux has named the pane: a new session has only one.
            (Some(_), None) => true,
            (None, _) => false,
        }
    }

    /// Decodes the data of `%output`: tmux writes bytes below 0x20 and the
    /// backslash as a backslash with three octal digits, everything else
    /// as it is.
    fn unescape(&mut self, mut data: &[u8], out: &mut Vec<u8>) {
        while !data.is_empty() {
            if self.escape.is_empty() {
                let plain = data
                    .iter()
                    .position(|byte| *byte == b'\\')
                    .unwrap_or(data.len());
                let (text, rest) = data.split_at(plain);
                out.extend_from_slice(text);
                data = rest;
                if let Some((backslash, rest)) = data.split_first() {
                    self.escape.push(*backslash);
                    data = rest;
                }
                continue;
            }
            let Some((digit, rest)) = data.split_first() else {
                break;
            };
            if !(b'0'..=b'7').contains(digit) {
                // Not an escape of tmux; it is passed on unchanged.
                out.append(&mut self.escape);
                continue;
            }
            self.escape.push(*digit);
            data = rest;
            if self.escape.len() == 4 {
                let value = self.escape[1..]
                    .iter()
                    .fold(0u32, |value, digit| value * 8 + u32::from(digit - b'0'));
                match u8::try_from(value) {
                    Ok(byte) => out.push(byte),
                    Err(_) => out.extend_from_slice(&self.escape),
                }
                self.escape.clear();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: PtySize = PtySize {
        columns: 120,
        rows: 40,
    };

    /// A session on a server whose gate no other test shares.
    fn alone(session: &str) -> TmuxCommand {
        TmuxCommand::new(session, ServerGate::with_patience(START_PATIENCE))
    }

    /// What stands in these tests where a mark stands among the output.
    /// In the output of a pane there is no such thing any more: a mark is
    /// an item beside the bytes (`PtyEvent::Marked`).
    const PICTURE_BEGINS: &[u8] = b"<the picture begins>";
    const PICTURE_ENDS: &[u8] = b"<the picture ends>";

    fn fed_with_marks(stream: &mut Stream, transcript: &[u8], step: usize) -> Vec<u8> {
        let mut out = Vec::new();
        for piece in transcript.chunks(step) {
            let mut made = Vec::new();
            stream.feed(piece, &mut made);
            match stream.event(made) {
                PtyEvent::Output(bytes) => out.extend_from_slice(&bytes),
                PtyEvent::Marked(pieces) => {
                    for piece in pieces {
                        match piece {
                            OutputPiece::Bytes(bytes) => out.extend_from_slice(&bytes),
                            OutputPiece::Mark(PaneMark::PictureBegins) => {
                                out.extend_from_slice(PICTURE_BEGINS)
                            }
                            OutputPiece::Mark(PaneMark::PictureEnds) => {
                                out.extend_from_slice(PICTURE_ENDS)
                            }
                            OutputPiece::Mark(other) => panic!("no mark of tmux: {other:?}"),
                        }
                    }
                }
                other => panic!("no output: {other:?}"),
            }
        }
        out
    }

    /// The same without the marks around a picture, which no terminal
    /// shows; `the_picture_of_a_pane_stands_between_its_marks` looks at
    /// those.
    fn fed(stream: &mut Stream, transcript: &[u8], step: usize) -> Vec<u8> {
        let mut out = fed_with_marks(stream, transcript, step);
        for mark in [PICTURE_BEGINS, PICTURE_ENDS] {
            while let Some(at) = out.windows(mark.len()).position(|bytes| bytes == mark) {
                out.drain(at..at + mark.len());
            }
        }
        out
    }

    /// Finding C4 of the council: a rebuilt picture is the history of
    /// tmux, not new output, and the terminal has to know which is which.
    #[test]
    fn the_picture_of_a_pane_stands_between_its_marks() {
        let mut stream = flowing();
        let mut out = fed_with_marks(&mut stream, PAUSED, PAUSED.len());
        assert!(stream.resume());
        for reply in SEED_REPLIES {
            stream.expect(reply);
        }
        out.extend(fed_with_marks(&mut stream, CONTINUED, CONTINUED.len()));
        let expected = [
            &b"seen\x1bc"[..],
            PICTURE_BEGINS,
            b"old\r\nscreen\r\n\x1b[0m\x1b[2;3H",
            PICTURE_ENDS,
            b"new",
        ]
        .concat();
        assert_eq!(
            String::from_utf8_lossy(&out),
            String::from_utf8_lossy(&expected)
        );
    }

    /// The output for the consumer, which must not depend on where the
    /// pieces from tmux end.
    fn fed_in_all_ways(start: impl Fn() -> Stream, transcript: &[u8]) -> String {
        let whole = fed(&mut start(), transcript, transcript.len());
        for step in 1..transcript.len() {
            let pieces = fed(&mut start(), transcript, step);
            assert!(pieces == whole, "pieces of {step} bytes give other output");
        }
        String::from_utf8_lossy(&whole).into_owned()
    }

    /// A client that has just entered a session that existed.
    fn attached() -> Stream {
        let mut stream = Stream::new("pane-7", false, 1);
        stream.identity = Some(Identity {
            session: 0,
            pane: 0,
        });
        for reply in SEED_REPLIES {
            stream.expect(reply);
        }
        stream
    }

    /// A client in its session whose pane, number 3, gives output.
    fn flowing() -> Stream {
        let mut stream = Stream::new("pane-7", true, 1);
        stream.identity = Some(Identity {
            session: 2,
            pane: 3,
        });
        stream
    }

    /// What tmux says to a client that falls behind, up to the pause.
    const PAUSED: &[u8] = b"%extended-output %3 3 : seen\n\
        %pause %3\n\
        %extended-output %3 0 : not for a paused client\n";

    /// What tmux says after that to the continue and the commands behind it
    /// on the same line. tmux writes `%continue` when it carries out the
    /// command, which is inside of its answer; here it stands outside, too.
    const CONTINUED: &[u8] = b"%begin 1 20 1\n%continue %3\n%end 1 20 1\n\
        %continue %3\n\
        %begin 1 21 1\n0 1 2 1 0 0\n%end 1 21 1\n\
        %begin 1 22 1\nold\nscreen\n\n%end 1 22 1\n\
        %begin 1 23 1\nold\n%end 1 23 1\n\
        %begin 1 24 1\n%end 1 24 1\n\
        %begin 1 25 1\nscreen\n\n%end 1 25 1\n\
        %begin 1 26 1\n1 0 0 0 0 0 0\n%end 1 26 1\n\
        %extended-output %3 0 : new\n";

    /// The output for a consumer whose pane tmux pauses and this client
    /// continues, with everything tmux says cut into pieces of `step` bytes.
    fn paused_and_continued(step: usize) -> Vec<u8> {
        let mut stream = flowing();
        let mut out = fed(&mut stream, PAUSED, step);
        assert!(stream.is_paused(), "pieces of {step} bytes");

        // What the session task does once the consumer has room again.
        assert!(stream.resume());
        for reply in SEED_REPLIES {
            stream.expect(reply);
        }
        assert!(!stream.is_paused());
        assert!(!stream.resume(), "the continue is on its way");

        out.extend(fed(&mut stream, CONTINUED, step));
        assert_eq!(stream.unanswered(), 0, "pieces of {step} bytes");
        out
    }

    fn arguments(command: &Command) -> Vec<String> {
        command
            .as_std()
            .get_args()
            .map(|argument| argument.to_string_lossy().into_owned())
            .collect()
    }

    #[test]
    fn output_is_decoded_wherever_it_is_cut() {
        let transcript = b"%output %3 a\\134b\\033[1mX\\015\\012\n\
            %output %3 \xc3\n\
            %layout-change @0 a87d,100x30,0,0,0 a87d,100x30,0,0,0 *\n\
            %output %3 \xa4 \\9 \\12\n\
            %output %3 \n\
            %output %3 end\n";

        let output = fed_in_all_ways(|| Stream::new("pane-7", true, 2), transcript);

        assert_eq!(output, "a\\b\x1b[1mX\r\nä \\9 \\12end");
    }

    #[test]
    fn output_of_another_pane_is_not_for_the_consumer() {
        let mut stream = Stream::new("pane-7", true, 2);
        stream.identity = Some(Identity {
            session: 2,
            pane: 3,
        });

        let output = fed(&mut stream, b"%output %3 mine\n%output %30 other\n", 7);

        assert_eq!(output, b"mine");
    }

    #[test]
    fn output_that_tmux_may_pause_is_decoded_like_any_other() {
        // The pane, the age, perhaps more one day, a colon that stands
        // alone, and only then the output, which may have such colons too.
        let transcript = b"%extended-output %3 0 : a\\134b\\015\\012\n\
            %extended-output %3 1250 : \xc3\n\
            %extended-output %3 7 something new : \xa4 : x\n\
            %extended-output %30 7 : of another pane\n\
            %extended-output %3 12 : \n\
            %extended-output %3 12\n\
            %output %3 end\n";

        let output = fed_in_all_ways(flowing, transcript);

        assert_eq!(output, "a\\b\r\nä : xend");
    }

    #[test]
    fn a_paused_pane_is_rebuilt_behind_a_reset_when_it_is_continued() {
        let whole = paused_and_continued(PAUSED.len().max(CONTINUED.len()));
        for step in 1..CONTINUED.len() {
            assert!(
                paused_and_continued(step) == whole,
                "pieces of {step} bytes give other output"
            );
        }

        // Nothing of what tmux says between the pause and the end of the
        // answers is output; the terminal is emptied before it is filled.
        assert_eq!(
            String::from_utf8_lossy(&whole),
            "seen\x1bcold\r\nscreen\r\n\x1b[0m\x1b[2;3Hnew"
        );
    }

    #[test]
    fn only_a_pause_of_this_pane_counts_and_only_once() {
        let mut stream = flowing();
        let mut out = Vec::new();

        stream.feed(b"%pause %30\n%continue %3\n", &mut out);
        assert!(!stream.is_paused());
        assert!(!stream.resume(), "there is nothing to continue");
        assert_eq!(stream.unanswered(), 0);

        stream.feed(b"%pause %3\n%pause %3\n", &mut out);
        assert!(stream.is_paused());
        stream.feed(b"%extended-output %3 0 : dropped by tmux\n", &mut out);
        assert!(out.is_empty());

        assert!(stream.resume());
        stream.feed(b"%pause %3\n", &mut out);
        assert!(!stream.is_paused(), "the continue is on its way");
        assert_eq!(stream.unanswered(), 1);
    }

    #[test]
    fn a_pane_paused_before_it_was_shown_gives_no_output_until_it_is_continued() {
        // The commands that show the pane were sent before the pause was
        // known, so nothing among them continues the pane.
        let mut stream = attached();
        let transcript = b"%pause %0\n\
            %begin 1 10 1\n0 0 1 0 0 0\n%end 1 10 1\n\
            %begin 1 11 1\na\n%end 1 11 1\n\
            %begin 1 12 1\n%end 1 12 1\n\
            %begin 1 13 1\n%end 1 13 1\n\
            %begin 1 14 1\na\n%end 1 14 1\n\
            %begin 1 15 1\n1 0 0 0 0 0 0\n%end 1 15 1\n\
            %extended-output %0 0 : not for a paused client\n";

        let output = fed(&mut stream, transcript, 11);

        assert_eq!(String::from_utf8_lossy(&output), "a\x1b[0m\x1b[1;2H");
        assert!(stream.is_paused());
    }

    #[test]
    fn a_tmux_that_cannot_pause_or_continue_is_the_end_of_the_client() {
        let mut stream = flowing();
        stream.expect(Reply::Pacing);
        fed(&mut stream, b"%begin 1 5 1\n%end 1 5 1\n", 5);
        assert_eq!(stream.failure, None);

        stream.expect(Reply::Pacing);
        let refused = b"%begin 1 6 1\nunknown flag: pause-after\n%error 1 6 1\n";
        fed(&mut stream, refused, 5);
        assert_eq!(
            stream.failure.as_deref(),
            Some("tmux cannot pause output: unknown flag: pause-after")
        );

        let mut stream = flowing();
        fed(&mut stream, b"%pause %3\n", 5);
        assert!(stream.resume());
        let output = fed(&mut stream, b"%begin 1 7 1\n%error 1 7 1\n", 5);
        assert!(output.is_empty(), "nothing is emptied for nothing");
        assert!(stream.failure.is_some());
    }

    #[test]
    fn answers_go_to_the_commands_in_order_whenever_the_block_of_the_start_comes() {
        let mut stream = Stream::new("pane-7", true, 1);
        stream.expect(Reply::Identity);
        stream.expect(Reply::Ignored);
        let transcript = b"%begin 1700000000 300 1\n$7 %12 pane-7\n%end 1700000000 300 1\n\
            %begin 1700000000 299 0\n%end 1700000000 299 0\n\
            %begin 1700000000 301 1\n";

        let output = fed(&mut stream, transcript, 5);

        assert!(output.is_empty());
        assert_eq!(
            stream.identity,
            Some(Identity {
                session: 7,
                pane: 12
            })
        );
        assert!(stream.entered());
        // The second answer has begun but is not complete.
        assert_eq!(stream.unanswered(), 1);
    }

    #[test]
    fn the_identity_is_asked_for_again_when_the_first_answer_came_too_early() {
        let mut stream = Stream::new("pane-7", true, 2);
        let mut out = Vec::new();
        assert!(!stream.wants_identity(), "tmux has not said a word yet");

        stream.feed(b"%begin 1 1 0\n%end 1 1 0\n", &mut out);
        assert!(stream.wants_identity());
        stream.expect(Reply::Identity);
        assert!(!stream.wants_identity(), "the question is on its way");

        // Answered before the client was in its session: tmux names the
        // session it used last, or none.
        stream.feed(b"%begin 1 2 1\n$3 %5 pane-70\n%end 1 2 1\n", &mut out);
        assert_eq!(stream.identity, None);
        assert!(!stream.wants_identity(), "nothing has changed since");

        stream.feed(b"%begin 1 3 0\n%end 1 3 0\n", &mut out);
        assert!(stream.wants_identity());
        stream.expect(Reply::Identity);
        stream.feed(b"%begin 1 4 1\n  \n%end 1 4 1\n", &mut out);
        assert_eq!(stream.identity, None);

        stream.feed(b"%begin 1 5 0\n%end 1 5 0\n", &mut out);
        assert!(stream.wants_identity());
        stream.expect(Reply::Identity);
        stream.feed(b"%begin 1 6 1\n$0 %0 pane-7\n%end 1 6 1\n", &mut out);
        assert_eq!(
            stream.identity,
            Some(Identity {
                session: 0,
                pane: 0
            })
        );
        assert!(!stream.wants_identity());
    }

    #[test]
    fn a_silent_tmux_is_asked_once_and_the_answer_still_has_to_name_the_session() {
        let mut stream = Stream::new("pane-7", true, 1);
        let mut out = Vec::new();

        stream.ask_unprompted();
        assert!(stream.wants_identity());
        stream.expect(Reply::Identity);
        stream.ask_unprompted();
        assert!(!stream.wants_identity());

        // The answer comes before the client is in its session.
        stream.feed(b"%begin 1 1 1\n$4 %9 another\n%end 1 1 1\n", &mut out);
        assert_eq!(stream.identity, None);
        stream.feed(b"%begin 1 2 0\n%end 1 2 0\n", &mut out);
        assert!(stream.wants_identity());
    }

    #[test]
    fn a_client_is_in_the_session_once_all_commands_of_the_start_went_through() {
        let mut stream = Stream::new("pane-7", true, 2);

        fed(&mut stream, b"%begin 1 1 0\n%end 1 1 0\n", 4);
        assert!(!stream.entered());

        // A program that ends at once takes the session and the client with
        // it before the client could ask where it is.
        fed(&mut stream, b"%begin 1 2 0\n%end 1 2 0\n%exit\n", 4);
        assert!(stream.entered());
    }

    #[test]
    fn a_command_of_the_start_that_fails_is_the_end_of_the_client() {
        let mut stream = Stream::new("pane-7", true, 2);

        let transcript = b"%begin 1 1 0\n%end 1 1 0\n\
            %begin 1 2 0\nduplicate session: one\n%error 1 2 0\n%exit\n";
        fed(&mut stream, transcript, 3);

        assert!(!stream.entered());
        assert_eq!(stream.last_words(b""), "duplicate session: one");
    }

    #[test]
    fn a_client_that_ends_without_a_block_passes_on_what_tmux_said() {
        let mut stream = Stream::new("pane-7", false, 1);
        fed(&mut stream, b"%exit too far behind\n", 4);
        assert!(!stream.entered());
        assert_eq!(stream.last_words(b"ignored"), "too far behind");

        let silent = Stream::new("pane-7", false, 1);
        assert_eq!(
            silent.last_words(b"no server running on /x\n"),
            "no server running on /x"
        );
        assert_eq!(silent.last_words(b""), "tmux ended without a word");
    }

    #[test]
    fn a_pane_is_rebuilt_from_history_and_screen() {
        let transcript = b"%output %0 seen before the answers\n\
            %begin 1 10 1\n0 2 3 1 4294967295 4294967295\n%end 1 10 1\n\
            %begin 1 11 1\nold 1\nold 2\nscreen 1\n\n%end 1 11 1\n\
            %begin 1 12 1\nold 1\nold 2\n%end 1 12 1\n\
            %begin 1 13 1\n%end 1 13 1\n\
            %begin 1 14 1\nscreen 1\n\n%end 1 14 1\n\
            %begin 1 15 1\n1 0 0 0 0 0 0\n%end 1 15 1\n\
            %output %0 new\n";

        let output = fed_in_all_ways(attached, transcript);

        assert_eq!(output, "old 1\r\nold 2\r\nscreen 1\r\n\x1b[0m\x1b[2;4Hnew");
    }

    #[test]
    fn a_pane_on_the_alternate_screen_is_rebuilt_with_the_screen_underneath() {
        let transcript = b"%begin 1 10 1\n1 1 5 2 0 1\n%end 1 10 1\n\
            %begin 1 11 1\nold\nalt 1\nalt 2\n%end 1 11 1\n\
            %begin 1 12 1\nold\n%end 1 12 1\n\
            %begin 1 13 1\nmain 1\n\n%end 1 13 1\n\
            %begin 1 14 1\nalt 1\nalt 2\n%end 1 14 1\n\
            %begin 1 15 1\n0 1 1 1 1 0 1\n%end 1 15 1\n\
            %output %0 new\n";

        let output = fed_in_all_ways(attached, transcript);

        assert_eq!(
            output,
            "old\r\nmain 1\r\n\x1b[0m\x1b[2;1H\x1b[?1049h\
             \x1b[1;1Halt 1\x1b[2;1Halt 2\
             \x1b[0m\x1b[3;6H\x1b[?25l\x1b[?1h\x1b=\x1b[?1000h\x1b[?1002h\x1b[?1006h\
             new"
        );
    }

    #[test]
    fn modes_are_left_alone_when_tmux_does_not_know_them_all() {
        let transcript = b"%begin 1 10 1\n0 0 0 0 0 0\n%end 1 10 1\n\
            %begin 1 11 1\n%end 1 11 1\n\
            %begin 1 12 1\n%end 1 12 1\n\
            %begin 1 13 1\n%end 1 13 1\n\
            %begin 1 14 1\n%end 1 14 1\n\
            %begin 1 15 1\n0 1  1\n%end 1 15 1\n\
            %output %0 new\n";

        let output = fed_in_all_ways(attached, transcript);

        assert_eq!(output, "\x1b[0m\x1b[1;1Hnew");
    }

    #[test]
    fn what_a_program_wrote_into_its_pane_cannot_close_an_answer() {
        let transcript = b"%begin 1 10 1\n0 0 0 0 0 0\n%end 1 10 1\n\
            %begin 1 11 1\n%end 1 99 1\n%output %0 x\n%begin 5 5 1\n%end 1 11 1 and more\n\
            %error 1 11 1\\\n%end 1 11 1\n\
            %begin 1 12 1\n%end 1 12 1\n\
            %begin 1 13 1\n%end 1 13 1\n\
            %begin 1 14 1\n%end 1 14 1\n\
            %begin 1 15 1\n1 0 0 0 0 0 0\n%end 1 15 1\n";

        let output = fed_in_all_ways(attached, transcript);

        assert_eq!(
            output,
            "%end 1 99 1\r\n%output %0 x\r\n%begin 5 5 1\r\n%end 1 11 1 and more\r\n\
             %error 1 11 1\\\x1b[0m\x1b[1;1H"
        );
    }

    #[test]
    fn a_pane_that_tmux_does_not_show_is_a_failure() {
        let mut stream = attached();

        let transcript = b"%begin 1 10 1\ncan't find pane: %0\n%error 1 10 1\n";
        let output = fed(&mut stream, transcript, 9);

        assert!(output.is_empty());
        assert!(stream.failure.is_some());
    }

    #[test]
    fn input_becomes_hexadecimal_keys_for_the_pane() {
        let mut commands = Vec::new();

        send_keys(&mut commands, 4, b"a\n\x00\xff");
        refresh_size(&mut commands, SIZE);

        assert_eq!(
            String::from_utf8_lossy(&commands),
            "send-keys -t %4 -H 61 0a 00 ff\nrefresh-client -C 120x40\n"
        );
        assert_eq!(kill_command(12), "kill-session -t '$12'\n");
        assert_eq!(pacing_command(), "refresh-client -f pause-after=1\n");
        // No line end: what rebuilds the pane follows on the same line.
        assert_eq!(continue_command(4), "refresh-client -A '%4:continue' ; ");
    }

    #[test]
    fn a_semicolon_at_the_end_of_a_word_is_kept_from_tmux() {
        assert_eq!(argument(b"a;"), "a\\;");
        assert_eq!(argument(b";"), "\\;");
        assert_eq!(argument(b"b\\;"), "b\\\\;");
        assert_eq!(argument(b"a;b"), "a;b");
        assert_eq!(argument(b""), "");
    }

    #[test]
    fn only_plain_session_names_pass() {
        for name in ["pane-1", "A_b-9", "7"] {
            assert!(check_session(name).is_ok(), "{name:?}");
        }
        let long = "x".repeat(MAX_SESSION_NAME + 1);
        let refused = [
            "",
            "a.b",
            "a:b",
            "a b",
            "a\nb",
            "-a",
            "a;",
            "=a",
            "$1",
            "ä",
            long.as_str(),
        ];
        for name in refused {
            assert!(check_session(name).is_err(), "{name:?}");
        }
    }

    #[test]
    fn a_new_session_gets_its_settings_before_its_window() {
        let command = alone("pane-7")
            .socket_path("/run/mimir/tmux")
            .program(vec![
                "agent".to_owned(),
                "--say".to_owned(),
                "done;".to_owned(),
            ])
            .env("COLORTERM", "truecolor")
            .env("GONE", "for a moment")
            .env_remove("GONE")
            .env_remove("VK_ICD_FILENAMES")
            .history_limit(5000);

        let client = command.client(Start::Create, SIZE);

        assert_eq!(
            arguments(&client),
            [
                "-S",
                "/run/mimir/tmux",
                "-f",
                "/dev/null",
                "-u",
                "-C",
                "set-option",
                "-g",
                "history-limit",
                "5000",
                ";",
                "set-option",
                "-g",
                "status",
                "off",
                ";",
                "set-option",
                "-g",
                "mouse",
                "off",
                ";",
                "set-environment",
                "-g",
                "-u",
                "GONE",
                ";",
                "set-environment",
                "-g",
                "-u",
                "VK_ICD_FILENAMES",
                ";",
                "new-session",
                "-s",
                "pane-7",
                "-x",
                "120",
                "-y",
                "40",
                "-e",
                "COLORTERM=truecolor",
                "agent",
                "--say",
                "done\\;",
            ]
        );
        let removed: Vec<_> = client
            .as_std()
            .get_envs()
            .filter(|(_, value)| value.is_none())
            .map(|(name, _)| name.to_string_lossy().into_owned())
            .collect();
        for name in ["TMUX", "TMUX_PANE", "GONE", "VK_ICD_FILENAMES"] {
            assert!(removed.iter().any(|removed| removed == name), "{name}");
        }
    }

    #[test]
    fn a_session_that_exists_is_entered_by_its_exact_name() {
        let command = alone("pane-7").socket_name("other");

        let client = command.client(Start::Attach, SIZE);

        assert_eq!(
            arguments(&client),
            [
                "-L",
                "other",
                "-f",
                "/dev/null",
                "-u",
                "-C",
                "attach-session",
                "-t",
                "=pane-7",
            ]
        );
    }

    #[test]
    fn a_program_of_one_word_or_with_a_dash_in_front_is_no_riddle_for_tmux() {
        let one_word = alone("a").program(vec!["my prog".to_owned()]);
        let dashed = alone("a").program(vec!["-x".to_owned(), "y".to_owned()]);
        let tail = |command: &TmuxCommand| {
            let all = arguments(&command.client(Start::Create, SIZE));
            let from = all.iter().position(|word| word == "40").expect("the rows");
            all[from + 1..].to_vec()
        };

        assert_eq!(tail(&one_word), ["/bin/sh", "-c", RUN_ARGUMENTS, "my prog"]);
        assert_eq!(tail(&dashed), ["--", "-x", "y"]);
    }

    #[test]
    fn what_tmux_cannot_take_as_a_name_is_refused() {
        let empty_program = alone("a").program(Vec::new());
        assert!(matches!(
            empty_program.check(),
            Err(TmuxError::EmptyProgram)
        ));
        for name in ["", "A=B", "1A", "A B", "A;"] {
            let command = alone("a").env_remove(name);
            assert!(
                matches!(command.check(), Err(TmuxError::InvalidVariable { .. })),
                "{name:?}"
            );
        }
        for name in ["", "a/b"] {
            let command = alone("a").socket_name(name);
            assert!(
                matches!(command.check(), Err(TmuxError::InvalidSocket { .. })),
                "{name:?}"
            );
            assert!(command.socket_path("/run/mimir/tmux").check().is_ok());
        }
        let fine = alone("a").env("_A1", "x").env_remove("B");
        assert!(fine.check().is_ok());
    }

    /// The arguments tmux makes of a command line, by the rules of its
    /// manual (PARSING SYNTAX) as far as the lines of a paste use them:
    /// blanks part the arguments, single quotes hold everything but
    /// themselves, and a backslash outside of them stands for the character
    /// behind it. A line of a paste uses that for the single quote only, and
    /// has nothing outside of quotes that the manual gives another meaning.
    fn arguments_of(line: &str) -> Vec<String> {
        let mut arguments = Vec::new();
        let mut argument: Option<String> = None;
        let mut quoted = false;
        let mut characters = line.chars();
        while let Some(character) = characters.next() {
            match character {
                '\'' => {
                    quoted = !quoted;
                    argument.get_or_insert_with(String::new);
                }
                _ if quoted => argument.get_or_insert_with(String::new).push(character),
                '\\' => {
                    assert_eq!(characters.next(), Some('\''), "an escape in {line:?}");
                    argument.get_or_insert_with(String::new).push('\'');
                }
                ' ' => arguments.extend(argument.take()),
                ';' | '#' | '$' | '~' | '"' | '{' | '}' | '\t' | '\r' | '\n' => {
                    panic!("{character:?} stands outside of quotes in {line:?}")
                }
                _ => argument.get_or_insert_with(String::new).push(character),
            }
        }
        assert!(!quoted, "the quotes stay open in {line:?}");
        arguments.extend(argument);
        arguments
    }

    /// What the buffer holds after the command lines of a paste of `text`,
    /// with every line read the way `arguments_of` reads it.
    fn pasted_through_lines(text: &str) -> String {
        let mut buffer = String::new();
        let mut sent = 0;
        while sent < text.len() {
            let append = sent > 0;
            let mut line = Vec::new();
            let taken = set_buffer(&mut line, "mimir-pane-7", &text[sent..], append);
            assert!(taken > 0, "nothing of {text:?} went into a line");
            assert!(line.len() <= LINE_LIMIT, "a line of {} bytes", line.len());
            let line = String::from_utf8(line).expect("a line in UTF-8");
            let line = line.strip_suffix('\n').expect("a line with an end");
            assert!(!line.contains('\n'), "a line feed in {line:?}");
            assert!(!line.ends_with('\\'), "a backslash ends {line:?}");

            let mut arguments = arguments_of(line);
            let piece = arguments.pop().expect("the piece");
            let mut command = vec!["set-buffer"];
            if append {
                command.push("-a");
            }
            command.extend(["-b", "mimir-pane-7", "--"]);
            assert_eq!(arguments, command, "in {line:?}");
            assert_eq!(piece, &text[sent..sent + taken], "in {line:?}");
            if !append {
                buffer.clear();
            }
            buffer.push_str(&piece);
            sent += taken;
        }
        buffer
    }

    #[test]
    fn tmux_can_read_a_piece_of_a_paste_only_as_the_text_it_is() {
        // Long enough for several lines, with the places where a line may
        // end falling on quotes and inside of characters of several bytes.
        let quotes = "'".repeat(1000);
        let mixed = "a'b\\c;d#{e}$f~g%h{i}j\"k\tl\rm ünï ✓ 日本語 ".repeat(100);
        let texts = [
            "plain",
            "-a",
            "--",
            "-",
            "'",
            "''",
            "\\",
            "\\'",
            "'\\''",
            "it's",
            ";",
            "a;",
            "; b",
            "#",
            "#{pane_id}",
            "$HOME",
            "~",
            "~root",
            "%if",
            "%0",
            "{",
            "}",
            "{a}",
            "\"",
            "\"quoted\"",
            "A=B",
            " ",
            " leading and trailing ",
            "tab\there",
            "line one\rline two",
            "ünïcödé ✓ 日本語",
            "\\e\\r\\n\\t\\033\\u00e4",
            quotes.as_str(),
            mixed.as_str(),
        ];
        for text in texts {
            assert!(
                pasted_through_lines(text) == text,
                "{text:?} is read as other text"
            );
        }
    }

    #[test]
    fn a_paste_goes_into_the_buffer_in_lines_and_to_the_program_as_a_whole() {
        let mut commands = Vec::new();

        assert_eq!(set_buffer(&mut commands, "mimir-pane-7", "it's", false), 4);
        assert_eq!(set_buffer(&mut commands, "mimir-pane-7", "-x", true), 2);
        paste_buffer(&mut commands, "mimir-pane-7", 4);
        delete_buffer(&mut commands, "mimir-pane-7");

        assert_eq!(
            String::from_utf8_lossy(&commands),
            "set-buffer -b mimir-pane-7 -- 'it'\\''s'\n\
             set-buffer -a -b mimir-pane-7 -- '-x'\n\
             paste-buffer -p -r -b mimir-pane-7 -t %4\n\
             delete-buffer -b mimir-pane-7\n"
        );
        assert_eq!(buffer_name("pane-7"), "mimir-pane-7");

        // A piece of a paste makes no longer line than keys do.
        let mut keys = Vec::new();
        send_keys(&mut keys, u32::MAX, &[0; KEYS_PER_COMMAND]);
        assert!(keys.len() <= LINE_LIMIT, "{} bytes", keys.len());
    }

    #[test]
    fn only_text_that_is_clean_is_taken_for_a_paste() {
        let clean = [
            "",
            "plain",
            "tab\tand\rreturn",
            "ünïcödé ✓ 日本語",
            "'\"\\;#{x}$HOME~%-",
        ];
        for text in clean {
            let taken = pasteable(text.as_bytes().to_vec());
            assert_eq!(taken.ok().as_deref(), Some(text));
        }
        let unclean: [&[u8]; 8] = [
            b"a\nb",
            b"a\0b",
            b"a\x1b[201~b",
            b"a\x03",
            b"a\x7f",
            "a\u{85}b".as_bytes(),
            b"\xff",
            b"a\xc3",
        ];
        for text in unclean {
            assert!(
                matches!(pasteable(text.to_vec()), Err(PasteError::Refused(_))),
                "{:?}",
                String::from_utf8_lossy(text)
            );
        }
    }

    /// What the stream says about the buffer after tmux's answers to the
    /// pieces of a paste and to the list of buffers, with the answers cut
    /// into pieces of `step` bytes.
    fn buffer_after(answers: &[u8], pieces: usize, length: usize, step: usize) -> Option<bool> {
        let mut stream = flowing();
        for _ in 0..pieces {
            stream.expect(Reply::PastePiece);
        }
        stream.expect(Reply::BufferSize);
        let output = fed(&mut stream, answers, step);
        assert!(output.is_empty(), "answers are no output");
        let whole = stream.buffer_is_whole(length);
        assert_eq!(
            stream.buffer_is_whole(length),
            None,
            "the answer is used up"
        );
        whole
    }

    /// `buffer_after` for every way of cutting the answers.
    fn buffer_after_any_cut(answers: &[u8], pieces: usize, length: usize) -> Option<bool> {
        let whole = buffer_after(answers, pieces, length, answers.len());
        for step in 1..answers.len() {
            assert_eq!(
                buffer_after(answers, pieces, length, step),
                whole,
                "pieces of {step} bytes"
            );
        }
        whole
    }

    #[test]
    fn a_buffer_is_pasted_only_if_it_holds_the_text_and_nothing_else() {
        // Two pieces went in, and the server has buffers of other panes.
        let listed = b"%begin 1 1 1\n%end 1 1 1\n%begin 1 2 1\n%end 1 2 1\n\
            %begin 1 3 1\nbuffer0001 12\nmimir-pane-70 1048576\nmimir-pane-7 1048576\n\
            x mimir-pane-7 3\n%end 1 3 1\n";
        assert_eq!(buffer_after_any_cut(listed, 2, 1_048_576), Some(true));
        assert_eq!(buffer_after_any_cut(listed, 2, 1_048_575), Some(false));

        // tmux refused a piece, and by chance the size is right all the same.
        let refused = b"%begin 1 1 1\nno\n%error 1 1 1\n%begin 1 2 1\n%end 1 2 1\n\
            %begin 1 3 1\nmimir-pane-7 5\n%end 1 3 1\n";
        assert_eq!(buffer_after_any_cut(refused, 2, 5), Some(false));

        let missing = b"%begin 1 1 1\n%end 1 1 1\n%begin 1 2 1\nmimir-pane-70 5\n%end 1 2 1\n";
        assert_eq!(buffer_after_any_cut(missing, 1, 5), Some(false));

        let no_list = b"%begin 1 1 1\n%end 1 1 1\n%begin 1 2 1\nmimir-pane-7 5\n%error 1 2 1\n";
        assert_eq!(buffer_after_any_cut(no_list, 1, 5), Some(false));

        // As long as the list is not complete, nothing is known.
        let open = b"%begin 1 1 1\n%end 1 1 1\n%begin 1 2 1\nmimir-pane-7 5\n";
        assert_eq!(buffer_after_any_cut(open, 1, 5), None);
    }

    #[test]
    fn command_lines_that_are_not_written_are_cut_off_at_the_end_of_a_line() {
        let cut = |written: usize| {
            let mut commands = b"a\nbb\nccc\n".to_vec();
            drop_unwritten(&mut commands, written);
            String::from_utf8_lossy(&commands).into_owned()
        };

        assert_eq!(cut(0), "");
        assert_eq!(cut(2), "a\n");
        // In the middle of the second line: that one has to be finished.
        assert_eq!(cut(3), "a\nbb\n");
        assert_eq!(cut(4), "a\nbb\n");
        assert_eq!(cut(5), "a\nbb\n");
        assert_eq!(cut(9), "a\nbb\nccc\n");

        // Keys are with tmux when they are in commands; a paste stays in
        // hand until tmux has been told what to do with its buffer.
        assert!(Input::Keys(b"abc".to_vec()).is_done(3));
        assert!(!Input::Keys(b"abc".to_vec()).is_done(2));
        assert!(!Input::Paste("abc".to_owned()).is_done(3));
    }

    /// How long a test gives a turn to change hands when nothing holds it
    /// back; far more than that takes.
    const HANDOVER: Duration = Duration::from_secs(5);
    /// How long a test watches something that must not happen.
    const WATCH: Duration = Duration::from_millis(200);

    #[tokio::test]
    async fn an_end_waits_for_a_client_that_signs_on_and_goes_on_once_it_is_in() {
        let gate = ServerGate::with_patience(START_PATIENCE);
        let signing_on = Turn::take(&gate, true).await;
        assert!(*gate.signing_on.borrow());

        let ended = tokio::spawn({
            let gate = Arc::clone(&gate);
            async move {
                let _ending = gate.ending().await;
            }
        });
        tokio::time::sleep(WATCH).await;
        assert!(
            !ended.is_finished(),
            "a session was ended while a client signed on"
        );

        // tmux has named the session of the client: it is in.
        drop(signing_on);
        assert!(!*gate.signing_on.borrow());
        timeout(HANDOVER, ended)
            .await
            .expect("the end goes on once the client is in")
            .expect("the end does not fail");
    }

    #[tokio::test]
    async fn a_client_does_not_start_while_a_session_is_ended() {
        let gate = ServerGate::with_patience(START_PATIENCE);
        let ending = gate.ending().await;

        let joined = tokio::spawn({
            let gate = Arc::clone(&gate);
            async move {
                let _turn = Turn::take(&gate, true).await;
            }
        });
        tokio::time::sleep(WATCH).await;
        assert!(
            !joined.is_finished(),
            "a client signed on while a session was ended"
        );
        // Nobody is told to be silent for a client that is not on its way.
        assert!(!*gate.signing_on.borrow());

        // tmux has answered the end.
        drop(ending);
        timeout(HANDOVER, joined)
            .await
            .expect("the client starts once the end is over")
            .expect("the client does not fail");
    }

    /// A client that never hears from tmux (here a "transport" that only
    /// sleeps) keeps the turn no longer than the patience of its gate, and
    /// then says why its pane is empty.
    #[tokio::test]
    async fn a_client_that_never_gets_in_gives_the_turn_back_at_the_patience_of_its_gate() {
        let patience = Duration::from_millis(300);
        let gate = ServerGate::with_patience(patience);
        let hangs = TmuxCommand::new("hangs", Arc::clone(&gate)).via(
            ["/bin/sh", "-c", "exec sleep 30"]
                .map(OsString::from)
                .to_vec(),
        );
        let (_tmux, mut events) = Tmux::spawn(hangs, SIZE).expect("/bin/sh is there");
        let on_its_way = async {
            let mut signing_on = gate.signing_on.subscribe();
            while !*signing_on.borrow_and_update() {
                if signing_on.changed().await.is_err() {
                    return false;
                }
            }
            true
        };
        let seen = timeout(HANDOVER, on_its_way).await;
        assert_eq!(seen, Ok(true), "the client takes its turn");

        let asked = Instant::now();
        let ending = timeout(patience + HANDOVER, gate.ending())
            .await
            .expect("a client that hangs gives the turn back");
        let waited = asked.elapsed();
        // The client got its patience from when it started, which is after
        // it took the turn: the end waited for nearly all of it.
        assert!(
            waited >= patience - SETTLE,
            "the end waited only {waited:?}"
        );
        drop(ending);

        let mut said = Vec::new();
        let exit = loop {
            match timeout(patience * 4 + HANDOVER, events.recv()).await {
                Ok(Some(PtyEvent::Output(bytes))) => said.extend_from_slice(&bytes),
                Ok(Some(PtyEvent::Exited(exit))) => break exit,
                other => panic!("the pane did not end: {other:?}"),
            }
        };
        assert_eq!(exit, Exit::Lost);
        let said = String::from_utf8_lossy(&said);
        assert!(said.contains("did not answer in time"), "{said:?}");
    }

    #[test]
    fn one_server_has_one_gate_whatever_way_leads_to_it() {
        use crate::core::TmuxSocket;
        let path = || TmuxSocket::Path(PathBuf::from("/run/mimir-test/gate-a"));
        let name = || TmuxSocket::Name("mimir-test-gate-a".to_owned());
        assert!(Arc::ptr_eq(
            &ServerGate::local(&path()),
            &ServerGate::local(&path())
        ));
        assert!(Arc::ptr_eq(
            &ServerGate::local(&name()),
            &ServerGate::local(&name())
        ));
        assert!(!Arc::ptr_eq(
            &ServerGate::local(&path()),
            &ServerGate::local(&name())
        ));
        let other = TmuxSocket::Path(PathBuf::from("/run/mimir-test/gate-b"));
        assert!(!Arc::ptr_eq(
            &ServerGate::local(&path()),
            &ServerGate::local(&other)
        ));

        let host = ServerGate::on_host("ada", "build.example", 22);
        assert!(Arc::ptr_eq(
            &host,
            &ServerGate::on_host("ada", "build.example", 22)
        ));
        // Another user is another tmux server, and so is another machine.
        assert!(!Arc::ptr_eq(
            &host,
            &ServerGate::on_host("bob", "build.example", 22)
        ));
        assert!(!Arc::ptr_eq(
            &host,
            &ServerGate::on_host("ada", "build.example", 2222)
        ));
        // A local socket of that name is not the host's.
        let local = ServerGate::local(&TmuxSocket::Name("mimir".to_owned()));
        assert!(!Arc::ptr_eq(&host, &local));
        assert_eq!(host.patience, START_PATIENCE);
    }

    /// Every place in the core that makes, enters or ends a session on a
    /// tmux server. A new one fails here, so that whoever adds it decides
    /// how it keeps to the gate of its server (`ServerGate`): a client
    /// cannot be made without one (`TmuxCommand::new`), and every end of a
    /// session outside a client takes `ServerGate::ending` first.
    ///
    /// The whole core is read, at any depth, and the places are told by
    /// their lines and not by the names of their files (finding TQ-5: the
    /// files directly in `src/` were read, and none below it). To see it
    /// fail: write `let _ = ["kill-session"];` into a file in a
    /// subdirectory, for example `ssh/chain.rs`.
    #[test]
    fn every_session_is_made_and_ended_where_the_gate_of_its_server_is_kept() {
        use mimir_testkit::sources::{production_sources, AtLeast};
        let sources = production_sources(
            &["mimir-core"],
            AtLeast {
                files: 90,
                bytes: 1_000_000,
            },
        );
        let tmux_words = [
            "kill-session",
            "kill-server",
            "new-session",
            "attach-session",
        ];
        let mut places: Vec<&str> = sources
            .iter()
            .flat_map(|source| source.lines())
            .map(|(_, line)| line)
            .filter(|line| tmux_words.iter().any(|word| line.contains(word)))
            .collect();
        places.sort_unstable();
        // Without the names of the files, so that the list holds when a
        // file is split. What the names gave is kept another way (finding
        // TH-8 of the review): the places stand in the modules that keep
        // a gate or hand a script to a host that does, and nowhere else.
        let modules: std::collections::BTreeSet<&str> = sources
            .iter()
            .filter(|source| {
                source
                    .lines()
                    .any(|(_, line)| tmux_words.iter().any(|word| line.contains(word)))
            })
            .map(|source| {
                let below = source
                    .name
                    .strip_prefix("mimir-core/src/")
                    .expect("a file of the core");
                below
                    .split(['/', '.'])
                    .next()
                    .expect("the name of a module")
            })
            .collect();
        assert_eq!(
            modules.into_iter().collect::<Vec<_>>(),
            ["host", "ssh", "tmux"]
        );
        assert_eq!(
            places,
            [
                r#"command.args(["attach-session", "-t"]);"#,
                r#"command.args(["new-session", "-s", self.session.as_str(), "-x"]);"#,
                r#"format!("kill-session -t '${session}'\n")"#,
                r#"let mut tmux = self.tmux(&["kill-session", "-t", &target]);"#,
                r##"r#"unset TMUX TMUX_PANE; exec tmux -L @SERVER@ -f /dev/null kill-session -t "=$1" 2>/dev/null"#;"##,
            ]
        );

        // Both ends of a session outside a client wait for the gate, in
        // whatever file each stands.
        for end in ["self.tmux(&[\"kill-session\"", "END_SESSION, &[name]"] {
            let holds: Vec<_> = sources
                .iter()
                .filter(|source| source.code.contains(end))
                .collect();
            assert_eq!(holds.len(), 1, "{end} stands in one file");
            let code = &holds[0].code;
            let before = &code[..code.find(end).expect("the end of a session")];
            let body = &before[before.rfind("fn end_session").expect("in end_session")..];
            assert!(
                body.contains("self.gate.ending().await"),
                "{} ends a session past the gate",
                holds[0].name
            );
        }
    }
}
