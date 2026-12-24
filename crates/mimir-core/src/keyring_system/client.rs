//! One connection to the session bus for one call of the keyring, and
//! what is said on it (`super`, [`crate::keyring_system`], says what and
//! why; the bounds, the turns and the thread are there).
//!
//! Everything here runs inside the clock of [`super::SystemKeyring::ask`]
//! and stops by the deadline of the call (`Client::left`).

use std::collections::HashMap;
use std::pin::Pin;
use std::time::{Duration, Instant};

// The trait of the streams of zbus, as zbus itself hands it on: the crate
// it comes from is no dependency of the core.
use zbus::export::futures_core::Stream;
use zbus::message::{Flags, Type as MessageType};
use zbus::{
    Connection, DynamicType, MatchRule, Message, MessageStream, OwnedObjectPath, OwnedVariant,
    Variant,
};

use super::{Answer, Ask, KeyringBus, Place};
use crate::keyring::{KeyringError, KeyringItem};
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

/// The whole of one call: a connection, the work, and the connection let
/// go of.
pub(super) async fn answer(place: &Place, ask: Ask) -> Result<Answer, KeyringError> {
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
