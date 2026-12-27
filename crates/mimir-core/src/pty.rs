//! A program attached to a pseudo terminal.

use std::ffi::{OsStr, OsString};
use std::io;
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::ExitStatus;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;
use std::time::Duration;

pub use mimir_proto::Exit;
use pty_process::{OwnedReadPty, OwnedWritePty};
use rustix::termios::{tcgetattr, tcsetattr, InputModes, OptionalActions};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::Child;
use tokio::sync::{mpsc, watch};
use tokio::time::timeout;

/// Size of the terminal in cells.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PtySize {
    pub columns: u16,
    pub rows: u16,
}

/// What a PTY reports, in order. `Exited` is always the last event.
#[derive(Debug, PartialEq, Eq)]
pub enum PtyEvent {
    Output(Vec<u8>),
    /// Output with what Mimir says about it at places among it: a picture
    /// that is rebuilt from the history of tmux begins and ends. A mark
    /// is an item of its own beside the bytes and never one of them, so
    /// that no program on a host can send one (docs/SPEC.md, "Mimirs
    /// Namen gehören Mimir").
    Marked(Vec<OutputPiece>),
    Exited(Exit),
    /// Said once by a program on a host when it is known whether it runs
    /// in a session there that outlives its pane and its connection: the
    /// session, or `None` if there is none.
    Kept(Option<Kept>),
    /// Said once by a pane on a host whose connection was not made, right
    /// before its `Exited`: why, in Mimir's own words.
    Unreached(mimir_proto::ssh::ConnectFailure),
    /// Said once by a pane on a host whose login with a chosen key went as
    /// the user's settings say, right after the login: which key got in.
    LoggedIn(mimir_proto::ssh::AcceptedKey),
}

/// A piece of [`PtyEvent::Marked`].
#[derive(Debug, PartialEq, Eq)]
pub enum OutputPiece {
    Bytes(Vec<u8>),
    Mark(mimir_proto::PaneMark),
}

/// The bytes among `pieces`, in order: the output without what Mimir says
/// about it.
pub fn bytes_of(pieces: &[OutputPiece]) -> Vec<u8> {
    let mut bytes = Vec::new();
    for piece in pieces {
        if let OutputPiece::Bytes(part) = piece {
            bytes.extend_from_slice(part);
        }
    }
    bytes
}

/// The next event, with output that carries marks as plain output: for
/// whoever reads what a program wrote and has no grid to tell about it.
pub async fn recv_plain(events: &mut mpsc::Receiver<PtyEvent>) -> Option<PtyEvent> {
    match events.recv().await? {
        PtyEvent::Marked(pieces) => Some(PtyEvent::Output(bytes_of(&pieces))),
        event => Some(event),
    }
}

/// The session a program on a host is kept in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Kept {
    /// Its name on Mimir's tmux server of the host.
    pub session: String,
    /// Whether it was there already when the pane entered it.
    pub resumed: bool,
}

#[derive(Debug, thiserror::Error)]
pub enum PtyError {
    #[error("cannot open a pseudo terminal: {0}")]
    Open(#[source] pty_process::Error),
    #[error("cannot start {program}: {source}")]
    Spawn {
        program: String,
        #[source]
        source: pty_process::Error,
    },
    #[error("the program has ended")]
    Closed,
    #[error("the program does not read its input")]
    Busy,
}

/// The program to start, its arguments, directory and environment.
#[derive(Debug, Clone)]
pub struct PtyCommand {
    program: OsString,
    args: Vec<OsString>,
    current_dir: Option<PathBuf>,
    env_clear: bool,
    /// Changes to the environment in order: a value, or `None` to remove.
    env: Vec<(OsString, Option<OsString>)>,
}

impl PtyCommand {
    pub fn new(program: impl AsRef<OsStr>) -> Self {
        Self {
            program: program.as_ref().to_owned(),
            args: Vec::new(),
            current_dir: None,
            env_clear: false,
            env: Vec::new(),
        }
    }

    pub fn arg(mut self, arg: impl AsRef<OsStr>) -> Self {
        self.args.push(arg.as_ref().to_owned());
        self
    }

    pub fn current_dir(mut self, directory: impl AsRef<Path>) -> Self {
        self.current_dir = Some(directory.as_ref().to_owned());
        self
    }

    /// Starts from an empty environment instead of the one of this process.
    pub fn env_clear(mut self) -> Self {
        self.env_clear = true;
        self
    }

    pub fn env(mut self, key: impl AsRef<OsStr>, value: impl AsRef<OsStr>) -> Self {
        self.env
            .push((key.as_ref().to_owned(), Some(value.as_ref().to_owned())));
        self
    }

    /// Takes a variable out of the environment of the program.
    pub fn env_remove(mut self, key: impl AsRef<OsStr>) -> Self {
        self.env.push((key.as_ref().to_owned(), None));
        self
    }
}

/// Output chunks waiting for the consumer. Reading stops while the queue is
/// full, so a program that floods the terminal is slowed down by the kernel
/// instead of filling memory.
const EVENT_QUEUE: usize = 64;
/// Writes waiting for the program.
const INPUT_QUEUE: usize = 64;
/// No further write is taken from the queue while this much input is
/// waiting for a program that does not read.
const MAX_PENDING_INPUT: usize = 1 << 20;
const READ_BUFFER: usize = 1 << 16;
/// After the program has ended: how long to wait for more of its output, and
/// how much of it to take at most. What the program itself wrote is no more
/// than the kernel holds for a terminal, but a background process may keep
/// the terminal open and write for ever.
const DRAIN_IDLE: Duration = Duration::from_millis(50);
const DRAIN_LIMIT: usize = 1 << 20;
/// How long a program gets to end after the hangup before it is killed.
const HANGUP_GRACE: Duration = Duration::from_secs(2);
/// What stands where the number of a program stood once the program has
/// ended. No process ever has this number.
const NO_PROCESS: u32 = 0;

/// The number of a program in a terminal, for as long as the program runs.
#[derive(Debug, Clone)]
pub struct ProcessNumber(Arc<AtomicU32>);

impl ProcessNumber {
    /// The number now; `None` once the program has ended.
    pub fn now(&self) -> Option<u32> {
        let number = self.0.load(Ordering::SeqCst);
        (number != NO_PROCESS).then_some(number)
    }
}

/// A running program in a PTY.
///
/// Dropping it closes the terminal: the program gets a hangup, and a kill if
/// it is still there two seconds later.
pub struct Pty {
    input: mpsc::Sender<Vec<u8>>,
    size: watch::Sender<PtySize>,
    /// The number of the program for as long as it runs; `None` if nobody
    /// is to learn it (`without_process_id`).
    process: Option<Arc<AtomicU32>>,
}

impl Pty {
    /// Starts `command` in a new terminal of the given size. Must be called
    /// inside a tokio runtime; the events arrive from a task of that runtime.
    pub fn spawn(
        command: PtyCommand,
        size: PtySize,
    ) -> Result<(Self, mpsc::Receiver<PtyEvent>), PtyError> {
        // One terminal is opened and its program started at a time, and no
        // other program of Mimir's is started meanwhile: the crate marks
        // Mimir's end as closed on exec only after opening it, and a
        // program started between the two would take that end along
        // (`crate::spawn`).
        // The turn has a deadline and is refused on the core's own task: a
        // start that does not come back holds neither the core nor, for
        // good, whoever starts the next program (finding R2 of the audit of
        // robustness).
        // A test holds a start here, before the turn: the turn is one for
        // the whole program, and a test that held it would keep every other
        // test of the same run from starting anything.
        #[cfg(test)]
        crate::spawn::held::wait(&command.program);
        let turn = crate::spawn::turn().map_err(|refused| PtyError::Open(refused.into()))?;
        let (pty, pts) = pty_process::open().map_err(PtyError::Open)?;
        pty.resize(size.into()).map_err(PtyError::Open)?;
        // A new terminal erases single bytes; Mimir only speaks UTF-8.
        let mut modes = tcgetattr(&pty).map_err(|error| PtyError::Open(error.into()))?;
        modes.input_modes |= InputModes::IUTF8;
        tcsetattr(&pty, OptionalActions::Now, &modes)
            .map_err(|error| PtyError::Open(error.into()))?;

        let mut process = pty_process::Command::new(&command.program).args(&command.args);
        if command.env_clear {
            process = process.env_clear();
        }
        for (key, value) in &command.env {
            process = match value {
                Some(value) => process.env(key, value),
                None => process.env_remove(key),
            };
        }
        if let Some(directory) = &command.current_dir {
            process = process.current_dir(directory);
        }
        // `spawn` takes the program's end of the terminal and closes it in
        // this process, so that the end of the program is seen as end of file.
        let child = process.spawn(pts).map_err(|source| PtyError::Spawn {
            program: command.program.to_string_lossy().into_owned(),
            source,
        })?;
        drop(turn);
        // Known from the start and forgotten at the end: the system gives
        // the number of a program that has ended to another process.
        let process = Arc::new(AtomicU32::new(child.id().unwrap_or(NO_PROCESS)));

        let (reader, writer) = pty.into_split();
        let (events, events_receiver) = mpsc::channel(EVENT_QUEUE);
        let (input, input_receiver) = mpsc::channel(INPUT_QUEUE);
        let (size_sender, size_receiver) = watch::channel(size);
        tokio::spawn(run(Session {
            reader,
            writer,
            child,
            process: Arc::clone(&process),
            input: input_receiver,
            size: size_receiver,
            events,
        }));
        Ok((
            Self {
                input,
                size: size_sender,
                process: Some(process),
            },
            events_receiver,
        ))
    }

    /// The number the system gave the program. `None` once the program has
    /// ended, because the system may give the number to another process
    /// then, and for a program whose number was forgotten
    /// ([`Self::without_process_id`]).
    ///
    /// A number that was read is the program's only while the program
    /// runs: whoever asks the system about it later has to be ready for
    /// another process behind it, or for none.
    pub fn process_id(&self) -> Option<u32> {
        let number = self.process.as_ref()?.load(Ordering::SeqCst);
        (number != NO_PROCESS).then_some(number)
    }

    /// A way to ask for the number of the program later, when the terminal
    /// itself has been handed on: it says `None` from the moment the
    /// program has ended. `None` for a program whose number was forgotten.
    pub fn process(&self) -> Option<ProcessNumber> {
        self.process
            .as_ref()
            .map(|number| ProcessNumber(Arc::clone(number)))
    }

    /// Forgets the number of the program. For a program that only carries
    /// one on another machine (`ssh`): its own number says nothing about
    /// what runs there, and nobody may take it for a process of that
    /// machine.
    pub fn without_process_id(mut self) -> Self {
        self.process = None;
        self
    }

    /// Sends input to the program. Waits while the program is not reading
    /// and too much input is queued already.
    pub async fn write(&self, bytes: Vec<u8>) -> Result<(), PtyError> {
        self.input.send(bytes).await.map_err(|_| PtyError::Closed)
    }

    /// Like `write`, but never waits: if too much input is queued already,
    /// the bytes are refused with `PtyError::Busy`.
    pub fn try_write(&self, bytes: Vec<u8>) -> Result<(), PtyError> {
        self.input.try_send(bytes).map_err(|error| match error {
            mpsc::error::TrySendError::Full(_) => PtyError::Busy,
            mpsc::error::TrySendError::Closed(_) => PtyError::Closed,
        })
    }

    /// Whether the queue of `try_write` is empty.
    pub(crate) fn input_drained(&self) -> bool {
        self.input.capacity() == self.input.max_capacity()
    }

    /// Tells the program the new size of the terminal. Never waits; of
    /// several sizes in quick succession the last one counts.
    pub fn resize(&self, size: PtySize) -> Result<(), PtyError> {
        self.size.send(size).map_err(|_| PtyError::Closed)
    }

    /// Closes the terminal, see the type.
    pub fn close(self) {}
}

impl From<PtySize> for pty_process::Size {
    fn from(size: PtySize) -> Self {
        Self::new(size.rows, size.columns)
    }
}

struct Session {
    reader: OwnedReadPty,
    writer: OwnedWritePty,
    child: Child,
    /// The number of the program, taken away when the program has ended.
    process: Arc<AtomicU32>,
    input: mpsc::Receiver<Vec<u8>>,
    size: watch::Receiver<PtySize>,
    events: mpsc::Sender<PtyEvent>,
}

/// Why the main loop of a session ended.
enum End {
    /// The program ended by itself.
    Exited(io::Result<ExitStatus>),
    /// The owner dropped the `Pty` or stopped reading the events.
    Closed,
}

async fn run(session: Session) {
    let Session {
        mut reader,
        mut writer,
        mut child,
        process,
        mut input,
        mut size,
        events,
    } = session;
    let mut buffer = vec![0; READ_BUFFER];
    // Output that was read but is not in the event queue yet.
    let mut outgoing: Option<Vec<u8>> = None;
    // Input that was accepted but is not written yet, from `written` on.
    let mut pending: Vec<u8> = Vec::new();
    let mut written = 0;
    let mut readable = true;
    let mut input_open = true;

    let end = loop {
        // In this order, not at random: a new size is set before input that
        // was sent after it, and input gets through while output floods.
        tokio::select! {
            biased;
            status = child.wait() => {
                // From here on the number may be another process's: it is
                // taken away before anything else is done or said.
                process.store(NO_PROCESS, Ordering::SeqCst);
                break End::Exited(status);
            }
            changed = size.changed() => match changed {
                Ok(()) => {
                    let new_size = *size.borrow_and_update();
                    // Fails only if the terminal is gone; then the exit follows.
                    let _ = writer.resize(new_size.into());
                }
                // The `Pty` was dropped.
                Err(_) => break End::Closed,
            },
            result = writer.write(&pending[written..]), if written < pending.len() => {
                match result {
                    Ok(count) => written += count,
                    // Nobody has the terminal open any more; drop the input.
                    Err(_) => written = pending.len(),
                }
                if written == pending.len() {
                    pending.clear();
                    written = 0;
                }
            }
            message = input.recv(), if input_open && pending.len() - written < MAX_PENDING_INPUT => {
                match message {
                    Some(bytes) => pending.extend_from_slice(&bytes),
                    None => input_open = false,
                }
            }
            permit = events.reserve(), if outgoing.is_some() => match permit {
                Ok(permit) => {
                    if let Some(bytes) = outgoing.take() {
                        permit.send(PtyEvent::Output(bytes));
                    }
                }
                Err(_) => break End::Closed,
            },
            read = reader.read(&mut buffer), if readable && outgoing.is_none() => match read {
                Ok(count) if count > 0 => outgoing = Some(buffer[..count].to_vec()),
                // End of file, or the error Linux reports once every process
                // has closed the terminal. The program itself may live on.
                _ => readable = false,
            },
        }
    };

    let status = match end {
        End::Exited(status) => {
            // What the program wrote before it ended is still on its way.
            let mut drained = 0;
            loop {
                if let Some(bytes) = outgoing.take() {
                    drained += bytes.len();
                    if events.send(PtyEvent::Output(bytes)).await.is_err() {
                        return;
                    }
                }
                if !readable || drained >= DRAIN_LIMIT {
                    break;
                }
                match timeout(DRAIN_IDLE, reader.read(&mut buffer)).await {
                    Ok(Ok(count)) if count > 0 => outgoing = Some(buffer[..count].to_vec()),
                    _ => break,
                }
            }
            status
        }
        End::Closed => {
            // Closing the terminal sends the hangup.
            drop(reader);
            drop(writer);
            match timeout(HANGUP_GRACE, child.wait()).await {
                Ok(status) => status,
                Err(_) => {
                    let _ = child.start_kill();
                    child.wait().await
                }
            }
        }
    };
    // Also for a program that was closed: it has ended by now.
    process.store(NO_PROCESS, Ordering::SeqCst);
    let exit = match status {
        Ok(status) => match (status.code(), status.signal()) {
            (Some(code), _) => Exit::Code(code),
            (None, Some(signal)) => Exit::Signal(signal),
            (None, None) => Exit::Unknown,
        },
        Err(_) => Exit::Unknown,
    };
    let _ = events.send(PtyEvent::Exited(exit)).await;
}
