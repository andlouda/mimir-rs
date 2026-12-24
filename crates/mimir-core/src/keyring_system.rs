//! The system's keyring through the Secret Service API of D-Bus: Mimir's
//! own small client over `zbus` (`docs/SPEC.md`, "Der System-Schlüsselbund
//! als zweite Quelle"; `docs/BLOCKED.md`, "System-Schlüsselbund: eigener
//! Client über zbus").
//!
//! Built with the feature `system-keyring` of `mimir-core`. Nothing of
//! Mimir needs it: without a keyring on the session bus the source is not
//! offered ([`KeyringBackend::available`]), and every call says
//! [`KeyringError::Missing`].
//!
//! # What it does on the bus
//!
//! Every call makes a connection of its own to the session bus and lets go
//! of it afterwards, so that a keyring that appears, is replaced or is
//! opened while Mimir runs is found. It calls the service
//! `org.freedesktop.secrets` and nobody else, and only this:
//!
//! - `SearchItems` with Mimir's two attributes, and the properties
//!   `Attributes` and `Label` of what is found (never a value);
//! - `OpenSession` with the algorithm of [`crate::keyring_session`], then
//!   `GetSecret` of one item or `CreateItem` in the default collection
//!   (`ReadAlias("default")`), then `Close` of the session;
//! - `Delete` of an item;
//! - `Unlock` of the item or the collection it needs, and the keyring's own
//!   question (`Prompt`) if the keyring wants one: the keyring asks the
//!   user in a window of its own, Mimir never sees what is typed there;
//! - of the bus itself, whether the service's name has an owner or can be
//!   started (`NameHasOwner`, `ListActivatableNames`).
//!
//! # A list starts nothing
//!
//! What a page wants to know (is a keyring there, what does Mimir hold in
//! it) never starts the keyring's service: every call of a listing carries
//! the flag `NO_AUTO_START`, so a bus that could start the service on a
//! call does not (finding VK-M3). A keyring that is not running is "no
//! keyring answers" to a list. Only what the user asked for by hand or by
//! connecting with a profile that names the keyring (read, keep, forget,
//! and the names looked at before a login) may start it.
//!
//! Lists have a turn of their own, one at a time, apart from the turns of
//! logins: lists behind a keyring that hangs never take the place of a
//! login. A list is believed for a few seconds ([`SEEN_FOR`]); a second
//! one in that time, or while one is under way, gets the last one.
//!
//! # The session is encrypted, always
//!
//! A secret crosses the bus only inside an encrypted session
//! (`dh-ietf1024-sha256-aes128-cbc-pkcs7`). A keyring that speaks only
//! `plain` is refused ([`KeyringError::Refused`]): Mimir does not fall back
//! to sending a secret in clear. What the encryption is good for, and what
//! not, is said at [`crate::keyring_session`].
//!
//! # Whose entries
//!
//! An entry carries `application=<the mark of this instance>` and
//! `id=<name of the secret>`. What a search returns is not believed: the
//! attributes of every item are read, and only an item that carries exactly
//! this instance's mark and the name asked for is used. Another instance of
//! Mimir neither finds, lists, reads nor deletes it.
//!
//! # Mimir never hangs on it
//!
//! Every step has a bound ([`Patience`]): the connection and each call a
//! short one, the keyring's question to the user a longer one, after which
//! Mimir dismisses the question. The whole call runs on a thread of its
//! own with a clock of its own; the caller waits for it no longer than the
//! bounds add up to, and at most [`MOST_AT_ONCE`] such threads exist. A
//! bound that is over is [`KeyringError::Slow`].
//!
//! # Nothing secret is said
//!
//! No error carries what the keyring said: only its kind. Nothing is
//! written to a log here. A secret lives in [`Secret`] (wiped when dropped)
//! on both sides of the thread, and what crosses the bus is sealed.

use std::collections::HashMap;
use std::pin::Pin;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{mpsc, Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

// The trait of the streams of zbus, as zbus itself hands it on: the crate
// it comes from is no dependency of the core.
use zbus::export::futures_core::Stream;
use zbus::message::{Flags, Type as MessageType};
use zbus::{
    Connection, DynamicType, MatchRule, Message, MessageStream, OwnedObjectPath, OwnedVariant,
    Variant,
};

use crate::keyring::{plain_label, KeyringBackend, KeyringError, KeyringItem};
use crate::keyring_session::{Exchange, SessionKey, ALGORITHM};
use crate::secrets::Secret;

/// The name of the keyring on the session bus. Only it is called.
pub const SERVICE: &str = "org.freedesktop.secrets";
const SERVICE_PATH: &str = "/org/freedesktop/secrets";
const SERVICE_INTERFACE: &str = "org.freedesktop.Secret.Service";
const COLLECTION_INTERFACE: &str = "org.freedesktop.Secret.Collection";
const ITEM_INTERFACE: &str = "org.freedesktop.Secret.Item";
const SESSION_INTERFACE: &str = "org.freedesktop.Secret.Session";
const PROMPT_INTERFACE: &str = "org.freedesktop.Secret.Prompt";
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";
const BUS: &str = "org.freedesktop.DBus";
const BUS_PATH: &str = "/org/freedesktop/DBus";
/// The object path that stands for "none": no prompt, no collection.
const NO_OBJECT: &str = "/";
/// The collection new entries go to, by its alias.
const DEFAULT_ALIAS: &str = "default";
const LABEL_PROPERTY: &str = "org.freedesktop.Secret.Item.Label";
const ATTRIBUTES_PROPERTY: &str = "org.freedesktop.Secret.Item.Attributes";
/// The attribute with the mark of the instance, and the one with the name
/// of the secret.
pub const APPLICATION: &str = "application";
pub const ID: &str = "id";
/// What the keyring says when an item or collection is locked.
const IS_LOCKED: &str = "org.freedesktop.Secret.Error.IsLocked";

/// The most items of one search that are looked at: more than Mimir keeps.
const MOST_ITEMS: usize = crate::secrets::MAX_LISTED;
/// The most bytes of the body of a reply that Mimir reads: sixteen times
/// the largest secret it keeps, and room for the paths of [`MOST_ITEMS`]
/// items. A larger one is refused before anything of it is decoded
/// (finding VK-L3). zbus has taken the message off the socket by then (its
/// own bound is 128 MiB a message, which nothing here can lower); what
/// this saves is the second and third copy of it, as decoded values.
const MOST_REPLY: u32 = 1 << 20;
/// How many calls may be under way at once. One more is refused at once
/// ([`KeyringError::Slow`]): threads never pile up behind a keyring that
/// hangs.
pub const MOST_AT_ONCE: usize = 4;
/// How many lists (what Mimir holds, whether a keyring is there) may be
/// under way at once, apart from the calls of logins.
pub const LISTS_AT_ONCE: usize = 1;
/// How long a list, and an answer to "could a keyring answer", is believed.
const SEEN_FOR: Duration = Duration::from_secs(5);
/// How many single steps (a connection, a call) a whole call may take at
/// their longest before it is given up as a whole.
const STEPS: u32 = 8;
/// What the caller waits beyond the bounds of the thread, for its word.
const BACKSTOP: Duration = Duration::from_secs(2);

/// How long Mimir waits for the keyring.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Patience {
    /// For the connection to the bus, and for each call.
    pub call: Duration,
    /// For the user's answer to the keyring's own question to open. Zero:
    /// the keyring is never asked to put its question, and a locked
    /// keyring is said as locked at once.
    pub prompt: Duration,
}

impl Default for Patience {
    fn default() -> Self {
        Self {
            call: Duration::from_secs(5),
            prompt: Duration::from_secs(60),
        }
    }
}

impl Patience {
    /// The longest the work of a whole call takes: the time by which the
    /// client itself stops, with one call's time kept back for what it
    /// has to take back then (the keyring's question).
    fn work(self) -> Duration {
        self.call.saturating_mul(STEPS).saturating_add(self.prompt)
    }

    /// The longest a whole call takes, taking back included. The clock
    /// around the whole call fires only after this: the client's own
    /// deadline ([`Client::left`]) always comes first, so a question the
    /// keyring has put is dismissed and never left standing because the
    /// outer bound cut the wait for it short (finding VK-L1).
    fn whole(self) -> Duration {
        self.work().saturating_add(self.call.saturating_mul(2))
    }
}

/// The bus on which the keyring is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeyringBus {
    /// The session bus of this user.
    Session,
    /// A bus at this address, for tests.
    Address(String),
}

/// What every call needs to know.
#[derive(Debug, Clone)]
struct Place {
    bus: KeyringBus,
    /// The mark of the instance: the value of [`APPLICATION`].
    application: String,
    /// What an entry without a description of its own is called.
    title: String,
    patience: Patience,
}

/// The keyring of the session of this user.
pub struct SystemKeyring {
    place: Place,
    under_way: Arc<AtomicUsize>,
    /// The lists under way (what Mimir holds, whether a keyring is there):
    /// counted apart from the calls of logins, at most [`LISTS_AT_ONCE`].
    listing: Arc<AtomicUsize>,
    /// The last list of what Mimir holds, and when it was made.
    listed: Mutex<Option<(Instant, Vec<KeyringItem>)>>,
    /// When it was last asked whether a keyring could answer, and what
    /// came of it.
    seen: Mutex<Option<(Instant, bool)>>,
}

impl SystemKeyring {
    /// The keyring on the session bus, with the mark of the instance this
    /// process is.
    pub fn of_session() -> Self {
        let instance = crate::instance::current();
        Self::new(
            KeyringBus::Session,
            &instance.keyring_application(),
            &instance.window_title(),
        )
    }

    /// The keyring on the bus at this address, under this mark. For tests,
    /// which serve a keyring of their own on a bus of their own.
    pub fn at(address: &str, application: &str) -> Self {
        Self::new(
            KeyringBus::Address(address.to_owned()),
            application,
            application,
        )
    }

    fn new(bus: KeyringBus, application: &str, title: &str) -> Self {
        Self {
            place: Place {
                bus,
                application: application.to_owned(),
                title: title.to_owned(),
                patience: Patience::default(),
            },
            under_way: Arc::new(AtomicUsize::new(0)),
            listing: Arc::new(AtomicUsize::new(0)),
            listed: Mutex::new(None),
            seen: Mutex::new(None),
        }
    }

    /// The same with other bounds; tests wait less.
    pub fn with_patience(mut self, patience: Patience) -> Self {
        self.place.patience = patience;
        self
    }

    /// How many calls are under way right now; for tests of the bound.
    pub fn under_way(&self) -> usize {
        self.under_way.load(Ordering::SeqCst)
    }

    /// How many lists are under way right now; for tests of their bound.
    pub fn lists_under_way(&self) -> usize {
        self.listing.load(Ordering::SeqCst)
    }

    /// Forgets the last list: what Mimir holds has changed.
    fn forget_list(&self) {
        *self.listed.lock().unwrap_or_else(PoisonError::into_inner) = None;
    }

    /// Does `ask` on a thread of its own, with a clock of its own, and
    /// waits for its word no longer than the bounds add up to.
    ///
    /// A list takes a turn among the lists, anything else among the calls
    /// of logins: neither can use up the turns of the other.
    fn ask(&self, ask: Ask) -> Result<Answer, KeyringError> {
        let turn = if ask.is_list() {
            Turn::take(&self.listing, LISTS_AT_ONCE)
        } else {
            Turn::take(&self.under_way, MOST_AT_ONCE)
        };
        let turn = turn.ok_or(KeyringError::Slow)?;
        let (word, heard) = mpsc::sync_channel(1);
        let place = self.place.clone();
        let whole = place.patience.whole();
        std::thread::Builder::new()
            .name("keyring".to_owned())
            .spawn(move || {
                // Given back when the work is over, however it ends, and
                // before the caller hears of it.
                let turn = turn;
                let clock = tokio::runtime::Builder::new_current_thread()
                    .enable_time()
                    .build();
                let answer = match clock {
                    Ok(clock) => clock.block_on(async {
                        tokio::time::timeout(whole, answer(&place, ask))
                            .await
                            .unwrap_or(Err(KeyringError::Slow))
                    }),
                    Err(_) => Err(KeyringError::Missing),
                };
                drop(turn);
                // If nobody waits any more, the answer, and a secret in
                // it, is dropped here and wiped.
                let _ = word.send(answer);
            })
            .map_err(|_| KeyringError::Missing)?;
        heard
            .recv_timeout(whole.saturating_add(BACKSTOP))
            .unwrap_or(Err(KeyringError::Slow))
    }
}

/// One call under way, counted; given back when dropped.
struct Turn(Arc<AtomicUsize>);

impl Turn {
    fn take(under_way: &Arc<AtomicUsize>, most: usize) -> Option<Self> {
        let before = under_way.fetch_add(1, Ordering::SeqCst);
        // Made first, so that the count goes down again either way.
        let turn = Self(Arc::clone(under_way));
        (before < most).then_some(turn)
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

/// What the keyring is asked.
enum Ask {
    Get(String),
    Put {
        id: String,
        label: String,
        secret: Secret,
    },
    Delete(String),
    /// The names before a login of a profile that names the keyring: the
    /// user's own connect, which may start the keyring's service.
    Names,
    /// What Mimir holds, for a page: starts nothing.
    Entries,
    /// Whether a keyring could answer, for a page: starts nothing.
    Available,
}

impl Ask {
    /// What only a page wants to know. It starts no service and has a turn
    /// apart from the calls of logins.
    fn is_list(&self) -> bool {
        matches!(self, Self::Entries | Self::Available)
    }
}

/// What came of it.
enum Answer {
    Secret(Option<Secret>),
    Done,
    Deleted(bool),
    Entries(Vec<KeyringItem>),
    Available(bool),
}

impl KeyringBackend for SystemKeyring {
    fn get(&self, id: &str) -> Result<Option<Secret>, KeyringError> {
        match self.ask(Ask::Get(id.to_owned()))? {
            Answer::Secret(found) => Ok(found),
            _ => Err(KeyringError::Refused),
        }
    }

    fn put(&self, id: &str, secret: &Secret) -> Result<(), KeyringError> {
        let label = format!("{}: {id}", self.place.title);
        self.put_labelled(id, &label, secret)
    }

    fn put_labelled(&self, id: &str, label: &str, secret: &Secret) -> Result<(), KeyringError> {
        let ask = Ask::Put {
            id: id.to_owned(),
            label: plain_label(label),
            // A copy for the thread, wiped when it is done with it.
            secret: Secret::new(secret.expose().to_vec()),
        };
        let asked = self.ask(ask);
        self.forget_list();
        match asked? {
            Answer::Done => Ok(()),
            _ => Err(KeyringError::Refused),
        }
    }

    fn delete(&self, id: &str) -> Result<bool, KeyringError> {
        let asked = self.ask(Ask::Delete(id.to_owned()));
        self.forget_list();
        match asked? {
            Answer::Deleted(deleted) => Ok(deleted),
            _ => Err(KeyringError::Refused),
        }
    }

    /// The names of Mimir's secrets, asked before a login of a profile
    /// that names the keyring. It is part of the user's own connect: it
    /// takes a turn among the logins and may start the keyring's service.
    /// Nothing is opened and no value read.
    fn kept(&self) -> Result<Vec<String>, KeyringError> {
        match self.ask(Ask::Names)? {
            Answer::Entries(entries) => Ok(entries.into_iter().map(|item| item.id).collect()),
            _ => Err(KeyringError::Refused),
        }
    }

    /// What Mimir holds, for a page. It starts nothing: a keyring whose
    /// service is not running is [`KeyringError::Missing`] here. The last
    /// list is given again while it is no older than [`SEEN_FOR`], and
    /// while another list is still under way.
    fn entries(&self) -> Result<Vec<KeyringItem>, KeyringError> {
        let last = self
            .listed
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        if let Some((when, entries)) = &last {
            if when.elapsed() < SEEN_FOR {
                return Ok(entries.clone());
            }
        }
        if self.lists_under_way() >= LISTS_AT_ONCE {
            // One is under way already: no second one behind it.
            return last.map(|(_, entries)| entries).ok_or(KeyringError::Slow);
        }
        match self.ask(Ask::Entries) {
            Ok(Answer::Entries(entries)) => {
                let mut listed = self.listed.lock().unwrap_or_else(PoisonError::into_inner);
                *listed = Some((Instant::now(), entries.clone()));
                Ok(entries)
            }
            Ok(_) => Err(KeyringError::Refused),
            Err(failure) => {
                self.forget_list();
                Err(failure)
            }
        }
    }

    /// Whether the name of the keyring has an owner on the bus, or the bus
    /// could start one. Nothing is started and nothing opened by asking,
    /// and the answer is believed for a few seconds ([`SEEN_FOR`]).
    fn available(&self) -> bool {
        let seen = *self.seen.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((when, available)) = seen {
            if when.elapsed() < SEEN_FOR {
                return available;
            }
        }
        // Only what the bus said is believed and kept (finding VK-L4): the
        // bus's own yes or no, and "there is no bus". A question that got
        // no turn or no answer in time says nothing about the keyring;
        // then the last answer of the bus stands, however old, and without
        // one the keyring is not offered for now and asked again next time.
        let said = match self.ask(Ask::Available) {
            Ok(Answer::Available(available)) => Some(available),
            Err(KeyringError::Missing) => Some(false),
            _ => None,
        };
        match said {
            Some(available) => {
                let mut seen = self.seen.lock().unwrap_or_else(PoisonError::into_inner);
                *seen = Some((Instant::now(), available));
                available
            }
            None => seen.is_some_and(|(_, available)| available),
        }
    }
}

/// The whole of one call: a connection, the work, and the connection let
/// go of.
async fn answer(place: &Place, ask: Ask) -> Result<Answer, KeyringError> {
    let client = Client::connect(place, ask.is_list()).await?;
    let answer = match ask {
        Ask::Get(id) => client.get(&id).await.map(Answer::Secret),
        Ask::Put { id, label, secret } => client
            .put(&id, &label, &secret)
            .await
            .map(|()| Answer::Done),
        Ask::Delete(id) => client.delete(&id).await.map(Answer::Deleted),
        Ask::Names | Ask::Entries => client.entries().await.map(Answer::Entries),
        Ask::Available => client.available().await.map(Answer::Available),
    };
    let Client { connection, .. } = client;
    let _ = tokio::time::timeout(Duration::from_secs(1), connection.close()).await;
    answer
}

/// The kind of a failure, and nothing the keyring or the bus said.
fn kind_of(error: &zbus::Error) -> KeyringError {
    use zbus::fdo::Error as Bus;
    match error {
        zbus::Error::MethodError(name, _, _) if name.as_str() == IS_LOCKED => KeyringError::Locked,
        zbus::Error::MethodError(..) => KeyringError::Refused,
        zbus::Error::FDO(said) => match &**said {
            Bus::ServiceUnknown(_)
            | Bus::NameHasNoOwner(_)
            | Bus::NoServer(_)
            | Bus::Disconnected(_)
            | Bus::IOError(_)
            | Bus::SpawnServiceNotFound(_) => KeyringError::Missing,
            Bus::NoReply(_) | Bus::Timeout(_) | Bus::TimedOut(_) => KeyringError::Slow,
            _ => KeyringError::Refused,
        },
        zbus::Error::InputOutput(failed) if failed.kind() == std::io::ErrorKind::TimedOut => {
            KeyringError::Slow
        }
        zbus::Error::InputOutput(_) | zbus::Error::Address(_) | zbus::Error::Handshake(_) => {
            KeyringError::Missing
        }
        _ => KeyringError::Refused,
    }
}

/// One connection to the bus, for one call.
struct Client<'a> {
    connection: Connection,
    place: &'a Place,
    /// Every call of this connection tells the bus to start nothing for
    /// it: the call is one of a list.
    starts_nothing: bool,
    /// When the work of this call has to be over ([`Patience::work`]).
    until: Instant,
}

impl<'a> Client<'a> {
    async fn connect(place: &'a Place, starts_nothing: bool) -> Result<Self, KeyringError> {
        let builder = match &place.bus {
            KeyringBus::Session => zbus::connection::Builder::session(),
            KeyringBus::Address(address) => zbus::connection::Builder::address(address.as_str()),
        };
        let until = Instant::now() + place.patience.work();
        let building = builder.method_timeout(place.patience.call).build();
        let connection = match tokio::time::timeout(place.patience.call, building).await {
            Ok(Ok(connection)) => connection,
            // No bus, no socket, a bus that does not let this user in:
            // there is no keyring to reach.
            Ok(Err(_)) => return Err(KeyringError::Missing),
            Err(_) => return Err(KeyringError::Slow),
        };
        Ok(Self {
            connection,
            place,
            starts_nothing,
            until,
        })
    }

    /// How long the work of this call may still take.
    fn left(&self) -> Duration {
        self.until.saturating_duration_since(Instant::now())
    }

    /// One call to `destination`, with the bound of a call.
    ///
    /// A call of a list carries `NO_AUTO_START`: the bus starts no service
    /// to answer it, and says that nobody has the name instead.
    async fn call_to<B>(
        &self,
        destination: &str,
        path: &str,
        interface: &str,
        member: &str,
        body: &B,
    ) -> Result<Message, KeyringError>
    where
        B: serde::Serialize + DynamicType,
    {
        let calling = async {
            if self.starts_nothing {
                self.call_starting_nothing(destination, path, interface, member, body)
                    .await
            } else {
                self.connection
                    .call_method(Some(destination), path, Some(interface), member, body)
                    .await
                    .map_err(|error| kind_of(&error))
            }
        };
        match tokio::time::timeout(self.place.patience.call, calling).await {
            // What the owner of the name sends is data, of any size it
            // likes: more than Mimir could ever have asked for is refused.
            Ok(Ok(reply)) if reply.primary_header().body_len() > MOST_REPLY => {
                Err(KeyringError::Refused)
            }
            Ok(reply) => reply,
            Err(_) => Err(KeyringError::Slow),
        }
    }

    /// One call with the flag `NO_AUTO_START`, and its reply. zbus's own
    /// `call_method` has no way to set the flag, so the message is made
    /// here, sent, and its reply (the message that names its serial) taken
    /// from the stream of the connection, which is listened to before the
    /// call goes out. Whoever calls this bounds the wait.
    async fn call_starting_nothing<B>(
        &self,
        destination: &str,
        path: &str,
        interface: &str,
        member: &str,
        body: &B,
    ) -> Result<Message, KeyringError>
    where
        B: serde::Serialize + DynamicType,
    {
        let call = Message::method_call(path, member)
            .destination(destination)
            .interface(interface)
            .with_flags(Flags::NO_AUTO_START)
            .build(body)
            .map_err(|_| KeyringError::Refused)?;
        let serial = call.primary_header().serial_num();
        let mut replies = MessageStream::from(&self.connection);
        self.connection
            .send(&call)
            .await
            .map_err(|error| kind_of(&error))?;
        loop {
            let message = match next(&mut replies).await {
                Some(Ok(message)) => message,
                Some(Err(error)) => return Err(kind_of(&error)),
                // The connection is gone.
                None => return Err(KeyringError::Missing),
            };
            let header = message.header();
            if header.reply_serial() != Some(serial) {
                continue;
            }
            match header.message_type() {
                MessageType::MethodReturn => {
                    drop(header);
                    return Ok(message);
                }
                MessageType::Error => {
                    drop(header);
                    return Err(kind_of(&zbus::Error::from(message)));
                }
                _ => {}
            }
        }
    }

    /// One call to the keyring.
    async fn call<B>(
        &self,
        path: &str,
        interface: &str,
        member: &str,
        body: &B,
    ) -> Result<Message, KeyringError>
    where
        B: serde::Serialize + DynamicType,
    {
        self.call_to(SERVICE, path, interface, member, body).await
    }

    /// Whether the keyring's name has an owner, or the bus could start one.
    async fn available(&self) -> Result<bool, KeyringError> {
        let owned = self
            .call_to(BUS, BUS_PATH, BUS, "NameHasOwner", &SERVICE)
            .await?
            .body()
            .deserialize::<bool>()
            .map_err(|_| KeyringError::Refused)?;
        if owned {
            return Ok(true);
        }
        let startable = self
            .call_to(BUS, BUS_PATH, BUS, "ListActivatableNames", &())
            .await?
            .body()
            .deserialize::<Vec<String>>()
            .map_err(|_| KeyringError::Refused)?;
        Ok(startable.iter().any(|name| name == SERVICE))
    }

    /// The value of one property of an object of the keyring.
    async fn property(
        &self,
        path: &str,
        interface: &str,
        name: &str,
    ) -> Result<OwnedVariant, KeyringError> {
        self.call(path, PROPERTIES, "Get", &(interface, name))
            .await?
            .body()
            .deserialize::<OwnedVariant>()
            .map_err(|_| KeyringError::Refused)
    }

    /// The attributes of an item of a search, or `None` for an item that
    /// cannot be read: one that was deleted since the search found it, or
    /// that the keyring does not show. Such an item is skipped; it does
    /// not fail the whole read or list (finding VK-L2). A keyring that is
    /// gone or too slow is still said as that.
    async fn attributes_if_there(
        &self,
        item: &str,
    ) -> Result<Option<HashMap<String, String>>, KeyringError> {
        match self.attributes(item).await {
            Ok(attributes) => Ok(Some(attributes)),
            Err(gone @ (KeyringError::Slow | KeyringError::Missing)) => Err(gone),
            Err(_) => Ok(None),
        }
    }

    /// The attributes of an item. They can be read while it is locked.
    async fn attributes(&self, item: &str) -> Result<HashMap<String, String>, KeyringError> {
        let value = self.property(item, ITEM_INTERFACE, "Attributes").await?;
        HashMap::<String, String>::try_from(value).map_err(|_| KeyringError::Refused)
    }

    /// The items the keyring finds for these attributes, unlocked and
    /// locked alike.
    async fn search(
        &self,
        attributes: &HashMap<&str, &str>,
    ) -> Result<Vec<OwnedObjectPath>, KeyringError> {
        let (mut unlocked, locked) = self
            .call(SERVICE_PATH, SERVICE_INTERFACE, "SearchItems", attributes)
            .await?
            .body()
            .deserialize::<(Vec<OwnedObjectPath>, Vec<OwnedObjectPath>)>()
            .map_err(|_| KeyringError::Refused)?;
        unlocked.extend(locked);
        // Each item once, and then no more of them than Mimir looks at.
        unlocked.sort_by(|a, b| a.as_str().cmp(b.as_str()));
        unlocked.dedup();
        unlocked.truncate(MOST_ITEMS);
        Ok(unlocked)
    }

    /// The items that carry exactly this instance's mark and this name.
    /// What the search returns is not believed: the attributes of each are
    /// read and compared here.
    async fn items_of(&self, id: &str) -> Result<Vec<OwnedObjectPath>, KeyringError> {
        let application = self.place.application.as_str();
        let wanted = HashMap::from([(APPLICATION, application), (ID, id)]);
        let mut items = Vec::new();
        for item in self.search(&wanted).await? {
            // Many items behind a sluggish keyring: given up as too slow
            // here, in time, and not by the clock around the whole call.
            if self.left().is_zero() {
                return Err(KeyringError::Slow);
            }
            let Some(attributes) = self.attributes_if_there(item.as_str()).await? else {
                continue;
            };
            let ours = attributes.get(APPLICATION).map(String::as_str) == Some(application)
                && attributes.get(ID).map(String::as_str) == Some(id);
            if ours {
                items.push(item);
            }
        }
        Ok(items)
    }

    /// Mimir's entries under this instance's mark, with their
    /// descriptions. Nothing is opened and no value is read.
    async fn entries(&self) -> Result<Vec<KeyringItem>, KeyringError> {
        let application = self.place.application.as_str();
        let wanted = HashMap::from([(APPLICATION, application)]);
        let mut entries = Vec::new();
        for item in self.search(&wanted).await? {
            if self.left().is_zero() {
                return Err(KeyringError::Slow);
            }
            let Some(attributes) = self.attributes_if_there(item.as_str()).await? else {
                continue;
            };
            if attributes.get(APPLICATION).map(String::as_str) != Some(application) {
                continue;
            }
            let Some(id) = attributes.get(ID) else {
                continue;
            };
            // An entry without a readable description is listed without.
            let label = match self.property(item.as_str(), ITEM_INTERFACE, "Label").await {
                Ok(value) => String::try_from(value).unwrap_or_default(),
                Err(KeyringError::Slow) => return Err(KeyringError::Slow),
                Err(_) => String::new(),
            };
            entries.push(KeyringItem {
                id: id.clone(),
                label,
            });
        }
        Ok(entries)
    }

    /// Asks the keyring to unlock these objects. If it wants to ask the
    /// user, its question is put and waited for ([`Client::prompt`]).
    /// Whether they are open afterwards is seen by what is done next.
    async fn unlock(&self, objects: Vec<OwnedObjectPath>) -> Result<(), KeyringError> {
        let (_unlocked, prompt) = self
            .call(SERVICE_PATH, SERVICE_INTERFACE, "Unlock", &objects)
            .await?
            .body()
            .deserialize::<(Vec<OwnedObjectPath>, OwnedObjectPath)>()
            .map_err(|_| KeyringError::Refused)?;
        self.prompt(&prompt).await
    }

    /// Has the keyring put its question to the user, and waits for the
    /// answer no longer than [`Patience::prompt`]; then the question is
    /// dismissed. A question the user dismisses leaves the keyring locked.
    /// With a patience of zero no question is put at all.
    async fn prompt(&self, prompt: &OwnedObjectPath) -> Result<(), KeyringError> {
        if prompt.as_str() == NO_OBJECT {
            return Ok(());
        }
        let patience = self.place.patience;
        if patience.prompt.is_zero() {
            return Err(KeyringError::Locked);
        }
        // The question is put only if there is time left to wait for it,
        // and it is waited for no longer than the work of this call may
        // still take: taking it back always fits before the clock around
        // the whole call fires.
        let wait = patience.prompt.min(self.left());
        if wait.is_zero() {
            return Err(KeyringError::Slow);
        }
        // Listening before the question is put: its end is not missed.
        let rule = MatchRule::builder()
            .msg_type(MessageType::Signal)
            .sender(SERVICE)
            .interface(PROMPT_INTERFACE)
            .member("Completed")
            .path(prompt.as_str())
            .build()
            .map_err(|_| KeyringError::Refused)?;
        let listening = MessageStream::for_match_rule(rule, &self.connection, None);
        let mut ended = match tokio::time::timeout(patience.call, listening).await {
            Ok(Ok(stream)) => stream,
            Ok(Err(error)) => return Err(kind_of(&error)),
            Err(_) => return Err(KeyringError::Slow),
        };
        // No window of Mimir's is named: the keyring shows its own.
        self.call(prompt.as_str(), PROMPT_INTERFACE, "Prompt", &"")
            .await?;
        match tokio::time::timeout(wait, next(&mut ended)).await {
            Ok(Some(Ok(message))) => {
                let body = message.body();
                // What does not read as an answer is none.
                match body.deserialize::<(bool, OwnedVariant)>() {
                    Ok((false, _)) => Ok(()),
                    _ => Err(KeyringError::Locked),
                }
            }
            Ok(Some(Err(_))) => Err(KeyringError::Refused),
            // The connection is gone.
            Ok(None) => Err(KeyringError::Missing),
            Err(_) => {
                let _ = self
                    .call(prompt.as_str(), PROMPT_INTERFACE, "Dismiss", &())
                    .await;
                Err(KeyringError::Slow)
            }
        }
    }

    /// An encrypted session with the keyring: its object, and the key both
    /// sides have. A keyring that does not speak the algorithm refuses
    /// here, and no secret is sent to it.
    async fn session(&self) -> Result<(OwnedObjectPath, SessionKey), KeyringError> {
        let exchange = Exchange::new().ok_or(KeyringError::Refused)?;
        let mine = Variant::from(exchange.public().to_vec());
        let (theirs, session) = self
            .call(
                SERVICE_PATH,
                SERVICE_INTERFACE,
                "OpenSession",
                &(ALGORITHM, mine),
            )
            .await?
            .body()
            .deserialize::<(OwnedVariant, OwnedObjectPath)>()
            .map_err(|_| KeyringError::Refused)?;
        let theirs = Vec::<u8>::try_from(theirs).map_err(|_| KeyringError::Refused)?;
        let key = exchange.key_with(&theirs).ok_or(KeyringError::Refused)?;
        Ok((session, key))
    }

    /// Lets go of a session. What comes of it changes nothing.
    async fn close(&self, session: &OwnedObjectPath) {
        let _ = self
            .call(session.as_str(), SESSION_INTERFACE, "Close", &())
            .await;
    }

    async fn get(&self, id: &str) -> Result<Option<Secret>, KeyringError> {
        let mut items = self.items_of(id).await?;
        let Some(item) = items.pop() else {
            return Ok(None);
        };
        // Two entries under one name: which one is meant is not guessed.
        // Forgetting the secret removes both.
        if !items.is_empty() {
            return Err(KeyringError::Refused);
        }
        self.unlock(vec![item.clone()]).await?;
        let (session, key) = self.session().await?;
        let read = self
            .call(item.as_str(), ITEM_INTERFACE, "GetSecret", &session)
            .await;
        self.close(&session).await;
        let (_session, iv, sealed, _kind) = read?
            .body()
            .deserialize::<(OwnedObjectPath, Vec<u8>, Vec<u8>, String)>()
            .map_err(|_| KeyringError::Refused)?;
        key.open(&iv, &sealed)
            .map(Some)
            .ok_or(KeyringError::Refused)
    }

    async fn put(&self, id: &str, label: &str, secret: &Secret) -> Result<(), KeyringError> {
        let collection = self
            .call(SERVICE_PATH, SERVICE_INTERFACE, "ReadAlias", &DEFAULT_ALIAS)
            .await?
            .body()
            .deserialize::<OwnedObjectPath>()
            .map_err(|_| KeyringError::Refused)?;
        // A keyring without a default collection has no place for it, and
        // Mimir makes none: that asks the user for a password of its own.
        if collection.as_str() == NO_OBJECT {
            return Err(KeyringError::Refused);
        }
        self.unlock(vec![collection.clone()]).await?;
        let (session, key) = self.session().await?;
        let Some((iv, sealed)) = key.seal(secret) else {
            self.close(&session).await;
            return Err(KeyringError::Refused);
        };
        let kind = if std::str::from_utf8(secret.expose()).is_ok() {
            "text/plain; charset=utf8"
        } else {
            "application/octet-stream"
        };
        let attributes = HashMap::from([(APPLICATION, self.place.application.as_str()), (ID, id)]);
        let properties: HashMap<&str, Variant<'_>> = HashMap::from([
            (LABEL_PROPERTY, Variant::from(label)),
            (ATTRIBUTES_PROPERTY, Variant::from(attributes)),
        ]);
        // In the place of an entry with the same attributes, if there is
        // one: the last argument.
        let body = (properties, (session.clone(), iv, sealed, kind), true);
        let made = self
            .call(
                collection.as_str(),
                COLLECTION_INTERFACE,
                "CreateItem",
                &body,
            )
            .await;
        self.close(&session).await;
        let (_item, prompt) = made?
            .body()
            .deserialize::<(OwnedObjectPath, OwnedObjectPath)>()
            .map_err(|_| KeyringError::Refused)?;
        self.prompt(&prompt).await
    }

    async fn delete(&self, id: &str) -> Result<bool, KeyringError> {
        let items = self.items_of(id).await?;
        let deleted = !items.is_empty();
        for item in items {
            let prompt = self
                .call(item.as_str(), ITEM_INTERFACE, "Delete", &())
                .await?
                .body()
                .deserialize::<OwnedObjectPath>()
                .map_err(|_| KeyringError::Refused)?;
            self.prompt(&prompt).await?;
        }
        Ok(deleted)
    }
}

async fn next(stream: &mut MessageStream) -> Option<zbus::Result<Message>> {
    std::future::poll_fn(|context| Pin::new(&mut *stream).poll_next(context)).await
}
