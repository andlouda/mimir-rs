//! A screen lock as the screen saver of the desktop says it on the session
//! bus (`docs/SPEC.md`, "Erst gehört, dann geglaubt"): the signal
//! `ActiveChanged(true)` of `org.freedesktop.ScreenSaver`. A second source
//! beside logind ([`crate::screen_lock`]), for desktops whose locker tells the
//! one and not the other.
//!
//! Without a session bus, or with nobody who has that name on it, this source
//! is not there and nothing else changes. The subscription counts as standing
//! only while somebody has the name; when it changes hands or goes, this one
//! is over and is tried anew ([`crate::screen_lock::RETRY_EVERY`]).
//!
//! It sends nothing but the rules of what it wants to hear and the question
//! whether the name is taken, which starts no program.
//!
//! Any program of the user can take the name. A signal that is made up locks
//! the vault, and lets the user's own sealed choice "only on screen lock and
//! suspend" hold; it opens nothing and changes no other choice.

use tokio::sync::mpsc;
use zbus::message::Type as MessageType;
use zbus::{Connection, MatchRule, Message, MessageStream};

use crate::screen_lock::{connect, heard, next, ScreenLockBus, Seen, PATIENCE};

/// The name of the screen saver on the session bus, and of its interface.
const SAVER: &str = "org.freedesktop.ScreenSaver";
/// The bus itself: its name, its interface and its object.
const BUS: &str = "org.freedesktop.DBus";
const BUS_PATH: &str = "/org/freedesktop/DBus";

/// The connection and the two subscriptions, while they stand.
struct Listening {
    _connection: Connection,
    active: MessageStream,
    /// The name got another owner, or none.
    owner: MessageStream,
}

/// Subscribes and tells the core what is heard, until the connection is lost,
/// the name changes hands, or neither can be had.
pub(crate) async fn listen(bus: &ScreenLockBus, core: &mpsc::Sender<Seen>) {
    let Ok(Some(mut listening)) = tokio::time::timeout(PATIENCE, subscribe(bus)).await else {
        return;
    };
    if core.send(Seen::Watching(true)).await.is_err() {
        return;
    }
    loop {
        let message = tokio::select! {
            message = next(&mut listening.active) => message,
            // Whoever has the name now is somebody else than before.
            _ = next(&mut listening.owner) => return,
        };
        match message {
            // A stream ends when its connection is gone.
            None => return,
            Some(Ok(message)) if became_active(&message) => {
                if core.send(Seen::ScreenLocked).await.is_err() {
                    return;
                }
            }
            Some(_) => {}
        }
    }
}

async fn subscribe(bus: &ScreenLockBus) -> Option<Listening> {
    let connection = connect(bus).await?;
    let active = MatchRule::builder()
        .msg_type(MessageType::Signal)
        .sender(SAVER)
        .interface(SAVER)
        .member("ActiveChanged")
        .build();
    let active = heard(&connection, active).await?;
    let owner = MatchRule::builder()
        .msg_type(MessageType::Signal)
        .sender(BUS)
        .interface(BUS)
        .member("NameOwnerChanged")
        .arg(0, SAVER)
        .build();
    let owner = heard(&connection, owner).await?;
    // Asked once both rules stand, so that no change of hands is missed.
    has_owner(&connection).await?.then_some(Listening {
        _connection: connection,
        active,
        owner,
    })
}

/// Whether somebody has the name of the screen saver; `None` if the bus does
/// not answer.
async fn has_owner(connection: &Connection) -> Option<bool> {
    let reply = connection
        .call_method(Some(BUS), BUS_PATH, Some(BUS), "NameHasOwner", &SAVER)
        .await
        .ok()?;
    reply.body().deserialize::<bool>().ok()
}

/// Whether the signal says that the saver became active (and not that it
/// ended).
fn became_active(message: &Message) -> bool {
    message.body().deserialize::<bool>().unwrap_or(false)
}
