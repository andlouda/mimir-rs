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

use mimir_proto::{KeyringOwner, KeyringStanding};

use super::{owner, Answer, Ask, KeyringBus, Place, Standing};
use crate::keyring::{Asking, KeyringError, KeyringGuard, KeyringItem};
use crate::keyring_session::{Exchange, SessionKey, ALGORITHM};
use crate::secrets::Secret;

/// The name of the keyring on the session bus. Whoever owns it when a call
/// begins is asked, by its own name on the bus, and nobody else until the
/// call is over ([`Client::find_owner`]).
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
/// What it says when an item or collection does not exist.
const NO_SUCH_OBJECT: &str = "org.freedesktop.Secret.Error.NoSuchObject";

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
pub(super) async fn answer(
    place: &Place,
    guard: Option<&dyn KeyringGuard>,
    asking: &Asking,
    ask: Ask,
) -> Result<Answer, KeyringError> {
    let mut client = Client::connect(place, guard, ask.is_list()).await?;
    let answer = client.answer(asking, ask).await;
    let Client { connection, .. } = client;
    let _ = tokio::time::timeout(Duration::from_secs(1), connection.close()).await;
    answer
}

/// Why a call to an object came to nothing.
#[derive(Debug, Clone, Copy)]
struct Failed {
    kind: KeyringError,
    /// The object it was made to is not there: the one failure that says
    /// something about the object and not about the keyring.
    gone: bool,
}

impl Failed {
    fn of(error: &zbus::Error) -> Self {
        Self {
            kind: kind_of(error),
            gone: is_gone(error),
        }
    }
}

impl From<KeyringError> for Failed {
    fn from(kind: KeyringError) -> Self {
        Self { kind, gone: false }
    }
}

impl From<Failed> for KeyringError {
    fn from(failed: Failed) -> Self {
        failed.kind
    }
}

/// Whether an error says that the object of the call does not exist: in the
/// words of D-Bus, or in those of the Secret Service API.
fn is_gone(error: &zbus::Error) -> bool {
    use zbus::DBusError;
    match error {
        zbus::Error::MethodError(name, _, _) => is_gone_name(name.as_str()),
        zbus::Error::FDO(said) => is_gone_name(said.name().as_str()),
        _ => false,
    }
}

/// Whether an error reply of this name says that.
pub(super) fn is_gone_name(name: &str) -> bool {
    matches!(
        name,
        "org.freedesktop.DBus.Error.UnknownObject"
            | "org.freedesktop.DBus.Error.UnknownMethod"
            | NO_SUCH_OBJECT
    )
}

/// The kind of a failure, and nothing the keyring or the bus said.
///
/// An error reply is judged by its name, in whichever of its two shapes
/// zbus hands it over: which names it knows itself (`Error::FDO`) and which
/// it leaves as they came (`Error::MethodError`) has changed between its
/// versions.
fn kind_of(error: &zbus::Error) -> KeyringError {
    use zbus::DBusError;
    match error {
        zbus::Error::MethodError(name, _, _) => kind_of_name(name.as_str()),
        zbus::Error::FDO(said) => kind_of_name(said.name().as_str()),
        zbus::Error::InputOutput(failed) if failed.kind() == std::io::ErrorKind::TimedOut => {
            KeyringError::Slow
        }
        zbus::Error::InputOutput(_) | zbus::Error::Address(_) | zbus::Error::Handshake(_) => {
            KeyringError::Missing
        }
        _ => KeyringError::Refused,
    }
}

/// The kind of an error reply of this name.
///
/// `NoReply` is what the bus says when the one that was asked left before
/// it answered: the keyring is gone, not slow. (Mimir's own waits are over
/// long before the bus gives up on a call.) A service the bus could not
/// start is a keyring that is not there.
pub(super) fn kind_of_name(name: &str) -> KeyringError {
    if name == IS_LOCKED {
        return KeyringError::Locked;
    }
    let Some(word) = name.strip_prefix("org.freedesktop.DBus.Error.") else {
        return KeyringError::Refused;
    };
    match word {
        "ServiceUnknown" | "NameHasNoOwner" | "NoReply" | "NoServer" | "Disconnected"
        | "IOError" => KeyringError::Missing,
        "Timeout" | "TimedOut" => KeyringError::Slow,
        word if word.starts_with("Spawn.") => KeyringError::Missing,
        _ => KeyringError::Refused,
    }
}

/// One connection to the bus, for one call.
struct Client<'a> {
    connection: Connection,
    place: &'a Place,
    /// What the core knows of its panes; none in tests of the client alone.
    guard: Option<&'a dyn KeyringGuard>,
    /// The call is one of a list: a service that does not run is not
    /// started for it.
    starts_nothing: bool,
    /// The unique name of the connection that owns the name of the keyring,
    /// once it was found and is one Mimir uses. Everything that is asked of
    /// the keyring goes to it.
    keyring: Option<String>,
    /// When the work of this call has to be over ([`Patience::work`]).
    until: Instant,
}

impl<'a> Client<'a> {
    async fn connect(
        place: &'a Place,
        guard: Option<&'a dyn KeyringGuard>,
        starts_nothing: bool,
    ) -> Result<Self, KeyringError> {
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
            guard,
            starts_nothing,
            keyring: None,
            until,
        })
    }

    /// The work of one call. Before anything is asked of the keyring it is
    /// settled who that is, and an owner Mimir does not use is asked
    /// nothing and gets nothing (finding KR-M1).
    async fn answer(&mut self, asking: &Asking, ask: Ask) -> Result<Answer, KeyringError> {
        if matches!(ask, Ask::Standing) {
            return self.standing().await.map(Answer::Standing);
        }
        let (name, owner) = self.find_owner().await?;
        asking.answers(&owner.program);
        if !self.uses(&owner) {
            return Err(KeyringError::Refused);
        }
        self.keyring = Some(name);
        match ask {
            Ask::Get(id) => self.get(&id).await.map(Answer::Secret),
            Ask::Put { id, label, secret } => {
                self.put(&id, &label, &secret).await.map(|()| Answer::Done)
            }
            Ask::Delete(id) => self.delete(&id).await.map(Answer::Deleted),
            Ask::Names | Ask::Entries => self.entries().await.map(Answer::Entries),
            Ask::Standing => Err(KeyringError::Refused),
        }
    }

    /// How long the work of this call may still take.
    fn left(&self) -> Duration {
        self.until.saturating_duration_since(Instant::now())
    }

    /// One call to `destination`, with the bound of a call. `destination`
    /// is the bus or the unique name of a connection, never a name that
    /// could change its owner on the way.
    async fn call_to<B>(
        &self,
        destination: &str,
        path: &str,
        interface: &str,
        member: &str,
        body: &B,
    ) -> Result<Message, Failed>
    where
        B: serde::Serialize + DynamicType,
    {
        let calling = self.call_and_hear(destination, path, interface, member, body);
        match tokio::time::timeout(self.place.patience.call, calling).await {
            // What the owner of the name sends is data, of any size it
            // likes: more than Mimir could ever have asked for is refused.
            Ok(Ok(reply)) if reply.primary_header().body_len() > MOST_REPLY => {
                Err(KeyringError::Refused.into())
            }
            Ok(reply) => reply,
            Err(_) => Err(KeyringError::Slow.into()),
        }
    }

    /// One call and its reply, by hand, for two things zbus's own
    /// `call_method` does not do:
    ///
    /// - The call carries the flag `NO_AUTO_START`: no call starts a
    ///   service by the way. Where one may be started, that is asked for in
    ///   so many words ([`Client::find_owner`]).
    /// - Only the one that was asked can answer. A message that names the
    ///   serial of the call and comes from anybody else is no reply; the
    ///   bus writes the sender on every message, so it cannot be made up.
    ///   (The bus itself answers with an error where a call cannot be
    ///   delivered.)
    ///
    /// The stream of the connection is listened to before the call goes
    /// out. Whoever calls this bounds the wait.
    async fn call_and_hear<B>(
        &self,
        destination: &str,
        path: &str,
        interface: &str,
        member: &str,
        body: &B,
    ) -> Result<Message, Failed>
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
            .map_err(|error| Failed::of(&error))?;
        loop {
            let message = match next(&mut replies).await {
                Some(Ok(message)) => message,
                Some(Err(error)) => return Err(Failed::of(&error)),
                // The connection is gone.
                None => return Err(KeyringError::Missing.into()),
            };
            let header = message.header();
            if header.reply_serial() != Some(serial) {
                continue;
            }
            let sender = header.sender().map(|sender| sender.as_str());
            let asked = sender == Some(destination);
            let bus = sender == Some(BUS);
            let kind = header.message_type();
            drop(header);
            match kind {
                MessageType::MethodReturn if asked => return Ok(message),
                MessageType::Error if asked || bus => {
                    return Err(Failed::of(&zbus::Error::from(message)));
                }
                _ => {}
            }
        }
    }

    /// One call to the bus itself.
    async fn ask_bus<B>(&self, member: &str, body: &B) -> Result<Message, Failed>
    where
        B: serde::Serialize + DynamicType,
    {
        self.call_to(BUS, BUS_PATH, BUS, member, body).await
    }

    /// One call to the keyring of this call.
    async fn call<B>(
        &self,
        path: &str,
        interface: &str,
        member: &str,
        body: &B,
    ) -> Result<Message, Failed>
    where
        B: serde::Serialize + DynamicType,
    {
        let keyring = self.keyring.as_deref().ok_or(KeyringError::Missing)?;
        self.call_to(keyring, path, interface, member, body).await
    }

    /// The unique name of the connection that owns the name of the keyring
    /// now; [`KeyringError::Missing`] if nobody does.
    async fn owner_name(&self) -> Result<String, KeyringError> {
        self.ask_bus("GetNameOwner", &SERVICE)
            .await?
            .body()
            .deserialize::<String>()
            .map_err(|_| KeyringError::Refused)
    }

    /// Who the keyring is, settled once for the whole of a call: the unique
    /// name of its connection and what runs there. The bus can give the
    /// name of the keyring to somebody else at any moment; a unique name it
    /// never gives twice. A service that does not run is started only for
    /// something the user did ([`Ask::is_list`]).
    async fn find_owner(&self) -> Result<(String, KeyringOwner), KeyringError> {
        let name = match self.owner_name().await {
            Err(KeyringError::Missing) if !self.starts_nothing => {
                self.ask_bus("StartServiceByName", &(SERVICE, 0u32))
                    .await?;
                self.owner_name().await?
            }
            found => found?,
        };
        let process = match self
            .ask_bus("GetConnectionUnixProcessID", &name.as_str())
            .await
        {
            Ok(reply) => reply.body().deserialize::<u32>().ok(),
            // The bus cannot say it: then nobody knows who this is.
            Err(failed) if failed.kind == KeyringError::Refused => None,
            Err(failed) => return Err(failed.into()),
        };
        let roots = match self.guard {
            Some(guard) => {
                tokio::time::timeout(self.place.patience.call, guard.session_roots())
                    .await
                    .ok()
                    .and_then(Result::ok)
                    .flatten()
            }
            None => Some(Vec::new()),
        };
        Ok((name, owner::judge(process, roots.as_deref())))
    }

    /// Whether Mimir uses the keyring of this owner; the core is told of
    /// one it does not.
    fn uses(&self, owner: &KeyringOwner) -> bool {
        let used = owner.standing == KeyringStanding::Outside;
        if let (false, Some(guard)) = (used, self.guard) {
            guard.refused(owner);
        }
        used
    }

    /// Whether a keyring Mimir uses answers or could be started by the bus,
    /// and who answers now.
    async fn standing(&self) -> Result<Standing, KeyringError> {
        match self.find_owner().await {
            Ok((_, owner)) => Ok(Standing {
                available: self.uses(&owner),
                owner: Some(owner),
            }),
            Err(KeyringError::Missing) => {
                let startable = self
                    .ask_bus("ListActivatableNames", &())
                    .await?
                    .body()
                    .deserialize::<Vec<String>>()
                    .map_err(|_| KeyringError::Refused)?;
                Ok(Standing {
                    available: startable.iter().any(|name| name == SERVICE),
                    owner: None,
                })
            }
            Err(failure) => Err(failure),
        }
    }

    /// The value of one property of an object of the keyring.
    async fn property(
        &self,
        path: &str,
        interface: &str,
        name: &str,
    ) -> Result<OwnedVariant, Failed> {
        self.call(path, PROPERTIES, "Get", &(interface, name))
            .await?
            .body()
            .deserialize::<OwnedVariant>()
            .map_err(|_| KeyringError::Refused.into())
    }

    /// The attributes of an item of a search, or `None` for an item that is
    /// not there any more: deleted since the search found it. Such an item
    /// is skipped and does not fail the whole read or list (finding VK-L2).
    ///
    /// Any other failure fails the call (finding KR-M2): an item the
    /// keyring does not let Mimir read is still there, and "nothing there"
    /// would tell the user that a secret is forgotten that is not.
    async fn attributes_if_there(
        &self,
        item: &str,
    ) -> Result<Option<HashMap<String, String>>, KeyringError> {
        match self.attributes(item).await {
            Ok(attributes) => Ok(Some(attributes)),
            Err(failed) if failed.gone => Ok(None),
            Err(failed) => Err(failed.into()),
        }
    }

    /// The attributes of an item. They can be read while it is locked.
    async fn attributes(&self, item: &str) -> Result<HashMap<String, String>, Failed> {
        let value = self.property(item, ITEM_INTERFACE, "Attributes").await?;
        HashMap::<String, String>::try_from(value).map_err(|_| KeyringError::Refused.into())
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
                Err(failed) if failed.kind == KeyringError::Slow => return Err(failed.into()),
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
        let keyring = self.keyring.as_deref().ok_or(KeyringError::Missing)?;
        // Listening before the question is put: its end is not missed. By
        // the unique name of the keyring: the sender of a rule with a name
        // that can change hands is not compared by zbus, and any program of
        // the user could say that the question was answered.
        let rule = MatchRule::builder()
            .msg_type(MessageType::Signal)
            .sender(keyring)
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

    /// Deletes the entries of this name; `false` only if there is none. A
    /// locked keyring is asked to open first, as for reading and keeping: it
    /// refuses to delete from what is locked, and the user who wants a
    /// secret forgotten would be left with it (finding KR-M2).
    async fn delete(&self, id: &str) -> Result<bool, KeyringError> {
        let items = self.items_of(id).await?;
        if items.is_empty() {
            return Ok(false);
        }
        self.unlock(items.clone()).await?;
        for item in items {
            let asked = self
                .call(item.as_str(), ITEM_INTERFACE, "Delete", &())
                .await;
            let reply = match asked {
                Ok(reply) => reply,
                // Somebody else deleted it in between: it is gone.
                Err(failed) if failed.gone => continue,
                Err(failed) => return Err(failed.into()),
            };
            let prompt = reply
                .body()
                .deserialize::<OwnedObjectPath>()
                .map_err(|_| KeyringError::Refused)?;
            self.prompt(&prompt).await?;
        }
        Ok(true)
    }
}

async fn next(stream: &mut MessageStream) -> Option<zbus::Result<Message>> {
    std::future::poll_fn(|context| Pin::new(&mut *stream).poll_next(context)).await
}
