//! One pane: a program in a PTY and the grid its output goes into.

use std::collections::VecDeque;
use std::future::pending;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use mimir_proto::ssh::ConnectFailure;
use mimir_proto::{ClipboardText, ErrorCode, Event, Exit, PaneId, ReadScope, Response};
use mimir_term::{clean_paste, encode_paste, host_may_write, Paste, Terminal, TerminalEvent};
use tokio::sync::{mpsc, oneshot};
use tokio::time::{sleep_until, timeout, Instant};

use crate::pty::{Kept, ProcessNumber, Pty, PtyError, PtyEvent, PtySize};
use crate::reading;
use crate::tmux::{PasteError, Tmux};

/// Why text that may only go in as pasted text was not sent.
const NOT_BRACKETED: &str =
    "the program in the pane does not take pasted text now; nothing was sent";
/// Why text that may only go in as pasted text was not sent to a program
/// on the alternate screen.
const ON_ALTERNATE_SCREEN: &str =
    "the program in the pane is on the alternate screen now; nothing was sent";

/// Commands waiting for a pane.
const COMMAND_QUEUE: usize = 64;
/// A pane stops reading from its program while this many of its events
/// wait for the client.
const OUTBOX_LIMIT: usize = 8;
/// Output that is waiting already goes into one event, up to this size.
const COALESCE_LIMIT: usize = 256 * 1024;
/// How long a closing pane tries to deliver its last events.
const LAST_EVENTS_PATIENCE: Duration = Duration::from_secs(5);

/// What the core asks of a pane. Every command carries where its answer goes.
pub(crate) enum Command {
    Input {
        bytes: Vec<u8>,
        reply: oneshot::Sender<Response>,
    },
    Paste {
        text: String,
        confirmed: bool,
        /// Only between the paste marks, or not at all
        /// (`Request::PasteAsText`).
        marked_only: bool,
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
}

impl Command {
    pub(crate) fn reply(self, response: Response) {
        let (Self::Input { reply, .. }
        | Self::Paste { reply, .. }
        | Self::Resize { reply, .. }
        | Self::Read { reply, .. }) = self;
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
}

/// The end of whoever starts the steps.
pub(crate) struct Stages {
    stage: Arc<Mutex<Stage>>,
}

impl Staged {
    /// A staged program without a step yet, for a pane of this size.
    pub(crate) fn new(size: PtySize) -> (Self, Stages) {
        let stage = Arc::new(Mutex::new(Stage {
            now: None,
            size,
            closed: None,
        }));
        (
            Self {
                stage: Arc::clone(&stage),
            },
            Stages { stage },
        )
    }

    fn stage(&self) -> MutexGuard<'_, Stage> {
        self.stage.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Stages {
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
    fn in_tmux(&self) -> bool {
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

/// The wish to close a pane, and where the answer goes.
type CloseRequest = (Closing, oneshot::Sender<Response>);

/// The core's end of a pane.
pub(crate) struct PaneHandle {
    commands: mpsc::Sender<Command>,
    close: oneshot::Sender<CloseRequest>,
    /// Whether the program of the pane runs in a tmux session right now,
    /// as the pane last knew: from the start for a session on this
    /// machine, once it is in its session for one on a host, and no more
    /// once the program has ended or the way to it is lost.
    in_session: Arc<AtomicBool>,
}

impl PaneHandle {
    /// Hands a command to the pane without waiting.
    pub(crate) fn send(&self, command: Command) {
        match self.commands.try_send(command) {
            Ok(()) => {}
            Err(mpsc::error::TrySendError::Full(command)) => command.reply(Response::Error {
                code: ErrorCode::Busy,
                message: "the pane has too many requests waiting".to_owned(),
            }),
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
) -> PaneHandle {
    let (commands, commands_receiver) = mpsc::channel(COMMAND_QUEUE);
    let (close, close_receiver) = oneshot::channel();
    // A staged program is in no session before it has reached one.
    let in_session = Arc::new(AtomicBool::new(backend.in_tmux()));
    let mut outbox = VecDeque::new();
    outbox.push_back(Event::PaneOpened {
        pane: id,
        columns: terminal.columns() as u16,
        rows: terminal.screen_lines() as u16,
    });
    let pane = Pane {
        id,
        terminal,
        backend: Some(backend),
        outbox,
        exit_reported: false,
        in_session: Arc::clone(&in_session),
        clipboard_write,
    };
    tokio::spawn(pane.run(pty_events, events, commands_receiver, close_receiver));
    PaneHandle {
        commands,
        close,
        in_session,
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
    /// Whether the program may put text into the clipboard.
    clipboard_write: bool,
}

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
                    Some(command) => self.handle(command),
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
                    match event {
                        Some(PtyEvent::Output(bytes)) => self.output(bytes, &mut pty_events),
                        Some(PtyEvent::Exited(exit)) => self.exited(exit),
                        Some(PtyEvent::Kept(kept)) => self.kept(kept),
                        Some(PtyEvent::Unreached(failure)) => self.unreached(failure),
                        Some(PtyEvent::LoggedIn(key)) => self.logged_in(key),
                        None => self.exited(Exit::Unknown),
                    }
                }
                () = sync_timeout => {
                    let requests = self.terminal.end_sync_update();
                    self.apply(requests);
                }
            }
        };
        self.close(reply, pty_events, events).await;
    }

    /// Takes output of the program: into the grid, and on to the client.
    fn output(&mut self, mut bytes: Vec<u8>, pty_events: &mut mpsc::Receiver<PtyEvent>) {
        let mut exit = None;
        let mut kept = None;
        let mut unreached = None;
        let mut logged_in = None;
        while bytes.len() < COALESCE_LIMIT {
            match pty_events.try_recv() {
                Ok(PtyEvent::Output(more)) => bytes.extend_from_slice(&more),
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
        let requests = self.terminal.feed(&bytes);
        self.outbox.push_back(Event::Output {
            pane: self.id,
            bytes,
        });
        self.apply(requests);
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
                // no further ones once the queue is full.
                let _ = backend.try_write(answer);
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
        match command {
            Command::Input { bytes, reply } => {
                let _ = reply.send(self.write(bytes));
            }
            Command::Paste {
                text,
                confirmed,
                marked_only,
                reply,
            } => {
                let response = if marked_only {
                    self.paste_marked(&text)
                } else {
                    self.paste(&text, confirmed)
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
                });
            }
        }
    }

    /// Sends bytes to the program without waiting.
    fn write(&mut self, bytes: Vec<u8>) -> Response {
        match &self.backend {
            Some(backend) => written(backend.try_write(bytes)),
            None => written(Err(PtyError::Closed)),
        }
    }

    /// Pastes text between the paste marks, and only while the program has
    /// asked for them: the text a client writes where the gate let it
    /// through because the program takes pasted text as text. Without the
    /// marks nothing is sent, never the text as keys: the program may have
    /// left the mode since the gate looked. Nor while the program is on the
    /// alternate screen: the gate lets no text through as a paste there
    /// (finding N8 of the fourth review), and a program may have switched
    /// to it since the gate looked.
    fn paste_marked(&mut self, text: &str) -> Response {
        if !self.terminal.bracketed_paste() {
            return Response::Error {
                code: ErrorCode::Invalid,
                message: NOT_BRACKETED.to_owned(),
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
        self.paste(text, false)
    }

    /// Pastes text by the rules of `mimir_term::encode_paste`.
    fn paste(&mut self, text: &str, confirmed: bool) -> Response {
        let bracketed = self.terminal.bracketed_paste();
        if !self.backend.as_ref().is_some_and(Backend::in_tmux) {
            return match encode_paste(text, bracketed) {
                Paste::Send(bytes) if bytes.is_empty() => Response::Done,
                Paste::Send(bytes) => self.write(bytes),
                Paste::AskFirst(bytes) if confirmed => self.write(bytes),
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
            let pasted = self
                .backend
                .as_ref()
                .and_then(|backend| backend.paste_through_tmux(clean.into_bytes()));
            match pasted.unwrap_or(Err(PasteError::Session(PtyError::Closed))) {
                Ok(()) => Response::Done,
                Err(PasteError::Session(failure)) => written(Err(failure)),
                Err(refused @ PasteError::Refused(_)) => Response::Error {
                    code: ErrorCode::Invalid,
                    message: refused.to_string(),
                },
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
            .filter(|event| matches!(event, Event::PaneOpened { .. } | Event::PaneExited { .. }))
            .collect();
        if let Some(backend) = self.backend.take() {
            backend.close(closing);
            let exit = loop {
                match pty_events.recv().await {
                    Some(PtyEvent::Exited(exit)) => break exit,
                    Some(
                        PtyEvent::Output(_)
                        | PtyEvent::Kept(_)
                        | PtyEvent::Unreached(_)
                        | PtyEvent::LoggedIn(_),
                    ) => {}
                    None => break Exit::Unknown,
                }
            };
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

#[cfg(test)]
mod tests {
    use super::*;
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

    #[tokio::test]
    async fn a_step_that_comes_after_the_pane_was_closed_is_closed_and_never_runs() {
        let (staged, stages) = Staged::new(SIZE);
        Backend::Staged(staged).close(Closing::End);

        let step = PtyCommand::new("/bin/sleep").arg("600");
        let (pty, mut events) = Pty::spawn(step, SIZE).unwrap();

        assert!(!stages.go_on(Backend::Pty(pty)));
        ended(&mut events).await;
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
