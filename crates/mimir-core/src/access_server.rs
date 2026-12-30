//! The control interface on a Unix socket: where AI clients talk to Mimir.
//!
//! The adapter behind `mimir mcp`, later the built-in agent and the voice
//! control connect here and speak `mimir_proto::control`, version 1: one
//! JSON object per line. This server only moves the messages and keeps the
//! rules of a connection. Every decision (who is admitted, which call is
//! allowed, what the user has to confirm, what goes into the audit log) is
//! made by the gate behind `crate::access::Service`.
//!
//! The program binds the path that `crate::mcp::socket_path` names,
//! `$XDG_RUNTIME_DIR/mimir-rs/control.sock`, in a directory it has made for
//! this user alone. The checks of `AccessServer::bind` are the ones the
//! client repeats in `crate::mcp::SocketConnection::connect`.
//!
//! # Who can connect
//!
//! Only the user who runs Mimir: the directory of the socket must be this
//! user's and closed to everyone else, the socket itself is, and every
//! client is asked who it is by its peer credentials. A connection of
//! another user is closed without a word.
//!
//! That is where a program of the user starts, not where it ends: the gate
//! wants the key of a client the user made (`docs/SPEC.md`, "Schlüssel je
//! KI-Client"). The server hands it the key of the hello and the process at
//! the other end ([`Knock`]), read when the connection was taken. It keeps
//! neither.
//!
//! # The rules of a connection
//!
//! - A message is one line of at most `MAX_LINE` bytes. A longer line is
//!   refused as soon as it is too long and the connection is closed, because
//!   where the next message starts is not known any more. A line of nothing
//!   but blanks is ignored.
//! - A line must be a JSON object, and the tool of a call as well, though
//!   serde would also read these types from lists. A line that is no JSON
//!   object or no message is refused with `Protocol` and the connection is
//!   closed. The refusal carries the `"id"` of the line if it has one that
//!   fits a `u64`. A line with more than `MAX_COMMAS` commas outside of its
//!   strings is refused the same way without being parsed and without an id,
//!   so that a line of many small values cannot be blown up into a tree many
//!   times its size.
//! - The first message is `Hello`, complete within `Limits::hello_patience`;
//!   after that time the connection is closed without a word. Until then it
//!   stands among at most `Limits::knocking` others (`knocks`) and has no
//!   place. The gate admits or refuses; a refused client is told and
//!   disconnected. A second
//!   `Hello` is refused with `Protocol` and the connection is closed.
//! - After the welcome every `Call` is answered by exactly one message with
//!   its id, in the order the calls arrived. A connection has one call at a
//!   time: while a call waits (for the user's confirmation, for minutes),
//!   no further line of that client is taken and nothing more is read from
//!   its socket, so a client cannot pile up work. What came in along with
//!   the line of the call, at most the 8 KiB of the read buffer, waits
//!   there.
//! - The id of a call must be greater than the id of every call before it
//!   on the same connection. That is how no id is used twice without the
//!   server remembering all of them. A call that breaks the rule is refused
//!   with `Protocol` under its own id and never reaches the gate; the
//!   connection stays open, because here it is known where the next message
//!   starts.
//! - The server sends an answer of the gate only if it carries the id of
//!   the call. Otherwise, and if the answer is longer than a line may be,
//!   the client gets `Refused` with `Busy` for that id. The server never
//!   invents a `Done`.
//! - Every message goes out as one line. serde_json escapes the control
//!   characters inside texts, so a line break in the content of a pane does
//!   not end a line. A client that does not take a line within
//!   `WRITE_PATIENCE` is disconnected.
//! - At most `Limits::connections` clients at once. A place is taken, and a
//!   silent client asked for its own, only once the gate has admitted: a
//!   further client is told `Busy` then and disconnected.
//!
//! # A call can be cancelled at any time
//!
//! When a client closes its side while its call is still being answered,
//! the future of `Service::call` is dropped, so that a question to the user
//! does not stay behind a client that is gone. The same happens on
//! `disconnect_all`, on `close` and when the server is dropped. The gate has
//! to tolerate being cancelled at every `await`: what it has not done by
//! then must stay undone, and what it shows the user must go away with its
//! future. What it had begun to carry out by then is not undone: the gate
//! waits for its answer without the client and writes into the log what
//! became of it (`crate::access`, step 8 of the way of a call).
//!
//! Closing the writing side alone counts as gone: a client that wants its
//! answers keeps its side open until it has them.
//!
//! The server sets no limit to the time the gate takes for a call. The gate
//! does, and a client that gives up closes its connection.
//!
//! # Who is connected
//!
//! `AccessServer::clients` and `AccessServer::watch_clients` tell which
//! clients are connected right now, for the window to show.
//! `AccessServer::disconnect_all` ends all of them at once, for the moment
//! the user switches access off. The gate ends a single one, whatever it
//! waits for, when the user removes its client (`Service::ended`).
//!
//! # Bounds
//!
//! A connection holds one line of at most `MAX_LINE` bytes, what the JSON
//! parser makes of it (bounded by the rule of the commas above), and one
//! answer of at most `MAX_LINE` bytes. There is no queue anywhere.
//!
//! # Nothing is logged
//!
//! This server writes nothing to standard output, to standard error or to a
//! file, and its refusals are fixed sentences: nothing a client sent and
//! nothing a pane shows is repeated in them.

use std::os::unix::fs::{FileTypeExt, MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use mimir_proto::control::{ClientMessage, RefusalCode, ServerMessage, MAX_LINE};
use serde_json::Value;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Interest};
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::{watch, OwnedSemaphorePermit, Semaphore};
use tokio::task::{JoinHandle, JoinSet};
use tokio::time::timeout;

use crate::access::{ClientInfo, Knock, Peer, Service};
use crate::arrived::Arrived;
use crate::peer_lineage::PeerCheck;

mod asking;
pub(crate) mod knocks;
mod seats;

#[derive(Debug, thiserror::Error)]
pub enum AccessError {
    #[error("the path of the socket is not absolute: {0}")]
    PathNotAbsolute(PathBuf),
    #[error("the directory of the socket is open to other users: {0}")]
    DirectoryNotPrivate(PathBuf),
    #[error("there is something at the path of the socket already: {0}")]
    PathExists(PathBuf),
    #[error("the control interface was started outside of a tokio runtime")]
    NoRuntime,
    #[error("cannot listen on {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
}

/// How long a client may take to accept a line.
const WRITE_PATIENCE: Duration = Duration::from_secs(10);
/// How long accepting rests after it failed.
const ACCEPT_PAUSE: Duration = Duration::from_millis(100);
/// How long an admitted client that never made a call has to have been
/// silent before it gives its place to a new one when every place is taken.
pub const YIELD_AFTER: Duration = Duration::from_secs(60);
/// The same for a client that has made calls.
pub const YIELD_AFTER_CALLS: Duration = Duration::from_secs(600);
/// The least time between two clients that are asked to give way.
pub const YIELD_PAUSE: Duration = Duration::from_secs(60);
/// How long a new client waits for the place a silent one was asked to
/// give, before it is turned away after all.
const YIELD_PATIENCE: Duration = Duration::from_secs(2);
/// How often a client that has sent further lines while its call waits is
/// asked again whether it is still there.
const LOOK_AGAIN: Duration = Duration::from_millis(250);
/// The most commas a line may have outside of its strings. No message of
/// version 1 has more than four. A message that ever needs more needs a
/// higher number here.
const MAX_COMMAS: usize = 64;

// What a client is told. Fixed sentences: nothing a client sent is repeated
// in them, and nothing the JSON parser said about it.
const NOT_OBJECT: &str = "a message is one JSON object on one line";
const NOT_MESSAGE: &str = "this line is not a message of the control interface";
const HELLO_FIRST: &str = "the first message of a client is hello";
const SECOND_HELLO: &str = "hello was said on this connection already";
const ID_ORDER: &str =
    "the id of a call must be greater than the id of every call before it on this connection";
const NO_ANSWER: &str =
    "Mimir has no answer that belongs to this call; whether it was carried out is not known";
const ANSWER_TOO_LONG: &str =
    "the answer to this call is longer than a message may be and was not sent";
const NOT_ADMITTED: &str = "Mimir cannot admit a client right now";

/// Tells the time in milliseconds since the Unix epoch.
pub type Clock = Arc<dyn Fn() -> u64 + Send + Sync>;

/// The limits of a server. `Limits::default()` is what the program runs
/// with; tests choose smaller ones.
#[derive(Clone)]
pub struct Limits {
    /// Clients served at once; further ones are turned away.
    pub connections: usize,
    /// Connections that have not said hello yet, at once. The oldest goes for
    /// a newcomer.
    pub knocking: usize,
    /// How long a client may take for its complete `Hello`.
    pub hello_patience: Duration,
    /// How long a client may take for its next complete message after the
    /// welcome or after an answer. The time a call takes does not count.
    /// `Duration::MAX` is no limit.
    pub idle_patience: Duration,
    /// How long an admitted client that never made a call has to have
    /// been silent before it gives its place to a new one when every place
    /// is taken (`seats`). A client inside a call never gives way.
    pub yield_after: Duration,
    /// The same for a client that has made calls: much longer, so that the
    /// adapter of an agent that thinks keeps its place.
    pub yield_after_calls: Duration,
    /// The least time between two clients that are asked to give way.
    pub yield_pause: Duration,
    /// Where `Connected::since` comes from. `None` is the clock of the
    /// system; tests give their own.
    pub clock: Option<Clock>,
    /// Who looks at the process at the other end of every connection
    /// (`crate::peer_lineage`): a program that runs inside an isolated
    /// pane is no client. `None` looks at nobody: for tests and for
    /// embedders without panes. The program always gives one.
    pub peers: Option<Arc<dyn PeerCheck>>,
}

impl Limits {
    /// When a silent client gives its place, as these limits say.
    fn yielding(&self) -> seats::Yielding {
        seats::Yielding {
            never_called: self.yield_after,
            after_calls: self.yield_after_calls,
            pause: self.yield_pause,
        }
    }
}

impl Default for Limits {
    /// Four clients, eight that have not said hello and two seconds for that
    /// (`mimir mcp` says it at once), no limit for a client that
    /// is silent between its calls while there is room (the adapter of an
    /// agent stays connected for as long as the agent runs), a minute of
    /// silence before a client gives its place when there is none, the
    /// clock of the system.
    fn default() -> Self {
        Self {
            connections: 4,
            knocking: 8,
            hello_patience: Duration::from_secs(2),
            idle_patience: Duration::MAX,
            yield_after: YIELD_AFTER,
            yield_after_calls: YIELD_AFTER_CALLS,
            yield_pause: YIELD_PAUSE,
            clock: None,
            peers: None,
        }
    }
}

impl std::fmt::Debug for Limits {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Limits")
            .field("connections", &self.connections)
            .field("knocking", &self.knocking)
            .field("hello_patience", &self.hello_patience)
            .field("idle_patience", &self.idle_patience)
            .field("yield_after", &self.yield_after)
            .field("yield_after_calls", &self.yield_after_calls)
            .field("yield_pause", &self.yield_pause)
            .field("clock", &self.clock.as_ref().map(|_| "given"))
            .field("peers", &self.peers.as_ref().map(|_| "given"))
            .finish()
    }
}

/// A client that is connected right now, for showing it to the user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Connected {
    pub client: ClientInfo,
    /// Milliseconds since the Unix epoch at which its hello was admitted.
    pub since: u64,
}

/// The clients that were admitted and are still connected, in the order
/// they came, each with the number of its connection. Two clients may be
/// equal in everything else.
#[derive(Default)]
struct Roll {
    /// The number the last connection got that said a whole hello, admitted
    /// or not. Never reused and never zero: the gate knows a client by it.
    last: u64,
    entries: Vec<(u64, Connected)>,
}

/// What the server and its connections share.
struct Shared {
    service: Arc<dyn Service>,
    limits: Limits,
    /// The user who runs Mimir.
    me: u32,
    roll: Mutex<Roll>,
    /// The list of `roll` for whoever watches it.
    clients: watch::Sender<Vec<Connected>>,
    /// Counts the calls of `disconnect_all`. A connection ends when it
    /// changes.
    cut: watch::Sender<u64>,
    /// The places of the admitted clients, for the one that gives way.
    seats: seats::Seats,
    /// How many more there are.
    free: Arc<Semaphore>,
    /// Those that have not said hello.
    knocks: Arc<knocks::Knocks>,
}

impl Shared {
    fn now(&self) -> u64 {
        match &self.limits.clock {
            Some(clock) => clock(),
            None => SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |since| {
                    u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
                }),
        }
    }

    fn roll(&self) -> MutexGuard<'_, Roll> {
        // Nothing panics while it is held. If something ever did, the list
        // as it stands is still the best there is.
        self.roll.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// A number for a connection: never zero, never given twice.
    fn next_connection(&self) -> u64 {
        let mut roll = self.roll();
        roll.last = roll.last.wrapping_add(1).max(1);
        roll.last
    }

    /// Shows the list as it is now to whoever watches it. Called with the
    /// roll held, so that the lists arrive in the order of the changes.
    fn publish(&self, roll: &Roll) {
        let list: Vec<Connected> = roll
            .entries
            .iter()
            .map(|(_, entry)| entry.clone())
            .collect();
        self.clients.send_modify(|clients| *clients = list);
    }
}

/// A connection the gate has let in. Dropping it tells the gate that it has
/// ended, however that came: what the gate gave to it ends with it.
struct LetIn<'a> {
    shared: &'a Shared,
    connection: u64,
}

impl Drop for LetIn<'_> {
    fn drop(&mut self) {
        self.shared.service.left(self.connection);
    }
}

/// A client in the list of the connected ones, for as long as this lives.
/// Dropping it takes the client out, however its connection ended, and gives
/// its place back.
struct Listed<'a> {
    shared: &'a Shared,
    connection: u64,
    client: ClientInfo,
    /// Dropped after the client is out of the list, in this order.
    _let_in: LetIn<'a>,
    _place: OwnedSemaphorePermit,
}

impl<'a> Listed<'a> {
    fn enter(let_in: LetIn<'a>, client: ClientInfo, place: OwnedSemaphorePermit) -> Self {
        let (shared, connection) = (let_in.shared, let_in.connection);
        let since = shared.now();
        let mut roll = shared.roll();
        let entry = Connected {
            client: client.clone(),
            since,
        };
        roll.entries.push((connection, entry));
        shared.publish(&roll);
        drop(roll);
        Self {
            shared,
            connection,
            client,
            _let_in: let_in,
            _place: place,
        }
    }
}

impl Drop for Listed<'_> {
    fn drop(&mut self) {
        let mut roll = self.shared.roll();
        roll.entries
            .retain(|(connection, _)| *connection != self.connection);
        self.shared.publish(&roll);
    }
}

/// The running server. Dropping it stops it and removes the socket.
pub struct AccessServer {
    path: PathBuf,
    /// Device and inode of the socket this server made. Only that one is
    /// removed in the end.
    socket: (u64, u64),
    shared: Arc<Shared>,
    stop: watch::Sender<bool>,
    task: Option<JoinHandle<()>>,
}

impl AccessServer {
    /// Starts to listen on `path`. Must be called inside a tokio runtime.
    ///
    /// Only the user who runs the program can connect: the directory of the
    /// socket must be this user's and closed to everyone else, the socket
    /// itself is, and every client is asked who it is. What is at `path`
    /// already is never removed or replaced, also not a socket that an
    /// earlier run left behind.
    pub fn bind(path: &Path, service: Arc<dyn Service>) -> Result<Self, AccessError> {
        Self::bind_with(path, service, Limits::default())
    }

    /// Like `bind`, with other limits. For tests.
    pub fn bind_with(
        path: &Path,
        service: Arc<dyn Service>,
        limits: Limits,
    ) -> Result<Self, AccessError> {
        if !path.is_absolute() {
            return Err(AccessError::PathNotAbsolute(path.to_owned()));
        }
        let io = |source| AccessError::Io {
            path: path.to_owned(),
            source,
        };
        // Asked before anything is made at the path.
        let runtime = tokio::runtime::Handle::try_current().map_err(|_| AccessError::NoRuntime)?;
        let me = rustix::process::getuid().as_raw();
        let directory = path
            .parent()
            .ok_or_else(|| AccessError::PathNotAbsolute(path.to_owned()))?;
        let around = std::fs::metadata(directory).map_err(io)?;
        if !around.is_dir() || around.uid() != me || around.mode() & 0o077 != 0 {
            return Err(AccessError::DirectoryNotPrivate(directory.to_owned()));
        }
        // Never remove or replace what someone else put there.
        if path.symlink_metadata().is_ok() {
            return Err(AccessError::PathExists(path.to_owned()));
        }

        let listener = std::os::unix::net::UnixListener::bind(path).map_err(io)?;
        let made = match std::fs::symlink_metadata(path) {
            Ok(made) if made.file_type().is_socket() && made.uid() == me => made,
            // Not what was made here a moment ago: it is left alone.
            Ok(_) => return Err(AccessError::PathExists(path.to_owned())),
            Err(source) => return Err(io(source)),
        };
        let socket = (made.dev(), made.ino());
        // Until its mode is set the socket is open as the umask says. That
        // is why the directory has to be closed to everyone else.
        let listener = match adopt(path, listener) {
            Ok(listener) => listener,
            Err(source) => {
                remove_socket(path, socket);
                return Err(io(source));
            }
        };

        let places = limits.connections.min(Semaphore::MAX_PERMITS);
        let shared = Arc::new(Shared {
            service,
            limits,
            me,
            roll: Mutex::new(Roll::default()),
            clients: watch::Sender::new(Vec::new()),
            cut: watch::Sender::new(0),
            seats: seats::Seats::default(),
            free: Arc::new(Semaphore::new(places)),
            knocks: Arc::default(),
        });
        let (stop, stopped) = watch::channel(false);
        let task = runtime.spawn(accept(listener, Arc::clone(&shared), stopped));
        Ok(Self {
            path: path.to_owned(),
            socket,
            shared,
            stop,
            task: Some(task),
        })
    }

    /// Where the server listens.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The clients connected right now (those whose hello was admitted), in
    /// the order they came. Never more than `Limits::connections`. The
    /// names are the ones the gate gave in `ClientInfo`; what a client
    /// called itself is kept nowhere in this server.
    pub fn clients(&self) -> Vec<Connected> {
        self.shared.clients.borrow().to_vec()
    }

    /// Changes whenever a client is admitted or gone: for a window that
    /// shows the list. Holds the same list as `clients`.
    pub fn watch_clients(&self) -> watch::Receiver<Vec<Connected>> {
        self.shared.clients.subscribe()
    }

    /// Ends every connection now, also one that waits in a call (its future
    /// is dropped) and one that has not said hello yet. The clients are not
    /// told anything. The server goes on listening: who connects afterwards
    /// is asked at the gate like anyone, so switch access off at the gate
    /// first and call this after.
    ///
    /// The connections end as soon as the runtime gets to them, which is at
    /// once but not before this returns; `watch_clients` tells when the
    /// list is empty.
    pub fn disconnect_all(&self) {
        self.shared
            .cut
            .send_modify(|count| *count = count.wrapping_add(1));
    }

    /// Stops listening, ends every connection and removes the socket.
    pub async fn close(mut self) {
        let _ = self.stop.send(true);
        if let Some(task) = self.task.take() {
            let _ = task.await;
        }
    }
}

impl Drop for AccessServer {
    fn drop(&mut self) {
        // Ends the connections with it: they live in the task.
        if let Some(task) = self.task.take() {
            task.abort();
        }
        remove_socket(&self.path, self.socket);
    }
}

/// Closes the new socket to everyone but its owner and hands it to tokio.
fn adopt(path: &Path, listener: std::os::unix::net::UnixListener) -> std::io::Result<UnixListener> {
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    listener.set_nonblocking(true)?;
    UnixListener::from_std(listener)
}

/// Removes what is at `path` if it is the socket with this device and
/// inode, and nothing else.
pub(crate) fn remove_socket(path: &Path, socket: (u64, u64)) {
    let ours = std::fs::symlink_metadata(path)
        .is_ok_and(|found| found.file_type().is_socket() && (found.dev(), found.ino()) == socket);
    if ours {
        let _ = std::fs::remove_file(path);
    }
}

async fn accept(listener: UnixListener, shared: Arc<Shared>, mut stopped: watch::Receiver<bool>) {
    let mut connections = JoinSet::new();
    loop {
        tokio::select! {
            _ = stopped.changed() => break,
            Some(_) = connections.join_next() => {}
            accepted = listener.accept() => {
                let Ok((stream, _)) = accepted else {
                    // Out of file descriptors, for example; do not spin.
                    tokio::time::sleep(ACCEPT_PAUSE).await;
                    continue;
                };
                // Who cannot be told is not this user.
                let Some(peer) = stream
                    .peer_cred()
                    .ok()
                    .filter(|peer| peer.uid() == shared.me)
                else {
                    continue;
                };
                // Which process it is, read now, before its number can be
                // another's. The gate says what follows where it cannot be
                // told. Whether it is that one is asked once it has said
                // hello ([`Inside::settle`]).
                let peer = Arrived::of(&stream, &peer);
                let peer = peer.map(|arrived| (Peer::said_by(&arrived), arrived));
                // Every one gets this far, and the oldest that has said
                // nothing goes for it: a place is taken with the key.
                let knocking = shared.knocks.enter(shared.limits.knocking);
                let cut = shared.cut.subscribe();
                connections.spawn(connection(
                    stream,
                    peer,
                    knocking,
                    Arc::clone(&shared),
                    cut,
                ));
            }
        }
    }
    // Ends the connections that are still open.
    connections.shutdown().await;
}

/// One client from its first byte to its end.
async fn connection(
    stream: UnixStream,
    peer: Option<(Option<Peer>, Arrived)>,
    knocking: knocks::Knocking,
    shared: Arc<Shared>,
    mut cut: watch::Receiver<u64>,
) {
    tokio::select! {
        () = serve(stream, peer, knocking, &shared) => {}
        // `disconnect_all`. Dropping `serve` closes the socket, drops the
        // call it may wait in and takes the client out of the list.
        _ = cut.changed() => {}
    }
}

type Stream = BufReader<UnixStream>;

/// The look at whether the process at the other end runs inside an isolated
/// pane (`crate::peer_lineage`, finding T10 of the threat model): before the
/// hello of a client goes to the gate, and again before a call once a pane was isolated since
/// the last look. It stands beside everything the gate asks of a client (its
/// key, its program) and takes the place of none of it.
struct Inside<'a> {
    check: Option<&'a dyn PeerCheck>,
    peer: Option<Peer>,
    /// What the connection said of `peer`, until it was looked at.
    arrived: Option<Arrived>,
    /// How many isolations there were at the last look.
    looked_at: u64,
}

impl<'a> Inside<'a> {
    fn of(shared: &'a Shared, peer: Option<(Option<Peer>, Arrived)>) -> Self {
        let (peer, arrived) = peer.map_or((None, None), |(peer, arrived)| (peer, Some(arrived)));
        Self {
            check: shared.limits.peers.as_deref(),
            peer,
            arrived,
            looked_at: 0,
        }
    }

    /// Whether the process that is said to have connected did: from here on
    /// the peer is that one, or nobody (`crate::arrived`).
    async fn settle(&mut self) {
        let Some(arrived) = self.arrived.take() else {
            return;
        };
        let check = self.check;
        let is_box = |process| async move {
            match check {
                Some(check) => check.is_box(process).await,
                None => false,
            }
        };
        if arrived.who(is_box).await.is_none() {
            self.peer = None;
        }
    }

    /// Whether the connection ends here: the process runs inside an
    /// isolated pane, or nobody can say that it does not. `first` for the
    /// look before the greeting; later only if a pane was isolated since.
    async fn is_turned_away(&mut self, first: bool) -> bool {
        let Some(check) = self.check else {
            return false;
        };
        // Read before the look: an isolation during it asks again.
        let isolations = check.isolations();
        if !first && isolations == self.looked_at {
            return false;
        }
        self.looked_at = isolations;
        // The process that connected, not whoever has its number by now:
        // one that has ended is one the system does not name.
        // And one that ended while it was looked at was not looked at.
        let process = self.peer.as_ref().and_then(Peer::number);
        let away = if first {
            check.turns_away(process).await
        } else {
            check.turns_away_admitted(process).await
        };
        away || self.peer.as_ref().and_then(Peer::number) != process
    }
}

async fn serve(
    stream: UnixStream,
    peer: Option<(Option<Peer>, Arrived)>,
    knocking: knocks::Knocking,
    shared: &Shared,
) {
    let mut stream = BufReader::new(stream);
    let mut inside = Inside::of(shared, peer);
    let Some(listed) = greet(&mut stream, &mut inside, knocking, shared).await else {
        return;
    };
    tokio::select! {
        () = attend(&mut stream, shared, &listed, &mut inside) => {}
        // The user removed this client. Dropping `attend` drops the call it
        // may wait in, and returning closes the socket and takes the client
        // out of the list. It is told nothing, as with `disconnect_all`.
        () = shared.service.ended(listed.connection) => {}
    }
    // The socket closes before the place is anybody else's.
    drop(stream);
}

/// Answers the calls of an admitted client until it goes or is sent away.
async fn attend(
    stream: &mut Stream,
    shared: &Shared,
    listed: &Listed<'_>,
    inside: &mut Inside<'_>,
) {
    // Its place among the connections, which it gives to a new client if
    // it is the one that has been silent longest when all are taken.
    let seat = shared.seats.take(listed.connection);
    // The id of the call before, which the next one has to exceed.
    let mut last: Option<u64> = None;
    loop {
        seat.silent();
        let next = tokio::select! {
            next = timeout(shared.limits.idle_patience, next_message(stream)) => next,
            // It gives its place: no call of it is under way. The gate
            // hears of it first, for the log; the connection is closed
            // without a word, as for a client silent for too long.
            () = seat.asked_to_leave() => {
                shared.service.gave_way(listed.connection, &listed.client);
                return;
            }
        };
        let (id, tool, wants_notice) = match next {
            Ok(Incoming::Message(ClientMessage::Call { id, tool })) => (id, tool, false),
            Ok(Incoming::Message(ClientMessage::CallWithNotice { id, tool })) => (id, tool, true),
            Ok(Incoming::Message(ClientMessage::Hello { .. })) => {
                let refusal = refused(None, RefusalCode::Protocol, SECOND_HELLO);
                send(stream, &refusal).await;
                return;
            }
            Ok(Incoming::Refused(refusal)) => {
                send(stream, &refusal).await;
                return;
            }
            // The client is gone, or silent for too long.
            Ok(Incoming::End) | Err(_) => return,
        };
        // Its pane may have been isolated since the client was greeted. Until
        // that is known no call of it is under way: it holds its place as a
        // silent client does, and no longer (finding N9 of the second review
        // of 27 December 2026).
        let away = tokio::select! {
            biased;
            away = inside.is_turned_away(false) => away,
            () = seat.asked_to_leave() => {
                shared.service.gave_way(listed.connection, &listed.client);
                return;
            }
        };
        if away {
            return;
        }
        seat.heard();
        if last.is_some_and(|last| id <= last) {
            let refusal = refused(Some(id), RefusalCode::Protocol, ID_ORDER);
            if !send(stream, &refusal).await {
                return;
            }
            continue;
        }
        last = Some(id);

        let answered = asking::answered(stream, shared, listed, id, tool, wants_notice).await;
        let Some(answer) = answered else {
            return;
        };
        let line = if id_of(&answer) == Some(id) {
            encode(&answer)
                .or_else(|| encode(&refused(Some(id), RefusalCode::Busy, ANSWER_TOO_LONG)))
        } else {
            // Not passed on: the client would take it for the answer to
            // another call, or for none.
            encode(&refused(Some(id), RefusalCode::Busy, NO_ANSWER))
        };
        let Some(line) = line else {
            return;
        };
        if !write_line(stream, &line).await {
            return;
        }
    }
}

/// Takes the hello of a client to the gate. Returns the client if it was
/// admitted and has its welcome; otherwise the connection is over.
async fn greet<'a>(
    stream: &mut Stream,
    inside: &mut Inside<'_>,
    knocking: knocks::Knocking,
    shared: &'a Shared,
) -> Option<Listed<'a>> {
    // Nothing in time, or somebody else needs the room: closed without a
    // word. The log hears of it once in a while.
    let said = timeout(shared.limits.hello_patience, next_message(stream));
    let first = knocks::heard_or_sent_away(said, knocking.sent_away()).await;
    drop(knocking);
    let first = first.and_then(Result::ok).unwrap_or(Incoming::End);
    if !matches!(first, Incoming::Message(ClientMessage::Hello { .. })) {
        shared.service.no_hello();
    }
    // Before anything is answered, and before the gate hears of it: who runs
    // in an isolated pane learns nothing here, not even that there is a gate.
    // Behind the line and not before it: whoever has said hello stands in
    // nobody's way in the room above, and a crowd there does not send a
    // client away that is only being looked at (finding M5 of the review of
    // 27 December 2026).
    if !matches!(first, Incoming::End) {
        inside.settle().await;
        if inside.is_turned_away(true).await {
            return None;
        }
    }
    let (protocol, role, name, key) = match first {
        Incoming::Message(ClientMessage::Hello {
            protocol,
            role,
            name,
            key,
        }) => (protocol, role, name, key),
        Incoming::Message(
            ClientMessage::Call { id, .. } | ClientMessage::CallWithNotice { id, .. },
        ) => {
            let refusal = refused(Some(id), RefusalCode::Protocol, HELLO_FIRST);
            send(stream, &refusal).await;
            return None;
        }
        Incoming::Refused(refusal) => {
            send(stream, &refusal).await;
            return None;
        }
        Incoming::End => return None,
    };
    let connection = shared.next_connection();
    let knock = Knock {
        connection,
        peer: inside.peer.as_ref(),
        protocol,
        role: &role,
        name: &name,
        key: key.as_ref(),
    };
    match shared.service.hello_from(&knock).await {
        Ok((client, welcome @ ServerMessage::Welcome { .. })) => {
            let let_in = LetIn { shared, connection };
            let Some(place) = place_for_one(shared).await else {
                let refusal = shared.service.no_place(connection, &client);
                drop(let_in);
                send(stream, &refusal).await;
                return None;
            };
            // In the list before the welcome is on its way.
            let listed = Listed::enter(let_in, client, place);
            send(stream, &welcome).await.then_some(listed)
        }
        Err(refusal @ ServerMessage::Refused { id: None, .. }) => {
            send(stream, &refusal).await;
            None
        }
        // Not what a hello is answered with. It is not passed on, and the
        // client is not admitted.
        _ => {
            shared.service.left(connection);
            let refusal = refused(None, RefusalCode::Busy, NOT_ADMITTED);
            send(stream, &refusal).await;
            None
        }
    }
}

/// A place for a client the gate has let in. Where every one is taken, one
/// client that has been silent long enough for what it is gives its own, and
/// not more often than the pause allows (`seats`).
async fn place_for_one(shared: &Shared) -> Option<OwnedSemaphorePermit> {
    let free = Arc::clone(&shared.free);
    if let Ok(place) = Arc::clone(&free).try_acquire_owned() {
        return Some(place);
    }
    if !shared.seats.ask_one_to_leave(shared.limits.yielding()) {
        return None;
    }
    timeout(YIELD_PATIENCE, free.acquire_owned())
        .await
        .ok()?
        .ok()
}

/// Returns when the client has closed its side or the connection is
/// broken. Reads nothing: what the client sent ahead stays where it is.
async fn gone(stream: &UnixStream) {
    loop {
        match stream.ready(Interest::READABLE).await {
            Ok(ready) if !ready.is_read_closed() => {}
            // Closed, or the socket cannot be asked: over either way.
            _ => return,
        }
        // Not closed, so the client has sent something ahead. From now on
        // the socket says "readable" every time it is asked, until that is
        // read. Asking again after a rest instead of at once keeps this
        // from spinning.
        tokio::time::sleep(LOOK_AGAIN).await;
    }
}

/// How reading a line ended.
enum Line {
    /// The line, without its line break.
    Complete(Vec<u8>),
    /// The client closed its side. Half a line that came before is no
    /// message.
    End,
    /// More than `MAX_LINE` bytes without a line break.
    TooLong,
}

/// Reads up to the next line break and never keeps more than `MAX_LINE`
/// bytes.
async fn read_line(stream: &mut Stream) -> std::io::Result<Line> {
    let mut line = Vec::new();
    loop {
        let available = stream.fill_buf().await?;
        if available.is_empty() {
            return Ok(Line::End);
        }
        let end = available.iter().position(|byte| *byte == b'\n');
        let part = &available[..end.unwrap_or(available.len())];
        if line.len() + part.len() > MAX_LINE {
            return Ok(Line::TooLong);
        }
        line.extend_from_slice(part);
        let used = end.map_or(available.len(), |end| end + 1);
        stream.consume(used);
        if end.is_some() {
            return Ok(Line::Complete(line));
        }
    }
}

/// What the next line of a client turned out to be.
enum Incoming {
    Message(ClientMessage),
    /// No message. The client is told this and disconnected.
    Refused(ServerMessage),
    /// The client closed its side, or the connection is broken.
    End,
}

async fn next_message(stream: &mut Stream) -> Incoming {
    loop {
        let line = match read_line(stream).await {
            Ok(Line::Complete(line)) => line,
            Ok(Line::TooLong) => {
                let sentence = format!("a message is one line of at most {MAX_LINE} bytes");
                return Incoming::Refused(refused(None, RefusalCode::Protocol, &sentence));
            }
            Ok(Line::End) | Err(_) => return Incoming::End,
        };
        if is_blank(&line) {
            continue;
        }
        return match parse(&line) {
            Ok(message) => Incoming::Message(message),
            Err(refusal) => Incoming::Refused(refusal),
        };
    }
}

/// An empty line, or one of nothing but blanks, as a client leaves it that
/// ends its lines with a carriage return and a line feed.
fn is_blank(line: &[u8]) -> bool {
    line.iter()
        .all(|byte| matches!(*byte, b' ' | b'\t' | b'\r'))
}

/// Reads a message from a line of JSON. The error is the refusal for a line
/// that is none.
fn parse(line: &[u8]) -> Result<ClientMessage, ServerMessage> {
    if crowded(line) {
        return Err(refused(None, RefusalCode::Protocol, NOT_MESSAGE));
    }
    let Ok(value) = serde_json::from_slice::<Value>(line) else {
        return Err(refused(None, RefusalCode::Protocol, NOT_OBJECT));
    };
    // serde would also read a message from a list with the fields in
    // order, and the tool inside a call as well. Only the documented form
    // is taken.
    let Value::Object(fields) = &value else {
        return Err(refused(None, RefusalCode::Protocol, NOT_OBJECT));
    };
    let id = fields.get("id").and_then(Value::as_u64);
    let tool_is_object = fields.get("tool").is_none_or(Value::is_object);
    match serde_json::from_value::<ClientMessage>(value) {
        Ok(message) if tool_is_object => Ok(message),
        _ => Err(refused(id, RefusalCode::Protocol, NOT_MESSAGE)),
    }
}

/// Whether `line` has more than `MAX_COMMAS` commas outside of its strings.
///
/// Every value in a list or an object but the first follows a comma, and
/// the parser itself refuses lists and objects nested more than 128 deep.
/// Together that bounds how many values the JSON parser makes of a line,
/// whatever the line holds. In JSON a quotation mark outside of a string
/// begins one, and inside it ends the string unless a backslash stands
/// before it; for a line that is no JSON the count does not matter, because
/// the parser refuses it.
fn crowded(line: &[u8]) -> bool {
    let mut in_string = false;
    let mut escaped = false;
    let mut commas = 0_usize;
    for byte in line {
        if in_string {
            if escaped {
                escaped = false;
            } else if *byte == b'\\' {
                escaped = true;
            } else if *byte == b'"' {
                in_string = false;
            }
        } else if *byte == b'"' {
            in_string = true;
        } else if *byte == b',' {
            commas += 1;
            if commas > MAX_COMMAS {
                return true;
            }
        }
    }
    false
}

fn refused(id: Option<u64>, code: RefusalCode, message: &str) -> ServerMessage {
    ServerMessage::Refused {
        id,
        code,
        message: message.to_owned(),
        level: None,
    }
}

/// The id an answer carries.
fn id_of(message: &ServerMessage) -> Option<u64> {
    match message {
        ServerMessage::Welcome { .. } => None,
        ServerMessage::Done { id, .. }
        | ServerMessage::Panes { id, .. }
        | ServerMessage::Content { id, .. }
        | ServerMessage::Opened { id, .. }
        | ServerMessage::Profiles { id, .. }
        | ServerMessage::HostSessions { id, .. }
        | ServerMessage::Agent { id, .. }
        | ServerMessage::Inbox { id, .. }
        | ServerMessage::Folders { id, .. }
        | ServerMessage::FolderCreated { id, .. }
        | ServerMessage::Waited { id, .. }
        | ServerMessage::Record { id, .. }
        | ServerMessage::Access { id, .. }
        | ServerMessage::PaneRights { id, .. }
        | ServerMessage::Forwards { id, .. }
        | ServerMessage::AgentSessions { id, .. }
        | ServerMessage::Resumed { id, .. } => Some(*id),
        // No answer: nothing the service gives back may be one.
        ServerMessage::Asking { .. } => None,
        ServerMessage::Refused { id, .. } => *id,
    }
}

/// Takes what is written into it up to `MAX_LINE` bytes and fails beyond.
struct Bounded(Vec<u8>);

impl std::io::Write for Bounded {
    fn write(&mut self, part: &[u8]) -> std::io::Result<usize> {
        if self.0.len() + part.len() > MAX_LINE {
            return Err(std::io::ErrorKind::InvalidData.into());
        }
        self.0.extend_from_slice(part);
        Ok(part.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// `message` as one line with its line break. `None` if it is longer than
/// a line may be.
///
/// No line carries the key of a client: it would let whoever reads it in as
/// another. Hidden here, in the one place every answer passes, so that no text
/// of any tool is left out (a pane, a record, a title a program set, a name);
/// what stands in its place is plain text inside a JSON string as well.
fn encode(message: &ServerMessage) -> Option<Vec<u8>> {
    let mut line = Bounded(Vec::new());
    // Compact JSON has no line break: one message, one line.
    serde_json::to_writer(&mut line, message).ok()?;
    let line = String::from_utf8(line.0).ok()?;
    let mut line = crate::client_keys::hide_keys(&line)
        .into_owned()
        .into_bytes();
    line.push(b'\n');
    Some(line)
}

/// Writes one line. False if the client did not take it in time or is
/// gone; the connection is over then.
async fn write_line(stream: &mut Stream, line: &[u8]) -> bool {
    let written = timeout(WRITE_PATIENCE, stream.get_mut().write_all(line)).await;
    matches!(written, Ok(Ok(())))
}

/// Sends one message. False if it did not reach the client.
async fn send(stream: &mut Stream, message: &ServerMessage) -> bool {
    match encode(message) {
        Some(line) => write_line(stream, &line).await,
        None => false,
    }
}
