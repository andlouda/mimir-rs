//! A screen lock and a suspend, as logind says them on the system bus
//! (`docs/SPEC.md`, "Selbstsperre des Tresors").
//!
//! The watcher is a task of its own. It connects to the bus, asks logind
//! for the session of this process (`GetSessionByPID`), and listens to
//! three signals of logind and of nobody else: `Lock` of that session,
//! `PropertiesChanged` of that session where `LockedHint` becomes true, and
//! `PrepareForSleep(true)` of the manager. A process that is in no session
//! of its own (started by the service manager of the user, say) listens to
//! `Lock` and `LockedHint` of every session of this user instead, as logind
//! lists them when the signal comes ([`Whose::Users`]): never to one
//! session logind would pick for it, which may not be the one the user
//! looks at (finding L5 of the third review). What it hears it only tells
//! the core ([`Seen`]); the core decides and locks.
//!
//! Before a suspend logind waits for Mimir: the watcher holds a delay of
//! the sleep (`Inhibit("sleep", …, "delay")`) and hands it to the core with
//! [`Seen::Sleeping`]; the core drops it once the vault is locked, and the
//! watcher takes a new one when the machine wakes. logind waits at most as
//! long as it allows (`InhibitDelayMaxSec`); without the delay (logind
//! refuses it) the vault is locked all the same, only maybe after the
//! machine went to sleep, and the clocks notice that sleep as well
//! (`crate::vault_lock::SleepWatch`).
//!
//! What it does not hear: a screen locker that does not tell logind that
//! the screen is locked (neither `Lock` nor `LockedHint`). The page says so.
//!
//! It sends nothing to the bus but the calls to find the session and the
//! sessions of the user, the delay of the sleep, and the rules of what it
//! wants to hear.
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
use std::os::fd::OwnedFd;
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
#[derive(Debug)]
pub(crate) enum Seen {
    /// Whether the subscription to logind stands now.
    Watching(bool),
    /// The session was locked: `Lock`, or `LockedHint` became true.
    ScreenLocked,
    /// The machine is about to sleep: `PrepareForSleep(true)`, with the
    /// delay logind granted, which the core drops once the vault is locked.
    Sleeping(Option<SleepDelay>),
}

/// A delay of the next sleep that logind granted: the machine does not go
/// to sleep while it is held, at most as long as logind allows. Dropping it
/// lets the machine sleep.
#[derive(Debug)]
pub(crate) struct SleepDelay {
    _held: OwnedFd,
}

/// Whose screen locks are heard.
#[derive(Debug, Clone)]
enum Whose {
    /// The session of this process.
    Own(OwnedObjectPath),
    /// Every session of this user (this number), as logind lists them when
    /// a signal comes: this process is in no session of its own.
    Users(u32),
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
    connection: Connection,
    whose: Whose,
    lock: MessageStream,
    hint: MessageStream,
    sleep: MessageStream,
    /// The delay of the next sleep, while logind grants one.
    delay: Option<SleepDelay>,
}

/// What one message that came is.
enum Heard {
    /// Not one that counts.
    Nothing,
    /// A lock of a session (`Lock`, or `LockedHint` true), on this object.
    Locked(Option<String>),
    /// `PrepareForSleep`: going to sleep (`true`) or woken (`false`).
    Sleep(bool),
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
                message.ok().map_or(Heard::Nothing, |message| Heard::Locked(path_of(&message)))
            }),
            message = next(&mut listening.hint) => message.map(|message| match message {
                Ok(message) if locked_hint(&message) => Heard::Locked(path_of(&message)),
                _ => Heard::Nothing,
            }),
            message = next(&mut listening.sleep) => message.map(|message| {
                message.ok().map_or(Heard::Nothing, |message| Heard::Sleep(going_to_sleep(&message)))
            }),
        };
        let seen = match heard {
            // A stream ends when its connection is gone.
            None => return,
            Some(Heard::Nothing) => None,
            Some(Heard::Locked(path)) => {
                is_heard(&listening.connection, &listening.whose, path.as_deref())
                    .await
                    .then_some(Seen::ScreenLocked)
            }
            Some(Heard::Sleep(true)) => Some(Seen::Sleeping(listening.delay.take())),
            Some(Heard::Sleep(false)) => {
                // Woken: a delay for the next sleep.
                if listening.delay.is_none() {
                    listening.delay = delay_sleep(&listening.connection).await;
                }
                None
            }
        };
        if let Some(seen) = seen {
            if core.send(seen).await.is_err() {
                return;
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
    let whose = match own_session(&connection).await {
        Some(session) => Whose::Own(session),
        None => {
            let me = rustix::process::getuid().as_raw();
            // Only if logind lists the sessions: otherwise nothing could be
            // told apart, and nothing is heard.
            users_sessions(&connection, me).await?;
            Whose::Users(me)
        }
    };
    let path = match &whose {
        Whose::Own(session) => Some(session.as_str()),
        Whose::Users(_) => None,
    };
    let lock = heard(&connection, signal(SESSION, "Lock", path)).await?;
    let hint = heard(&connection, signal(PROPERTIES, "PropertiesChanged", path)).await?;
    let sleep = heard(
        &connection,
        signal(MANAGER, "PrepareForSleep", Some(MANAGER_PATH)),
    )
    .await?;
    let delay = delay_sleep(&connection).await;
    Some(Listening {
        connection,
        whose,
        lock,
        hint,
        sleep,
        delay,
    })
}

/// The session of this process, as logind names it; `None` if it is in
/// none.
async fn own_session(connection: &Connection) -> Option<OwnedObjectPath> {
    let reply = connection
        .call_method(
            Some(LOGIND),
            MANAGER_PATH,
            Some(MANAGER),
            "GetSessionByPID",
            &std::process::id(),
        )
        .await
        .ok()?;
    reply.body().deserialize::<OwnedObjectPath>().ok()
}

/// The objects of the sessions of the user with this number, as logind
/// lists them now (`ListSessions`); `None` if it does not answer.
async fn users_sessions(connection: &Connection, uid: u32) -> Option<Vec<String>> {
    let reply = connection
        .call_method(
            Some(LOGIND),
            MANAGER_PATH,
            Some(MANAGER),
            "ListSessions",
            &(),
        )
        .await
        .ok()?;
    let sessions = reply
        .body()
        .deserialize::<Vec<(String, u32, String, String, OwnedObjectPath)>>()
        .ok()?;
    Some(
        sessions
            .into_iter()
            .filter(|(_, owner, _, _, _)| *owner == uid)
            .map(|(_, _, _, _, path)| path.as_str().to_owned())
            .collect(),
    )
}

/// Whether a lock on this object is one of the screens this watcher hears.
/// The rule of the own session names its object already. For the sessions
/// of the user, logind is asked when the signal comes; if it does not
/// answer, the lock counts: a lock too many only locks the vault.
async fn is_heard(connection: &Connection, whose: &Whose, path: Option<&str>) -> bool {
    match whose {
        Whose::Own(_) => true,
        Whose::Users(uid) => match users_sessions(connection, *uid).await {
            Some(sessions) => path.is_some_and(|path| sessions.iter().any(|known| known == path)),
            None => true,
        },
    }
}

/// Asks logind to wait for Mimir before the next sleep; `None` if it does
/// not grant it.
async fn delay_sleep(connection: &Connection) -> Option<SleepDelay> {
    let reply = connection
        .call_method(
            Some(LOGIND),
            MANAGER_PATH,
            Some(MANAGER),
            "Inhibit",
            &(
                "sleep",
                "Mimir",
                "Lock the vault before the machine sleeps",
                "delay",
            ),
        )
        .await
        .ok()?;
    let held = reply.body().deserialize::<zbus::OwnedFd>().ok()?;
    Some(SleepDelay {
        _held: OwnedFd::from(held),
    })
}

/// The object a signal came from.
fn path_of(message: &Message) -> Option<String> {
    message.header().path().map(|path| path.as_str().to_owned())
}

/// A rule for a signal of logind, on this object or on any.
fn signal<'a>(
    interface: &'a str,
    member: &'a str,
    path: Option<&'a str>,
) -> zbus::Result<MatchRule<'a>> {
    let rule = MatchRule::builder()
        .msg_type(MessageType::Signal)
        .sender(LOGIND)
        .interface(interface)
        .member(member);
    let rule = match path {
        Some(path) => rule.path(path),
        None => rule,
    };
    // Of the properties, only those of a session.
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
