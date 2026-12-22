//! A screen lock and a suspend, as logind says them on the system bus
//! (`docs/SPEC.md`, "Selbstsperre des Tresors").
//!
//! The watcher is a task of its own. It connects to the bus, asks logind
//! for the session of this process (`GetSessionByPID`, else
//! `GetSession("auto")`), and listens to three signals of logind and of
//! nobody else: `Lock` of that session, `PropertiesChanged` of that session
//! where `LockedHint` becomes true, and `PrepareForSleep(true)` of the
//! manager. What it hears it only tells the core ([`Seen`]); the core
//! decides and locks. It sends nothing to the bus but the calls to find
//! the session and the rules of what it wants to hear.
//!
//! Nothing hangs on it: without a bus, without logind, without a session,
//! or once the connection is lost, the core is told that it watches
//! nothing ([`Seen::Watching`] `false`), everything else goes on, and the
//! watcher tries again at most every [`RETRY_EVERY`]. Each try gives up
//! after [`PATIENCE`]. The watcher never waits on the core's own task, and
//! it ends with the core.
//!
//! A signal that only looks like logind's (one sent to this connection by
//! another program) can at worst lock the vault: it never opens anything.

use std::collections::HashMap;
use std::pin::Pin;
use std::time::Duration;

use tokio::sync::mpsc;
// The trait of the streams of zbus, as zbus itself hands it on: the crate
// it comes from is no dependency of the core.
use zbus::export::futures_core::Stream;
use zbus::message::Type as MessageType;
use zbus::{Connection, MatchRule, Message, MessageStream, OwnedObjectPath, Variant};

/// The name of logind on the system bus. Only it may send what is heard.
const LOGIND: &str = "org.freedesktop.login1";
/// The object of logind's manager.
const MANAGER_PATH: &str = "/org/freedesktop/login1";
const MANAGER: &str = "org.freedesktop.login1.Manager";
const SESSION: &str = "org.freedesktop.login1.Session";
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";
/// The longest wait for a connection, the session and the subscriptions.
pub const PATIENCE: Duration = Duration::from_secs(10);
/// How often a bus that cannot be reached, or a connection that was lost,
/// is tried again at most.
pub const RETRY_EVERY: Duration = Duration::from_secs(60);
/// What the watcher has seen and the core not yet taken.
const QUEUE: usize = 16;

/// The bus on which logind is heard.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScreenLockBus {
    /// The system bus of this machine, where logind is.
    System,
    /// A bus at this address, for tests.
    Address(String),
}

/// What the watcher tells the core.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Seen {
    /// Whether the subscription to logind stands now.
    Watching(bool),
    /// The session was locked: `Lock`, or `LockedHint` became true.
    ScreenLocked,
    /// The machine is about to sleep: `PrepareForSleep(true)`.
    Sleeping,
}

/// Starts the watcher on the current tokio runtime. It ends when the
/// receiver is dropped.
pub(crate) fn start(bus: ScreenLockBus) -> mpsc::Receiver<Seen> {
    let (seen, receiver) = mpsc::channel(QUEUE);
    tokio::spawn(watch(bus, seen));
    receiver
}

async fn watch(bus: ScreenLockBus, core: mpsc::Sender<Seen>) {
    loop {
        let tried = tokio::time::Instant::now();
        tokio::select! {
            () = core.closed() => return,
            () = listen(&bus, &core) => {}
        }
        if core.send(Seen::Watching(false)).await.is_err() {
            return;
        }
        tokio::select! {
            () = core.closed() => return,
            () = tokio::time::sleep_until(tried + RETRY_EVERY) => {}
        }
    }
}

/// The connection and the three subscriptions, while they stand.
struct Listening {
    _connection: Connection,
    lock: MessageStream,
    hint: MessageStream,
    sleep: MessageStream,
}

/// Subscribes and tells the core what is heard, until the connection is
/// lost or cannot be made.
async fn listen(bus: &ScreenLockBus, core: &mpsc::Sender<Seen>) {
    let Ok(Some(mut listening)) = tokio::time::timeout(PATIENCE, subscribe(bus)).await else {
        return;
    };
    if core.send(Seen::Watching(true)).await.is_err() {
        return;
    }
    loop {
        let heard = tokio::select! {
            message = next(&mut listening.lock) => message.map(|message| {
                message.ok().map(|_| Seen::ScreenLocked)
            }),
            message = next(&mut listening.hint) => message.map(|message| {
                message.ok().filter(locked_hint).map(|_| Seen::ScreenLocked)
            }),
            message = next(&mut listening.sleep) => message.map(|message| {
                message.ok().filter(going_to_sleep).map(|_| Seen::Sleeping)
            }),
        };
        match heard {
            // A stream ends when its connection is gone.
            None => return,
            Some(None) => {}
            Some(Some(seen)) => {
                if core.send(seen).await.is_err() {
                    return;
                }
            }
        }
    }
}

async fn subscribe(bus: &ScreenLockBus) -> Option<Listening> {
    let builder = match bus {
        ScreenLockBus::System => zbus::connection::Builder::system(),
        ScreenLockBus::Address(address) => zbus::connection::Builder::address(address.as_str()),
    };
    let connection = builder.build().await.ok()?;
    let session = own_session(&connection).await?;
    let session = session.as_str();
    let lock = heard(&connection, signal(SESSION, "Lock", session)).await?;
    let hint = heard(
        &connection,
        signal(PROPERTIES, "PropertiesChanged", session),
    )
    .await?;
    let sleep = heard(
        &connection,
        signal(MANAGER, "PrepareForSleep", MANAGER_PATH),
    )
    .await?;
    Some(Listening {
        _connection: connection,
        lock,
        hint,
        sleep,
    })
}

/// The session of this process, as logind names it.
async fn own_session(connection: &Connection) -> Option<OwnedObjectPath> {
    let by_process = connection
        .call_method(
            Some(LOGIND),
            MANAGER_PATH,
            Some(MANAGER),
            "GetSessionByPID",
            &std::process::id(),
        )
        .await;
    let reply = match by_process {
        Ok(reply) => reply,
        // Not in a session itself (started by a service manager, say):
        // the session logind takes for this user.
        Err(_) => connection
            .call_method(
                Some(LOGIND),
                MANAGER_PATH,
                Some(MANAGER),
                "GetSession",
                &"auto",
            )
            .await
            .ok()?,
    };
    reply.body().deserialize::<OwnedObjectPath>().ok()
}

/// A rule for a signal of logind on this object.
fn signal<'a>(interface: &'a str, member: &'a str, path: &'a str) -> zbus::Result<MatchRule<'a>> {
    let rule = MatchRule::builder()
        .msg_type(MessageType::Signal)
        .sender(LOGIND)
        .interface(interface)
        .member(member)
        .path(path);
    // Of the properties, only those of the session.
    let rule = if interface == PROPERTIES {
        rule.arg(0, SESSION)
    } else {
        rule
    };
    rule.build()
}

/// The stream of what matches the rule, once the bus has taken the rule.
async fn heard(
    connection: &Connection,
    rule: zbus::Result<MatchRule<'_>>,
) -> Option<MessageStream> {
    MessageStream::for_match_rule(rule.ok()?, connection, None)
        .await
        .ok()
}

async fn next(stream: &mut MessageStream) -> Option<zbus::Result<Message>> {
    std::future::poll_fn(|context| Pin::new(&mut *stream).poll_next(context)).await
}

/// Whether the properties of the session changed with `LockedHint` true.
fn locked_hint(message: &Message) -> bool {
    let body = message.body();
    let Ok((interface, changed, _)) =
        body.deserialize::<(String, HashMap<String, Variant<'_>>, Vec<String>)>()
    else {
        return false;
    };
    interface == SESSION && matches!(changed.get("LockedHint"), Some(Variant::Bool(true)))
}

/// Whether logind says the machine goes to sleep now (and not that it woke).
fn going_to_sleep(message: &Message) -> bool {
    message.body().deserialize::<bool>().unwrap_or(false)
}
