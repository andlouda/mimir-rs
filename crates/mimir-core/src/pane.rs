//! One pane: a program in a PTY and the grid its output goes into.

use std::collections::VecDeque;
use std::future::{pending, Future};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use mimir_proto::ssh::ConnectFailure;
use mimir_proto::{ClipboardText, ClosedWhy, ErrorCode, Event, Exit, PaneId, ReadScope, Response};
use mimir_term::{clean_paste, encode_paste, host_may_write, Paste, Terminal, TerminalEvent};
use tokio::sync::{mpsc, oneshot, watch};
use tokio::time::{sleep_until, timeout, Instant};

use crate::input_latch::{InputLatch, Stamp};
use crate::pty::{Kept, ProcessNumber, Pty, PtyError, PtyEvent, PtySize};
use crate::reading;
use crate::tmux::{PasteError, Tmux};

/// Why text that may only go in as pasted text was not sent.
const NOT_BRACKETED: &str =
    "the program in the pane does not take pasted text now; nothing was sent";
/// The same in a session of tmux, where this terminal is not the one that
/// knows: it saw the program ask for the marks only if it was there at the
/// time, not after coming back to the session.
pub(crate) const MARKS_NOT_SEEN: &str =
    "the program in the pane does not take pasted text now, as far as Mimir has seen since it \
     came to this session; nothing was sent";
/// Why text that may only go in as pasted text was not sent to a program
/// on the alternate screen.
pub(crate) const ON_ALTERNATE_SCREEN: &str =
    "the program in the pane is on the alternate screen now; nothing was sent";

/// Commands waiting for a pane.
const COMMAND_QUEUE: usize = 64;
/// A pane stops reading from its program while this many of its events
/// wait for the client.
const OUTBOX_LIMIT: usize = 8;
/// Output that is waiting already goes into one event, up to this size.
const COALESCE_LIMIT: usize = 256 * 1024;
/// How many pieces of output that arrive after the terminal was closed to
/// clients are closed as well: what the program wrote before the user
/// lifted the isolation and Mimir had not read yet (`docs/SPEC.md`,
/// "Isolation: was über ein Terminal hinaus gilt", finding I8 of the audit
/// of the isolation). Counted, not timed: a read takes what a pipe holds,
/// and the second one what stood behind a full one.
pub const CLOSED_TAIL: u8 = 2;
/// How many waiting pieces of output a pane takes at most in the one pass
/// before it closes its terminal to clients, whether or not the client has
/// room for them: output that waits when the isolation is lifted is of
/// before it (finding IK-10 of the review). Bounded, so that a program
/// that writes without end does not hold the pane in that pass.
const TAKEN_BEFORE_CLOSING: usize = 16;
/// How long a closing pane tries to deliver its last events.
const LAST_EVENTS_PATIENCE: Duration = Duration::from_secs(5);

/// What the core asks of a pane. Every command carries where its answer goes.
pub(crate) enum Command {
    Input {
        bytes: Vec<u8>,
        /// Whose it is, and when it entered the core.
        stamp: Stamp,
        reply: oneshot::Sender<Response>,
    },
    Paste {
        text: String,
        confirmed: bool,
        /// Only between the paste marks, or not at all
        /// (`Request::PasteAsText`).
        marked_only: bool,
        stamp: Stamp,
        reply: oneshot::Sender<Response>,
    },
    Resize {
        size: PtySize,
        cell_size: (u16, u16),
        reply: oneshot::Sender<Response>,
    },
    Read {
        scope: ReadScope,
        lines: Option<u32>,
        since: Option<u64>,
        reply: oneshot::Sender<Response>,
    },
    /// Wakes the pane to do what [`PaneHandle::close_to_clients`] wants.
    CloseToClients { reply: oneshot::Sender<Response> },
}

impl Command {
    /// Whose input this is and when it entered the core; `None` if it is
    /// none.
    fn stamp(&self) -> Option<Stamp> {
        match self {
            Self::Input { stamp, .. } | Self::Paste { stamp, .. } => Some(*stamp),
            _ => None,
        }
    }

    pub(crate) fn reply(self, response: Response) {
        let (Self::Input { reply, .. }
        | Self::Paste { reply, .. }
        | Self::Resize { reply, .. }
        | Self::Read { reply, .. }
        | Self::CloseToClients { reply }) = self;
        let _ = reply.send(response);
    }
}

/// What runs the program of a pane.
pub(crate) enum Backend {
    /// A terminal of its own. The program ends with the pane.
    Pty(Pty),
    /// A tmux session. The program can outlive the pane.
    Tmux(Tmux),
    /// A program that comes in two steps, one after the other in the same
    /// pane: first `ssh` making the connection in a terminal of its own,
    /// where the user sees what it asks, then the session on the host.
    Staged(Staged),
}

/// The step a staged program is at, shared with whoever moves it on.
struct Stage {
    /// What runs right now; nothing before the first step has started.
    now: Option<Backend>,
    /// The size the pane has, for the step that comes next.
    size: PtySize,
    /// How the pane was closed, if it was: a step that comes later is
    /// closed the same way instead of being started.
    closed: Option<Closing>,
}

/// The pane's end of a staged program.
pub(crate) struct Staged {
    stage: Arc<Mutex<Stage>>,
    /// Says that the pane was closed; dropped with the pane's end, it says
    /// the same.
    closed: watch::Sender<bool>,
}

/// The end of whoever starts the steps.
pub(crate) struct Stages {
    stage: Arc<Mutex<Stage>>,
    closed: watch::Receiver<bool>,
}

impl Staged {
    /// A staged program without a step yet, for a pane of this size.
    pub(crate) fn new(size: PtySize) -> (Self, Stages) {
        let stage = Arc::new(Mutex::new(Stage {
            now: None,
            size,
            closed: None,
        }));
        let (closed, told) = watch::channel(false);
        (
            Self {
                stage: Arc::clone(&stage),
                closed,
            },
            Stages {
                stage,
                closed: told,
            },
        )
    }

    fn stage(&self) -> MutexGuard<'_, Stage> {
        self.stage.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Stages {
    /// Does `work` for the next step, unless the pane is closed before it
    /// is done: then `None`, at once, and what `work` had begun is dropped.
    /// Work for a pane that is closed already is not begun.
    pub(crate) async fn unless_closed<T>(&self, work: impl Future<Output = T>) -> Option<T> {
        let mut told = self.closed.clone();
        let closed = async {
            let _ = told.wait_for(|closed| *closed).await;
        };
        tokio::select! {
            biased;
            () = closed => None,
            done = work => Some(done),
        }
    }

    /// Makes `next` the step that runs. If the pane was closed meanwhile,
    /// `next` is closed the way the pane was and `false` comes back.
    pub(crate) fn go_on(&self, next: Backend) -> bool {
        let mut stage = self.stage.lock().unwrap_or_else(PoisonError::into_inner);
        match stage.closed {
            Some(closing) => {
                drop(stage);
                next.close(closing);
                false
            }
            None => {
                // The pane may have changed its size during the step before.
                let _ = next.resize(stage.size);
                stage.now = Some(next);
                true
            }
        }
    }

    /// The step that ran has ended: until the next one runs, nothing
    /// takes input.
    pub(crate) fn pause(&self) {
        let ended = self
            .stage
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .now
            .take();
        drop(ended);
    }

    /// Whether the pane was closed in a way that leaves its program
    /// running: the core stopped. A pane that was closed for good, or not
    /// at all, was not.
    pub(crate) fn was_left(&self) -> bool {
        let stage = self.stage.lock().unwrap_or_else(PoisonError::into_inner);
        matches!(stage.closed, Some(Closing::Leave))
    }

    /// The size the pane has now.
    pub(crate) fn size(&self) -> PtySize {
        self.stage
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .size
    }
}

/// What becomes of the program when its pane goes.
#[derive(Clone, Copy)]
pub(crate) enum Closing {
    /// The pane was closed: the program ends.
    End,
    /// The core stops: a program in a tmux session keeps running, for the
    /// next core to find it.
    Leave,
}

impl Backend {
    pub(crate) fn try_write(&self, bytes: Vec<u8>) -> Result<(), PtyError> {
        match self {
            Backend::Pty(pty) => pty.try_write(bytes),
            Backend::Tmux(tmux) => tmux.try_write(bytes),
            Backend::Staged(staged) => match &staged.stage().now {
                Some(now) => now.try_write(bytes),
                // Between two steps nothing reads.
                None => Err(PtyError::Busy),
            },
        }
    }

    /// Whether all input that was taken has left the queue. Between two
    /// steps nothing takes any, so nothing has.
    fn input_drained(&self) -> bool {
        match self {
            Backend::Pty(pty) => pty.input_drained(),
            Backend::Tmux(tmux) => tmux.input_drained(),
            Backend::Staged(staged) => staged
                .stage()
                .now
                .as_ref()
                .is_some_and(Backend::input_drained),
        }
    }

    pub(crate) fn resize(&self, size: PtySize) -> Result<(), PtyError> {
        match self {
            Backend::Pty(pty) => pty.resize(size),
            Backend::Tmux(tmux) => tmux.resize(size),
            Backend::Staged(staged) => {
                let mut stage = staged.stage();
                stage.size = size;
                match &stage.now {
                    Some(now) => now.resize(size),
                    None => Ok(()),
                }
            }
        }
    }

    /// The number of the program, if it runs in a terminal of its own on
    /// this machine. In a session the program is tmux's and not this
    /// process's, and a staged program is on its way to a host or runs
    /// there: for those the host is asked.
    pub(crate) fn process_id(&self) -> Option<u32> {
        match self {
            Backend::Pty(pty) => pty.process_id(),
            Backend::Tmux(_) | Backend::Staged(_) => None,
        }
    }

    /// A way to ask for that number later, when the backend is with its
    /// pane.
    pub(crate) fn process(&self) -> Option<ProcessNumber> {
        match self {
            Backend::Pty(pty) => pty.process(),
            Backend::Tmux(_) | Backend::Staged(_) => None,
        }
    }

    /// Whether Mimir is the terminal the program talks to and has to answer
    /// its queries. In a tmux session tmux is, and answers itself.
    fn answers_queries(&self) -> bool {
        match self {
            Backend::Pty(_) => true,
            Backend::Tmux(_) => false,
            Backend::Staged(staged) => staged
                .stage()
                .now
                .as_ref()
                .is_some_and(Backend::answers_queries),
        }
    }

    /// Whether the program is in a tmux session right now.
    pub(crate) fn in_tmux(&self) -> bool {
        match self {
            Backend::Pty(_) => false,
            Backend::Tmux(_) => true,
            Backend::Staged(staged) => staged.stage().now.as_ref().is_some_and(Backend::in_tmux),
        }
    }

    /// Hands text to tmux as pasted text; `None` if the program is in no
    /// tmux session.
    fn paste_through_tmux(&self, text: Vec<u8>) -> Option<Result<(), PasteError>> {
        match self {
            Backend::Pty(_) => None,
            Backend::Tmux(tmux) => Some(tmux.paste(text)),
            Backend::Staged(staged) => staged
                .stage()
                .now
                .as_ref()
                .and_then(|now| now.paste_through_tmux(text)),
        }
    }

    /// The witness that tmux itself ended the session of the program when
    /// the pane was closed (`Tmux::kill_witness`); `None` for a program in
    /// no tmux session. To be taken before [`Backend::close`].
    pub(crate) fn kill_witness(&self) -> Option<Arc<AtomicBool>> {
        match self {
            Backend::Pty(_) => None,
            Backend::Tmux(tmux) => Some(tmux.kill_witness()),
            Backend::Staged(staged) => staged.stage().now.as_ref().and_then(Backend::kill_witness),
        }
    }

    /// Which session of tmux the program is in, once its client has heard it
    /// (`Tmux::entered`); `None` for a program that is on its way into none.
    pub(crate) fn entered(&self) -> Option<watch::Receiver<Option<crate::tmux::Entered>>> {
        match self {
            Backend::Tmux(tmux) => Some(tmux.entered()),
            Backend::Pty(_) | Backend::Staged(_) => None,
        }
    }

    pub(crate) fn close(self, closing: Closing) {
        match (self, closing) {
            (Backend::Pty(pty), _) => pty.close(),
            (Backend::Tmux(tmux), Closing::End) => tmux.kill(),
            (Backend::Tmux(tmux), Closing::Leave) => tmux.detach(),
            (Backend::Staged(staged), closing) => {
                let now = {
                    let mut stage = staged.stage();
                    stage.closed = Some(closing);
                    stage.now.take()
                };
                staged.closed.send_replace(true);
                if let Some(now) = now {
                    now.close(closing);
                }
            }
        }
    }
}

/// What became of bytes for the program, as the client hears it.
fn written(result: Result<(), PtyError>) -> Response {
    match result {
        Ok(()) => Response::Done,
        Err(PtyError::Busy) => Response::Error {
            code: ErrorCode::Busy,
            message: "the program does not read its input".to_owned(),
        },
        Err(_) => Response::Error {
            code: ErrorCode::Exited,
            message: "the program of the pane has ended".to_owned(),
        },
    }
}

/// The answer to input that comes after input that was refused: see
/// [`crate::input_latch`].
pub(crate) fn input_held() -> Response {
    Response::Error {
        code: ErrorCode::Busy,
        message: "input before this was not taken, so this is not either; wait a moment".to_owned(),
    }
}

/// The wish to close a pane, and where the answer goes.
type CloseRequest = (Closing, oneshot::Sender<Response>);

/// The core's end of a pane.
pub(crate) struct PaneHandle {
    commands: mpsc::Sender<Command>,
    /// Input the queue of the pane had no room for ([`InputLatch`]).
    input: Mutex<InputLatch>,
    close: oneshot::Sender<CloseRequest>,
    /// Whether the program of the pane runs in a tmux session right now,
    /// as the pane last knew: from the start for a session on this
    /// machine, once it is in its session for one on a host, and no more
    /// once the program has ended or the way to it is lost.
    in_session: Arc<AtomicBool>,
    /// What the terminal of the pane holds is to be kept from clients; the
    /// pane does it before it answers the next read at the latest.
    to_close: Arc<AtomicBool>,
    /// Set by the pane before it answers its closing, if tmux itself ended
    /// its session then: see [`PaneHandle::session_killed`].
    session_killed: Arc<AtomicBool>,
}

impl PaneHandle {
    /// To be taken before [`PaneHandle::close`] and read after its answer:
    /// whether the pane was closed with [`Closing::End`] and tmux itself
    /// then ended the session of its program, as the pane's own client of
    /// tmux witnessed it (`Tmux::kill_witness`). `false` says nothing: the
    /// session may be over or not.
    pub(crate) fn session_killed(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.session_killed)
    }

    /// Keeps everything the pane shows and has in its scrollback now from
    /// clients: its isolation was lifted. Holds also where the pane has no
    /// room for another command: then the next read closes it first.
    pub(crate) fn close_to_clients(&self) {
        self.to_close.store(true, Ordering::SeqCst);
        let (reply, _) = oneshot::channel();
        self.send(Command::CloseToClients { reply });
    }

    /// Hands a command to the pane without waiting.
    pub(crate) fn send(&self, command: Command) {
        let stamp = command.stamp();
        let mut input = self.input.lock().unwrap_or_else(PoisonError::into_inner);
        let drained = self.commands.capacity() == self.commands.max_capacity();
        if stamp.is_some_and(|stamp| !input.lets_in(drained, stamp)) {
            return command.reply(input_held());
        }
        match self.commands.try_send(command) {
            Ok(()) => {}
            Err(mpsc::error::TrySendError::Full(command)) => {
                if let Some(stamp) = stamp {
                    input.refused(stamp);
                }
                command.reply(Response::Error {
                    code: ErrorCode::Busy,
                    message: "the pane has too many requests waiting".to_owned(),
                });
            }
            Err(mpsc::error::TrySendError::Closed(command)) => command.reply(Response::Error {
                code: ErrorCode::UnknownPane,
                message: "the pane is gone".to_owned(),
            }),
        }
    }

    /// Ends the pane, and its program as `closing` says. `reply` gets
    /// `Response::Done` once that is done.
    pub(crate) fn close(self, closing: Closing, reply: oneshot::Sender<Response>) {
        let _ = self.close.send((closing, reply));
    }

    /// Whether the program runs in a tmux session right now: only then can
    /// the pane go while the program runs on.
    pub(crate) fn in_session(&self) -> bool {
        self.in_session.load(Ordering::SeqCst)
    }
}

/// How a pane begins, beyond what its terminal and its program say.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Begins {
    /// Its session was isolated when it was shown last: the pane says so
    /// in front of its own first word.
    pub(crate) isolated: bool,
    /// It enters a session a pane ran isolated in, or one nobody can say
    /// that of: everything up to the moment it is in the session is closed
    /// to clients. A pane of this machine is in its session from its first
    /// byte, and its terminal is closed when it is handed over; a pane on
    /// a host closes when it hears that it is in its session.
    pub(crate) closed: Option<ClosedWhy>,
}

/// Starts a pane. `clipboard_write` says whether its program may put text
/// into the clipboard (OSC 52): only the SSH profile of the pane can allow
/// it. The grid has to be made with the same permission; a write is
/// passed on only if both allow it.
pub(crate) fn start(
    id: PaneId,
    terminal: Terminal,
    backend: Backend,
    pty_events: mpsc::Receiver<PtyEvent>,
    events: mpsc::Sender<Event>,
    clipboard_write: bool,
    begins: Begins,
) -> PaneHandle {
    let (commands, commands_receiver) = mpsc::channel(COMMAND_QUEUE);
    let (close, close_receiver) = oneshot::channel();
    // A staged program is in no session before it has reached one.
    let in_session = Arc::new(AtomicBool::new(backend.in_tmux()));
    let mut outbox = VecDeque::new();
    // A pane whose session the user had isolated says so in front of its
    // own first word, through the same queue: nobody hears of the pane
    // before they heard that (finding C10 of the review of 24 December
    // 2026).
    if begins.isolated {
        outbox.push_back(Event::PaneWasIsolated { pane: id });
    }
    outbox.push_back(Event::PaneOpened {
        pane: id,
        columns: terminal.columns() as u16,
        rows: terminal.screen_lines() as u16,
    });
    // A pane whose terminal begins closed to clients (it enters a session
    // in which a pane ran isolated) says so right behind its own first
    // word, in the same queue: the window's copy is closed before any
    // output of the pane reaches it.
    let begins_closed = terminal.was_closed_to_clients();
    if begins_closed {
        outbox.push_back(Event::PaneClosedToClients {
            pane: id,
            why: begins.closed.unwrap_or(ClosedWhy::Entered),
        });
    }
    let to_close = Arc::new(AtomicBool::new(false));
    let session_killed = Arc::new(AtomicBool::new(false));
    let pane = Pane {
        id,
        terminal,
        backend: Some(backend),
        outbox,
        exit_reported: false,
        in_session: Arc::clone(&in_session),
        to_close: Arc::clone(&to_close),
        session_killed: Arc::clone(&session_killed),
        close_tail: 0,
        closes_on_entering: begins.closed.filter(|_| !begins_closed),
        clipboard_write,
        input: InputLatch::default(),
        answers: Vec::new(),
        answers_since: None,
    };
    tokio::spawn(pane.run(pty_events, events, commands_receiver, close_receiver));
    PaneHandle {
        commands,
        input: Mutex::new(InputLatch::default()),
        close,
        in_session,
        to_close,
        session_killed,
    }
}

struct Pane {
    id: PaneId,
    terminal: Terminal,
    /// `None` once the program has ended.
    backend: Option<Backend>,
    /// Events for the client, oldest first.
    outbox: VecDeque<Event>,
    exit_reported: bool,
    /// Shared with the handle: see `PaneHandle::in_session`.
    in_session: Arc<AtomicBool>,
    /// Shared with the handle: see `PaneHandle::to_close`.
    to_close: Arc<AtomicBool>,
    /// Shared with the handle: see `PaneHandle::session_killed`.
    session_killed: Arc<AtomicBool>,
    /// How many of the next pieces of output are closed to clients as they
    /// arrive ([`CLOSED_TAIL`]).
    close_tail: u8,
    /// The pane is on its way into a session on a host that a pane ran
    /// isolated in (`crate::isolated_panes`): everything up to the moment
    /// the pane is in its session is closed to clients ([`Pane::kept`]),
    /// whatever the host said of whether the session was there before.
    closes_on_entering: Option<ClosedWhy>,
    /// Whether the program may put text into the clipboard.
    clipboard_write: bool,
    /// Input the program had no room for ([`InputLatch`]).
    input: InputLatch,
    /// What the terminal owes the program: answers to its questions that
    /// came while the user's input was held. They go in with the next
    /// input that does, in front of it ([`Pane::hand_over`]; finding D14 of
    /// the review of 24 December 2026). At most [`ANSWERS_KEPT`] bytes, and
    /// none older than [`ANSWER_AGE`].
    answers: Vec<u8>,
    /// When the oldest of these answers came.
    answers_since: Option<Instant>,
}

/// The most bytes of answers of the terminal that wait for a hold to end.
/// An answer is a few bytes; a program that asks without end while nothing
/// goes in does not fill the memory.
const ANSWERS_KEPT: usize = 1024;

/// How long an answer of the terminal waits for a hold to end. A program
/// that asked and has given up since would get it as something typed, in
/// front of the user's next key (finding E14 of the third review of 24
/// December 2026).
const ANSWER_AGE: Duration = Duration::from_secs(2);

impl Pane {
    async fn run(
        mut self,
        mut pty_events: mpsc::Receiver<PtyEvent>,
        events: mpsc::Sender<Event>,
        mut commands: mpsc::Receiver<Command>,
        mut close: oneshot::Receiver<CloseRequest>,
    ) {
        let reply = loop {
            let deadline = self.terminal.sync_deadline().map(Instant::from_std);
            let sync_timeout = async {
                match deadline {
                    Some(deadline) => sleep_until(deadline).await,
                    None => pending().await,
                }
            };
            tokio::select! {
                request = &mut close => break request.ok(),
                command = commands.recv() => match command {
                    Some(command) => self.command(command, &mut pty_events),
                    // The core dropped its end; a close request comes with
                    // that and may be waiting already.
                    None => break close.try_recv().ok(),
                },
                permit = events.reserve(), if !self.outbox.is_empty() => match permit {
                    Ok(permit) => {
                        if let Some(event) = self.outbox.pop_front() {
                            permit.send(event);
                        }
                    }
                    // Nobody listens any more.
                    Err(_) => break None,
                },
                event = pty_events.recv(),
                    if self.backend.is_some() && self.outbox.len() < OUTBOX_LIMIT =>
                {
                    self.pty_event(event, &mut pty_events);
                }
                () = sync_timeout => self.mark(mimir_proto::PaneMark::UpdateEnds),
            }
        };
        self.close(reply, pty_events, events).await;
    }

    /// Takes what the program of the pane said next; `None` if it says
    /// nothing any more.
    fn pty_event(&mut self, event: Option<PtyEvent>, pty_events: &mut mpsc::Receiver<PtyEvent>) {
        match event {
            Some(PtyEvent::Output(bytes)) => self.output(bytes, pty_events),
            Some(PtyEvent::Marked(pieces)) => self.marked(pieces),
            Some(PtyEvent::Exited(exit)) => self.exited(exit),
            Some(PtyEvent::Kept(kept)) => self.kept(kept),
            Some(PtyEvent::Unreached(failure)) => self.unreached(failure),
            Some(PtyEvent::LoggedIn(key)) => self.logged_in(key),
            None => self.exited(Exit::Unknown),
        }
    }

    /// Takes a command. If the terminal is to be closed to clients, what
    /// the program wrote before lands before the mark, not behind it: the
    /// pane takes what waits first (finding I8 of the audit of the
    /// isolation).
    fn command(&mut self, command: Command, pty_events: &mut mpsc::Receiver<PtyEvent>) {
        if self.to_close.load(Ordering::SeqCst) {
            self.take_what_waits(pty_events);
        }
        self.handle(command);
    }

    /// Takes what of the program waits already, at most
    /// [`TAKEN_BEFORE_CLOSING`] pieces, also where the client has no room
    /// for more events: called right before what the terminal holds is
    /// closed to clients. Never waits.
    fn take_what_waits(&mut self, pty_events: &mut mpsc::Receiver<PtyEvent>) {
        for _ in 0..TAKEN_BEFORE_CLOSING {
            if self.backend.is_none() {
                break;
            }
            match pty_events.try_recv() {
                Ok(event) => self.pty_event(Some(event), pty_events),
                Err(_) => break,
            }
        }
    }

    /// Closes everything the terminal holds now to clients, and says so
    /// to the window at this place of the stream of the pane, right
    /// behind the output before it: a typed word of the core's own, never
    /// bytes in the output, which a host could send as well (finding
    /// IK2-3 of the second review). The window closes its copy when it
    /// takes the event, in the order of the stream.
    ///
    /// Output an open synchronized update holds back is of before this place
    /// too: the update ends first, in every grid, or it would land behind it.
    pub(super) fn close_to_clients(&mut self, why: ClosedWhy) {
        if self.terminal.sync_deadline().is_some() {
            self.mark(mimir_proto::PaneMark::UpdateEnds);
        }
        self.terminal.close_to_clients();
        self.outbox
            .push_back(Event::PaneClosedToClients { pane: self.id, why });
    }

    /// Takes output of the program: into the grid, and on to the client.
    fn output(&mut self, mut bytes: Vec<u8>, pty_events: &mut mpsc::Receiver<PtyEvent>) {
        let mut exit = None;
        let mut kept = None;
        let mut unreached = None;
        let mut logged_in = None;
        let mut marked = None;
        while bytes.len() < COALESCE_LIMIT {
            match pty_events.try_recv() {
                Ok(PtyEvent::Output(more)) => bytes.extend_from_slice(&more),
                // In its order: after the output before it.
                Ok(PtyEvent::Marked(pieces)) => {
                    marked = Some(pieces);
                    break;
                }
                Ok(PtyEvent::Exited(status)) => {
                    exit = Some(status);
                    break;
                }
                // Said after the output before it, and before any after.
                Ok(PtyEvent::Kept(is_kept)) => {
                    kept = Some(is_kept);
                    break;
                }
                // Said after the output before it, and right before the end.
                Ok(PtyEvent::Unreached(failure)) => {
                    unreached = Some(failure);
                    break;
                }
                // Said after the output of the login, before any after.
                Ok(PtyEvent::LoggedIn(key)) => {
                    logged_in = Some(key);
                    break;
                }
                Err(_) => break,
            }
        }
        self.fed(bytes);
        if let Some(pieces) = marked {
            self.marked(pieces);
        }
        if let Some(kept) = kept {
            self.kept(kept);
        }
        if let Some(failure) = unreached {
            self.unreached(failure);
        }
        if let Some(key) = logged_in {
            self.logged_in(key);
        }
        if let Some(exit) = exit {
            self.exited(exit);
        }
    }

    /// Tells the client whether the pane is kept in a session, and in
    /// which.
    fn kept(&mut self, kept: Option<Kept>) {
        self.in_session.store(kept.is_some(), Ordering::SeqCst);
        let (session, resumed) = match kept {
            Some(kept) => (Some(kept.session), kept.resumed),
            None => (None, false),
        };
        // Said before the first byte of the session: what the pane showed
        // of its login is closed, and the picture tmux rebuilds next is
        // closed with its end (`PaneMark::PictureEnds`). Whether the
        // host said the session was there before is not asked: that answer
        // is empty when the host could not be asked (finding IK-2 of the
        // review), and a session that is new loses an empty picture.
        if let (Some(why), true) = (self.closes_on_entering, session.is_some()) {
            self.close_to_clients(why);
        }
        self.outbox.push_back(Event::PaneKept {
            pane: self.id,
            session,
            resumed,
        });
    }

    /// Tells the client why the connection of a pane on a host was not
    /// made. Nothing of it goes into the terminal: what a client reads of
    /// the pane stays what `ssh` said.
    fn unreached(&mut self, failure: ConnectFailure) {
        self.outbox.push_back(Event::PaneUnreached {
            pane: self.id,
            failure,
        });
    }

    /// Tells the client which key got in where a login with a chosen key
    /// went as the user's settings say. Nothing of it goes into the
    /// terminal.
    fn logged_in(&mut self, key: mimir_proto::ssh::AcceptedKey) {
        self.outbox
            .push_back(Event::PaneLoggedIn { pane: self.id, key });
    }

    /// Carries out what the program asked of the terminal.
    fn apply(&mut self, requests: Vec<TerminalEvent>) {
        let mut answer = Vec::new();
        let mut title = None;
        let mut bell = false;
        // Of many writes to one place only the last counts.
        let mut clipboard = None;
        let mut primary = None;
        for request in requests {
            match request {
                TerminalEvent::Reply(bytes) => answer.extend_from_slice(&bytes),
                TerminalEvent::Title(new) => title = Some(new),
                TerminalEvent::Bell => bell = true,
                // Only where the profile allows it, and only text by the
                // rules of `host_may_write`; anything else is dropped
                // without a word to the program.
                TerminalEvent::ClipboardWrite {
                    primary: to_primary,
                    text,
                } => {
                    if self.clipboard_write && host_may_write(&text) {
                        if to_primary {
                            primary = Some(text);
                        } else {
                            clipboard = Some(text);
                        }
                    }
                }
            }
        }
        if !answer.is_empty() {
            if let Some(backend) = self
                .backend
                .as_ref()
                .filter(|backend| backend.answers_queries())
            {
                // A program that asks without ever reading the answers gets
                // no further ones once the queue is full. And none while
                // input of the user's is held: the answer would land behind
                // the beginning of their line (finding C8 of the review of
                // 24 December 2026). An answer holds nobody out. It is not
                // lost either: the program may be waiting for it, so it
                // goes in with the next input that does (finding D14).
                let stamp = Stamp::now(crate::input_latch::InputSource::Reply);
                if self.input.lets_in(backend.input_drained(), stamp) {
                    let _ = backend.try_write(answer);
                } else if self.answers.len() + answer.len() <= ANSWERS_KEPT {
                    self.drop_old_answers();
                    self.answers.extend_from_slice(&answer);
                    self.answers_since.get_or_insert_with(Instant::now);
                }
            }
        }
        // Of many titles or bells in one piece of output only the last
        // title and one bell matter.
        if let Some(title) = title {
            self.outbox.push_back(Event::Title {
                pane: self.id,
                title,
            });
        }
        if bell {
            self.outbox.push_back(Event::Bell { pane: self.id });
        }
        for (to_primary, text) in [(false, clipboard), (true, primary)] {
            if let Some(text) = text {
                self.outbox.push_back(Event::ClipboardWrite {
                    pane: self.id,
                    primary: to_primary,
                    text: ClipboardText::new(text),
                });
            }
        }
    }

    fn exited(&mut self, exit: Exit) {
        self.in_session.store(false, Ordering::SeqCst);
        self.backend = None;
        self.exit_reported = true;
        self.outbox.push_back(Event::PaneExited {
            pane: self.id,
            exit,
        });
    }

    fn handle(&mut self, command: Command) {
        if self.to_close.swap(false, Ordering::SeqCst) {
            self.close_to_clients(ClosedWhy::Lifted);
            self.close_tail = CLOSED_TAIL;
        }
        match command {
            Command::CloseToClients { reply } => {
                let _ = reply.send(Response::Done);
            }
            Command::Input {
                bytes,
                stamp,
                reply,
            } => {
                let _ = reply.send(self.write(bytes, stamp));
            }
            Command::Paste {
                text,
                confirmed,
                marked_only,
                stamp,
                reply,
            } => {
                let response = if marked_only {
                    self.paste_marked(&text, stamp)
                } else {
                    self.paste(&text, confirmed, stamp)
                };
                let _ = reply.send(response);
            }
            Command::Resize {
                size,
                cell_size,
                reply,
            } => {
                self.terminal.resize(size.columns.into(), size.rows.into());
                self.terminal.set_cell_size(cell_size.0, cell_size.1);
                if let Some(backend) = &self.backend {
                    let _ = backend.resize(size);
                }
                let resized = Event::Resized {
                    pane: self.id,
                    columns: self.terminal.columns() as u16,
                    rows: self.terminal.screen_lines() as u16,
                };
                // Of several sizes in a row the client only needs the last.
                match self.outbox.back_mut() {
                    Some(last @ Event::Resized { .. }) => *last = resized,
                    _ => self.outbox.push_back(resized),
                }
                let _ = reply.send(Response::Done);
            }
            Command::Read {
                scope,
                lines,
                since,
                reply,
            } => {
                // Cut on rows, with private keys found on all the pane keeps.
                let piece = reading::read(&self.terminal, scope, lines, since);
                let _ = reply.send(Response::PaneContent {
                    text: piece.text,
                    columns: self.terminal.columns() as u16,
                    rows: self.terminal.screen_lines() as u16,
                    complete: piece.complete,
                    marker: piece.marker,
                    blanked: u32::try_from(piece.blanked).unwrap_or(u32::MAX),
                });
            }
        }
    }

    /// Sends bytes to the program without waiting.
    fn write(&mut self, bytes: Vec<u8>, stamp: Stamp) -> Response {
        self.hand_over(stamp, |backend| backend.try_write(bytes))
    }

    /// Forgets the answers that wait if the oldest of them is too old: they
    /// belong together, and nobody waits for them any more.
    fn drop_old_answers(&mut self) {
        if self
            .answers_since
            .is_some_and(|since| since.elapsed() > ANSWER_AGE)
        {
            self.answers.clear();
            self.answers_since = None;
        }
    }

    /// The one way of the user's and the clients' input to the program:
    /// from the first input on that the program had no room for, nothing
    /// goes in until the latch lets go ([`crate::input_latch`]).
    fn hand_over(
        &mut self,
        stamp: Stamp,
        input: impl FnOnce(&Backend) -> Result<(), PtyError>,
    ) -> Response {
        self.drop_old_answers();
        let Some(backend) = &self.backend else {
            return written(Err(PtyError::Closed));
        };
        if !self.input.lets_in(backend.input_drained(), stamp) {
            return input_held();
        }
        // Whatever goes in now, the user's input is not held: what the
        // terminal owes the program goes first. It is a few bytes; if the
        // program has no room for them, it has none for what follows.
        self.answers_since = None;
        if !self.answers.is_empty() {
            let owed = std::mem::take(&mut self.answers);
            let _ = backend.try_write(owed);
        }
        let result = input(backend);
        if matches!(result, Err(PtyError::Busy)) {
            self.input.refused(stamp);
        }
        written(result)
    }

    /// Pastes text between the paste marks, and only while the program has
    /// asked for them: the text a client writes where the gate let it
    /// through because the program takes pasted text as text. Without the
    /// marks nothing is sent, never the text as keys: the program may have
    /// left the mode since the gate looked. Nor while the program is on the
    /// alternate screen: the gate lets no text through as a paste there
    /// (finding N8 of the fourth review), and a program may have switched
    /// to it since the gate looked.
    fn paste_marked(&mut self, text: &str, stamp: Stamp) -> Response {
        if !self.terminal.bracketed_paste() {
            let in_tmux = self.backend.as_ref().is_some_and(Backend::in_tmux);
            let why = if in_tmux {
                MARKS_NOT_SEEN
            } else {
                NOT_BRACKETED
            };
            return Response::Error {
                code: ErrorCode::Invalid,
                message: why.to_owned(),
            };
        }
        if self.terminal.alternate_screen() {
            return Response::Error {
                code: ErrorCode::Invalid,
                message: ON_ALTERNATE_SCREEN.to_owned(),
            };
        }
        // Asked for and bracketed: the paste rules send it between the
        // marks, here and through tmux alike.
        self.paste(text, false, stamp)
    }

    /// Pastes text by the rules of `mimir_term::encode_paste`.
    fn paste(&mut self, text: &str, confirmed: bool, stamp: Stamp) -> Response {
        let bracketed = self.terminal.bracketed_paste();
        if !self.backend.as_ref().is_some_and(Backend::in_tmux) {
            return match encode_paste(text, bracketed) {
                Paste::Send(bytes) if bytes.is_empty() => Response::Done,
                Paste::Send(bytes) => self.write(bytes, stamp),
                Paste::AskFirst(bytes) if confirmed => self.write(bytes, stamp),
                Paste::AskFirst(_) => Response::PasteNeedsConfirmation,
            };
        }
        // In a session tmux puts the marks around the text, if the program
        // asked for them. Only tmux knows that for sure: this terminal saw
        // the program ask only if it was there at the time, not after
        // coming back to a session or after a pause. Where it did not see
        // it, the user is asked before lines are pasted, as for a program
        // that cannot tell pasted text from typed text.
        let clean = clean_paste(text);
        if clean.is_empty() {
            Response::Done
        } else if clean.contains('\r') && !bracketed && !confirmed {
            Response::PasteNeedsConfirmation
        } else {
            let mut refused = None;
            let response = self.hand_over(stamp, |backend| {
                match backend
                    .paste_through_tmux(clean.into_bytes())
                    .unwrap_or(Err(PasteError::Session(PtyError::Closed)))
                {
                    Ok(()) => Ok(()),
                    Err(PasteError::Session(failure)) => Err(failure),
                    Err(text @ PasteError::Refused(_)) => {
                        refused = Some(text.to_string());
                        Ok(())
                    }
                }
            });
            match refused {
                Some(message) => Response::Error {
                    code: ErrorCode::Invalid,
                    message,
                },
                None => response,
            }
        }
    }

    /// Ends the program, answers the close request and tells the client.
    async fn close(
        mut self,
        request: Option<CloseRequest>,
        mut pty_events: mpsc::Receiver<PtyEvent>,
        events: mpsc::Sender<Event>,
    ) {
        // Without a request the core is gone; what can go on without it does.
        let (closing, reply) = match request {
            Some((closing, reply)) => (closing, Some(reply)),
            None => (Closing::Leave, None),
        };
        let mut last_events: Vec<Event> = self
            .outbox
            .drain(..)
            .filter(|event| {
                matches!(
                    event,
                    Event::PaneWasIsolated { .. }
                        | Event::PaneOpened { .. }
                        | Event::PaneExited { .. }
                )
            })
            .collect();
        if let Some(backend) = self.backend.take() {
            // Whether tmux itself ends the session now: asked before the
            // backend is handed over, read when its events have ended.
            let witness = match closing {
                Closing::End => backend.kill_witness(),
                Closing::Leave => None,
            };
            backend.close(closing);
            let exit = loop {
                match pty_events.recv().await {
                    Some(PtyEvent::Exited(exit)) => break exit,
                    Some(
                        PtyEvent::Output(_)
                        | PtyEvent::Marked(_)
                        | PtyEvent::Kept(_)
                        | PtyEvent::Unreached(_)
                        | PtyEvent::LoggedIn(_),
                    ) => {}
                    None => break Exit::Unknown,
                }
            };
            if witness.is_some_and(|killed| killed.load(Ordering::SeqCst)) {
                self.session_killed.store(true, Ordering::SeqCst);
            }
            if !self.exit_reported {
                last_events.push(Event::PaneExited {
                    pane: self.id,
                    exit,
                });
            }
        }
        last_events.push(Event::PaneClosed { pane: self.id });
        if let Some(reply) = reply {
            let _ = reply.send(Response::Done);
        }
        // A client that takes no events must not keep the pane alive for ever.
        let _ = timeout(LAST_EVENTS_PATIENCE, async {
            for event in last_events {
                if events.send(event).await.is_err() {
                    break;
                }
            }
        })
        .await;
    }
}

mod marks;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input_latch::InputSource;
    use crate::pty::PtyCommand;

    const SIZE: PtySize = PtySize {
        columns: 80,
        rows: 24,
    };
    const PATIENCE: Duration = Duration::from_secs(10);

    /// Reads what a program writes until it has written `needle`.
    async fn written_until(events: &mut mpsc::Receiver<PtyEvent>, needle: &str) -> String {
        let mut all = String::new();
        let read = async {
            while !all.contains(needle) {
                match events.recv().await {
                    Some(PtyEvent::Output(bytes)) => all.push_str(&String::from_utf8_lossy(&bytes)),
                    other => panic!("ended before {needle:?}: {other:?} after {all:?}"),
                }
            }
        };
        timeout(PATIENCE, read).await.expect("written in time");
        all
    }

    /// Waits until a program has ended.
    async fn ended(events: &mut mpsc::Receiver<PtyEvent>) {
        let read = async {
            loop {
                if let Some(PtyEvent::Exited(_)) | None = events.recv().await {
                    break;
                }
            }
        };
        timeout(PATIENCE, read).await.expect("ended in time");
    }

    #[tokio::test]
    async fn a_staged_program_gives_input_and_size_to_the_step_that_runs() {
        let (staged, stages) = Staged::new(SIZE);
        let backend = Backend::Staged(staged);

        // Before the first step nothing reads; the size is kept for it.
        assert!(matches!(
            backend.try_write(b"too early\n".to_vec()),
            Err(PtyError::Busy)
        ));
        let larger = PtySize {
            columns: 100,
            rows: 30,
        };
        backend.resize(larger).unwrap();
        assert_eq!(stages.size(), larger);

        // The step is started for another size; it looks at its size
        // only when it is told to, after it has become the step that runs.
        let step = PtyCommand::new("/bin/sh")
            .arg("-c")
            .arg("read line; stty size; cat");
        let (pty, mut events) = Pty::spawn(step, SIZE).unwrap();
        assert!(stages.go_on(Backend::Pty(pty)));
        backend.try_write(b"look\n".to_vec()).unwrap();
        written_until(&mut events, "30 100").await;
        backend.try_write(b"for this step\n".to_vec()).unwrap();
        written_until(&mut events, "for this step").await;
        assert!(backend.answers_queries() && !backend.in_tmux());

        // The step is over: its program ends, and nothing reads until the
        // next one runs.
        stages.pause();
        ended(&mut events).await;
        assert!(matches!(
            backend.try_write(b"between\n".to_vec()),
            Err(PtyError::Busy)
        ));
        assert!(!backend.answers_queries());
    }

    /// A pane with this program, without its task: what it is asked is
    /// answered at once, and the program's own task runs only when the test
    /// waits.
    fn pane_with(backend: Backend) -> Pane {
        let options = mimir_term::TerminalOptions {
            scrollback: 100,
            clipboard_write: false,
        };
        Pane {
            id: PaneId(1),
            terminal: Terminal::with_options(80, 24, options),
            in_session: Arc::new(AtomicBool::new(false)),
            backend: Some(backend),
            outbox: VecDeque::new(),
            exit_reported: false,
            clipboard_write: false,
            to_close: Arc::new(AtomicBool::new(false)),
            session_killed: Arc::new(AtomicBool::new(false)),
            close_tail: 0,
            closes_on_entering: None,
            input: InputLatch::default(),
            answers: Vec::new(),
            answers_since: None,
        }
    }

    /// Something the user types now.
    fn typed() -> Stamp {
        Stamp::now(InputSource::User)
    }

    /// Findings R9 and R10 of the seventh review, through the pane: a key
    /// that lay in its queue while it stood still is no new line, and a
    /// client's Enter does not run what is left of the user's. Fails if
    /// `hand_over` asks the clock, or lets a client in by time alone.
    #[tokio::test(start_paused = true)]
    async fn neither_a_key_that_waited_nor_a_clients_enter_ends_a_line_with_a_hole() {
        let program = PtyCommand::new("/bin/sh").arg("-c").arg("exec cat");
        let (pty, _events) = Pty::spawn(program, SIZE).unwrap();
        let mut pane = pane_with(Backend::Pty(pty));
        while !is_busy(&pane.write(b"k".to_vec(), typed())) {}
        let waited = typed();
        while !pane.backend.as_ref().unwrap().input_drained() {
            tokio::task::yield_now().await;
        }

        tokio::time::advance(crate::input_latch::QUIET * 2).await;
        assert!(is_busy(&pane.write(b"y".to_vec(), waited)));
        let client = Stamp::now(InputSource::Client);
        assert!(is_busy(&pane.write(b"\r".to_vec(), client)));

        // The user goes on, and then the client may as well.
        assert_eq!(pane.write(b"x".to_vec(), typed()), Response::Done);
        while !pane.backend.as_ref().unwrap().input_drained() {
            tokio::task::yield_now().await;
        }
        tokio::time::advance(crate::input_latch::QUIET).await;
        let client = Stamp::now(InputSource::Client);
        assert_eq!(pane.write(b"\r".to_vec(), client), Response::Done);
    }

    /// Finding C10 of the review of 24 December 2026: the core told beside
    /// the pane that its session was isolated, and that word could come
    /// after the pane's own. Fails if `start` does not put it in front of
    /// `PaneOpened` in the pane's own queue. One place in the queue of the
    /// events: the order does not come from there being room.
    #[tokio::test]
    async fn a_pane_that_begins_isolated_says_so_before_it_says_that_it_is_there() {
        let program = PtyCommand::new("/bin/sh").arg("-c").arg("exec cat");
        let (pty, pty_events) = Pty::spawn(program, SIZE).unwrap();
        let options = mimir_term::TerminalOptions {
            scrollback: 100,
            clipboard_write: false,
        };
        let terminal = Terminal::with_options(80, 24, options);
        let (events, mut told) = mpsc::channel(1);
        let pane = PaneId(7);
        let _handle = start(
            pane,
            terminal,
            Backend::Pty(pty),
            pty_events,
            events,
            false,
            Begins {
                isolated: true,
                closed: None,
            },
        );
        assert_eq!(told.recv().await, Some(Event::PaneWasIsolated { pane }));
        assert!(matches!(
            told.recv().await,
            Some(Event::PaneOpened { pane: opened, .. }) if opened == pane
        ));
    }

    /// Finding C8 of the review of 24 December 2026, through the pane: the
    /// path of an upload that finds no room is nobody's line. Fails if the
    /// core's own typing is stamped as the user's: then the pane was shut
    /// to clients until the user typed there, and nothing said so.
    #[tokio::test(start_paused = true)]
    async fn what_the_core_types_into_a_full_pane_holds_nobody_out() {
        let program = PtyCommand::new("/bin/sh").arg("-c").arg("exec cat");
        let (pty, _events) = Pty::spawn(program, SIZE).unwrap();
        let mut pane = pane_with(Backend::Pty(pty));
        let own = || Stamp::now(InputSource::OnBehalf);
        let mut taken = 0;
        while !is_busy(&pane.paste("/tmp/mimir-upload/picture.png", false, own())) {
            taken += 1;
            assert!(taken < 10_000, "the queue has a bound");
        }
        while !pane.backend.as_ref().unwrap().input_drained() {
            tokio::task::yield_now().await;
        }
        // At once, without a pause: no line was cut.
        let client = Stamp::now(InputSource::Client);
        assert_eq!(pane.write(b"x".to_vec(), client), Response::Done);
        assert_eq!(pane.write(b"y".to_vec(), typed()), Response::Done);
    }

    /// The same finding: an answer of the terminal went past the latch, and
    /// a report of the mouse counted as typing. Fails if `Pane::apply`
    /// writes its answer while the user's input is held, or if a report of
    /// the mouse ends that hold.
    #[tokio::test(start_paused = true)]
    async fn neither_an_answer_of_the_terminal_nor_the_mouse_gets_behind_a_held_line() {
        let program = PtyCommand::new("/bin/sh").arg("-c").arg("exec cat");
        let (pty, _events) = Pty::spawn(program, SIZE).unwrap();
        let mut pane = pane_with(Backend::Pty(pty));
        while !is_busy(&pane.write(b"k".to_vec(), typed())) {}
        while !pane.backend.as_ref().unwrap().input_drained() {
            tokio::task::yield_now().await;
        }
        tokio::time::advance(crate::input_latch::QUIET * 2).await;

        // The program asked something before it stood still.
        pane.apply(vec![TerminalEvent::Reply(b"\x1b[?1;2c".to_vec())]);
        assert!(
            pane.backend.as_ref().unwrap().input_drained(),
            "nothing was written"
        );
        let pointer = Stamp::now(InputSource::of_window(b"\x1b[<35;10;5M"));
        assert!(is_busy(&pane.write(b"\x1b[<35;10;5M".to_vec(), pointer)));
        let client = Stamp::now(InputSource::Client);
        assert!(is_busy(&pane.write(b"\r".to_vec(), client)), "still held");

        // The user types: the hold ends, and an answer goes in again.
        assert_eq!(pane.write(b"x".to_vec(), typed()), Response::Done);
        while !pane.backend.as_ref().unwrap().input_drained() {
            tokio::task::yield_now().await;
        }
        pane.apply(vec![TerminalEvent::Reply(b"\x1b[?1;2c".to_vec())]);
        assert!(!pane.backend.as_ref().unwrap().input_drained());
    }

    mod clipboard_tests;
    mod owed_tests;

    fn is_busy(response: &Response) -> bool {
        matches!(
            response,
            Response::Error {
                code: ErrorCode::Busy,
                ..
            }
        )
    }

    /// Finding S2: a key that is refused while the way stalls must not be
    /// followed by one that arrives.
    #[tokio::test(start_paused = true)]
    async fn a_line_begun_while_the_queue_was_full_never_gets_its_end_through() {
        let program = PtyCommand::new("/bin/sh").arg("-c").arg("exec cat");
        let (pty, _events) = Pty::spawn(program, SIZE).unwrap();
        let mut pane = pane_with(Backend::Pty(pty));
        // The task of the terminal has not run yet: nothing is taken out.
        let mut taken = 0;
        while !is_busy(&pane.write(b"k".to_vec(), typed())) {
            taken += 1;
            assert!(taken < 10_000, "the queue has a bound");
        }

        // The way is free again.
        while !pane.backend.as_ref().unwrap().input_drained() {
            tokio::task::yield_now().await;
        }
        // The next key of the same line, and its Enter: with room again,
        // and still refused. So is a paste.
        assert!(is_busy(&pane.write(b"y".to_vec(), typed())));
        assert!(is_busy(&pane.write(b"\r".to_vec(), typed())));
        assert!(is_busy(&pane.paste("text", true, typed())));

        // After a pause what is typed is a new line, and goes in.
        tokio::time::advance(crate::input_latch::QUIET).await;
        assert_eq!(pane.write(b"x".to_vec(), typed()), Response::Done);
    }

    #[tokio::test(start_paused = true)]
    async fn what_was_typed_before_a_step_ran_takes_the_rest_of_its_line_along() {
        let (staged, stages) = Staged::new(SIZE);
        let mut pane = pane_with(Backend::Staged(staged));
        // The first letters of a password, before `ssh` asks for it.
        assert!(is_busy(&pane.write(b"sec".to_vec(), typed())));

        let program = PtyCommand::new("/bin/sh").arg("-c").arg("exec cat");
        let (pty, _events) = Pty::spawn(program, SIZE).unwrap();
        assert!(stages.go_on(Backend::Pty(pty)));

        assert!(is_busy(&pane.write(b"ret\r".to_vec(), typed())));
        tokio::time::advance(crate::input_latch::QUIET).await;
        assert_eq!(pane.write(b"secret\r".to_vec(), typed()), Response::Done);
    }

    #[tokio::test]
    async fn a_step_that_comes_after_the_pane_was_closed_is_closed_and_never_runs() {
        let (staged, stages) = Staged::new(SIZE);
        Backend::Staged(staged).close(Closing::End);

        let step = PtyCommand::new("/bin/sleep").arg("600");
        let (pty, mut events) = Pty::spawn(step, SIZE).unwrap();

        assert!(!stages.go_on(Backend::Pty(pty)));
        ended(&mut events).await;
    }

    #[tokio::test(start_paused = true)]
    async fn work_for_a_step_ends_with_its_pane_and_is_not_begun_after_it() {
        for closing in [Some(Closing::End), Some(Closing::Leave), None] {
            let (staged, stages) = Staged::new(SIZE);
            assert_eq!(stages.unless_closed(async { 7 }).await, Some(7));

            let waiting = tokio::spawn(async move {
                let waited = stages.unless_closed(pending::<()>()).await;
                (waited, stages)
            });
            tokio::task::yield_now().await;
            match closing {
                Some(closing) => Backend::Staged(staged).close(closing),
                // The pane is gone without having been closed.
                None => drop(staged),
            }

            let (waited, stages) = timeout(PATIENCE, waiting).await.unwrap().unwrap();
            assert_eq!(waited, None);
            // Not begun, although it would be done at once.
            assert_eq!(stages.unless_closed(async { 7 }).await, None);
        }
    }

    #[tokio::test]
    async fn closing_a_staged_program_closes_the_step_that_runs() {
        let (staged, stages) = Staged::new(SIZE);
        let step = PtyCommand::new("/bin/sleep").arg("600");
        let (pty, mut events) = Pty::spawn(step, SIZE).unwrap();
        assert!(stages.go_on(Backend::Pty(pty)));

        Backend::Staged(staged).close(Closing::End);

        ended(&mut events).await;
    }
}

#[cfg(test)]
#[path = "pane_closed_tests.rs"]
mod closed_tests;
