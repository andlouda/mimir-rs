//! One pane: a program in a PTY and the grid its output goes into.

use std::collections::VecDeque;
use std::future::pending;
use std::time::Duration;

use mimir_proto::{ErrorCode, Event, Exit, PaneId, ReadScope, Response};
use mimir_term::{encode_paste, GridPoint, Paste, Terminal, TerminalEvent};
use tokio::sync::{mpsc, oneshot};
use tokio::time::{sleep_until, timeout, Instant};

use crate::pty::{Pty, PtyError, PtyEvent, PtySize};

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
        reply: oneshot::Sender<Response>,
    },
    Resize {
        size: PtySize,
        cell_size: (u16, u16),
        reply: oneshot::Sender<Response>,
    },
    Read {
        scope: ReadScope,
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

/// The core's end of a pane.
pub(crate) struct PaneHandle {
    commands: mpsc::Sender<Command>,
    close: oneshot::Sender<oneshot::Sender<Response>>,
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

    /// Ends the program and the pane. `reply` gets `Response::Done` once the
    /// program is gone.
    pub(crate) fn close(self, reply: oneshot::Sender<Response>) {
        let _ = self.close.send(reply);
    }
}

pub(crate) fn start(
    id: PaneId,
    terminal: Terminal,
    pty: Pty,
    pty_events: mpsc::Receiver<PtyEvent>,
    events: mpsc::Sender<Event>,
) -> PaneHandle {
    let (commands, commands_receiver) = mpsc::channel(COMMAND_QUEUE);
    let (close, close_receiver) = oneshot::channel();
    let mut outbox = VecDeque::new();
    outbox.push_back(Event::PaneOpened {
        pane: id,
        columns: terminal.columns() as u16,
        rows: terminal.screen_lines() as u16,
    });
    let pane = Pane {
        id,
        terminal,
        pty: Some(pty),
        outbox,
        exit_reported: false,
    };
    tokio::spawn(pane.run(pty_events, events, commands_receiver, close_receiver));
    PaneHandle { commands, close }
}

struct Pane {
    id: PaneId,
    terminal: Terminal,
    /// `None` once the program has ended.
    pty: Option<Pty>,
    /// Events for the client, oldest first.
    outbox: VecDeque<Event>,
    exit_reported: bool,
}

impl Pane {
    async fn run(
        mut self,
        mut pty_events: mpsc::Receiver<PtyEvent>,
        events: mpsc::Sender<Event>,
        mut commands: mpsc::Receiver<Command>,
        mut close: oneshot::Receiver<oneshot::Sender<Response>>,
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
                    if self.pty.is_some() && self.outbox.len() < OUTBOX_LIMIT =>
                {
                    match event {
                        Some(PtyEvent::Output(bytes)) => self.output(bytes, &mut pty_events),
                        Some(PtyEvent::Exited(exit)) => self.exited(exit),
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
        while bytes.len() < COALESCE_LIMIT {
            match pty_events.try_recv() {
                Ok(PtyEvent::Output(more)) => bytes.extend_from_slice(&more),
                Ok(PtyEvent::Exited(status)) => {
                    exit = Some(status);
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
        if let Some(exit) = exit {
            self.exited(exit);
        }
    }

    /// Carries out what the program asked of the terminal.
    fn apply(&mut self, requests: Vec<TerminalEvent>) {
        let mut answer = Vec::new();
        let mut title = None;
        let mut bell = false;
        for request in requests {
            match request {
                TerminalEvent::Reply(bytes) => answer.extend_from_slice(&bytes),
                TerminalEvent::Title(new) => title = Some(new),
                TerminalEvent::Bell => bell = true,
                // Panes are created without the permission to write to the
                // clipboard; that becomes a setting per SSH profile.
                TerminalEvent::ClipboardWrite { .. } => {}
            }
        }
        if !answer.is_empty() {
            if let Some(pty) = &self.pty {
                // A program that asks without ever reading the answers gets
                // no further ones once the queue is full.
                let _ = pty.try_write(answer);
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
    }

    fn exited(&mut self, exit: Exit) {
        self.pty = None;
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
                reply,
            } => {
                let response = match encode_paste(&text, self.terminal.bracketed_paste()) {
                    Paste::Send(bytes) if bytes.is_empty() => Response::Done,
                    Paste::Send(bytes) => self.write(bytes),
                    Paste::AskFirst(bytes) if confirmed => self.write(bytes),
                    Paste::AskFirst(_) => Response::PasteNeedsConfirmation,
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
                if let Some(pty) = &self.pty {
                    let _ = pty.resize(size);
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
            Command::Read { scope, reply } => {
                let text = match scope {
                    ReadScope::Screen => {
                        let last = GridPoint::new(
                            self.terminal.screen_lines() as i32 - 1,
                            self.terminal.columns() - 1,
                        );
                        let text = self.terminal.text_between(GridPoint::new(0, 0), last);
                        text.trim_end_matches('\n').to_owned()
                    }
                    ReadScope::All => self.terminal.all_text(),
                };
                let _ = reply.send(Response::PaneContent {
                    text,
                    columns: self.terminal.columns() as u16,
                    rows: self.terminal.screen_lines() as u16,
                });
            }
        }
    }

    /// Sends bytes to the program without waiting.
    fn write(&mut self, bytes: Vec<u8>) -> Response {
        let exited = || Response::Error {
            code: ErrorCode::Exited,
            message: "the program of the pane has ended".to_owned(),
        };
        let Some(pty) = &self.pty else {
            return exited();
        };
        match pty.try_write(bytes) {
            Ok(()) => Response::Done,
            Err(PtyError::Busy) => Response::Error {
                code: ErrorCode::Busy,
                message: "the program does not read its input".to_owned(),
            },
            Err(_) => exited(),
        }
    }

    /// Ends the program, answers the close request and tells the client.
    async fn close(
        mut self,
        reply: Option<oneshot::Sender<Response>>,
        mut pty_events: mpsc::Receiver<PtyEvent>,
        events: mpsc::Sender<Event>,
    ) {
        let mut last_events: Vec<Event> = self
            .outbox
            .drain(..)
            .filter(|event| matches!(event, Event::PaneOpened { .. } | Event::PaneExited { .. }))
            .collect();
        if let Some(pty) = self.pty.take() {
            pty.close();
            let exit = loop {
                match pty_events.recv().await {
                    Some(PtyEvent::Exited(exit)) => break exit,
                    Some(PtyEvent::Output(_)) => {}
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
