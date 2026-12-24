//! A private session bus and a stand-in for the Secret Service on it, for
//! the tests of Mimir's keyring client (`tests/keyring_system.rs`).
//!
//! # Never the user's bus, never the user's keyring
//!
//! - The bus is a `dbus-daemon` this test starts, with a configuration of
//!   its own in a temporary directory. **Not `--session`**: the session
//!   configuration of the system names the directories of services the bus
//!   may start, and `org.freedesktop.secrets` is one of them on a desktop
//!   with gnome-keyring. A call to that name on such a bus would start the
//!   real keyring daemon, on the real keyring files of the user. The
//!   configuration here names no such directory: this bus starts nothing.
//! - The stand-in keeps what it is given in memory and nowhere else.
//! - Nothing here reads `DBUS_SESSION_BUS_ADDRESS`: the address of the
//!   private bus is handed to whoever needs it.
//!
//! The stand-in answers the calls by hand, message by message, and speaks
//! the encrypted session with the same public functions the client uses
//! (`mimir_core::keyring_session`); that those are right by themselves is
//! what `src/keyring_session_tests.rs` checks against known numbers.

#![allow(dead_code)]

use std::collections::HashMap;
use std::path::Path;
use std::pin::Pin;
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use mimir_core::keyring_session::{Exchange, SessionKey};
use mimir_core::secrets::Secret;
use tokio::io::AsyncBufReadExt;
use tokio::time::timeout;
use zbus::export::futures_core::Stream;
use zbus::message::Type as MessageType;
use zbus::{Connection, Message, MessageStream, OwnedObjectPath, OwnedVariant, Variant};

pub const DBUS_DAEMON: &str = "/usr/bin/dbus-daemon";
pub const SERVICE: &str = "org.freedesktop.secrets";
pub const COLLECTION: &str = "/org/freedesktop/secrets/collection/test";
pub const PROMPT: &str = "/org/freedesktop/secrets/prompt/p1";
const NONE: &str = "/";
const SERVICE_INTERFACE: &str = "org.freedesktop.Secret.Service";
const COLLECTION_INTERFACE: &str = "org.freedesktop.Secret.Collection";
const ITEM_INTERFACE: &str = "org.freedesktop.Secret.Item";
const SESSION_INTERFACE: &str = "org.freedesktop.Secret.Session";
const PROMPT_INTERFACE: &str = "org.freedesktop.Secret.Prompt";
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";
const IS_LOCKED: &str = "org.freedesktop.Secret.Error.IsLocked";
const NOT_SUPPORTED: &str = "org.freedesktop.DBus.Error.NotSupported";
const ACCESS_DENIED: &str = "org.freedesktop.DBus.Error.AccessDenied";
const UNKNOWN: &str = "org.freedesktop.DBus.Error.UnknownMethod";
const DH: &str = "dh-ietf1024-sha256-aes128-cbc-pkcs7";
/// The longest wait for the daemon to say its address.
const PATIENCE: Duration = Duration::from_secs(20);

/// A private bus, ended with the test.
pub struct Bus {
    _daemon: tokio::process::Child,
    pub address: String,
    _place: tempfile::TempDir,
}

/// Starts a private bus that can start no service; `None`, said aloud,
/// where `dbus-daemon` is missing: the test that asked then checks nothing
/// and passes, which its output says.
pub async fn private_bus() -> Option<Bus> {
    bus_with(None).await
}

/// A private bus that can start exactly one "service" under the name of
/// the keyring: this program of the test, never a keyring. It is how a
/// test sees whether a call would have started the keyring's service on a
/// desktop where the bus can start it.
pub async fn private_bus_that_can_start(program: &Path) -> Option<Bus> {
    bus_with(Some(program)).await
}

async fn bus_with(startable: Option<&Path>) -> Option<Bus> {
    if !Path::new(DBUS_DAEMON).exists() {
        skipped();
        return None;
    }
    let place = tempfile::tempdir().unwrap();
    let configuration = place.path().join("bus.conf");
    // The only directory of services this bus knows is one of the test,
    // with at most the one file written here. No
    // <standard_session_servicedirs/>, no <include>: nothing of the system
    // can be started.
    let services = place.path().join("services");
    std::fs::create_dir(&services).unwrap();
    if let Some(program) = startable {
        std::fs::write(
            services.join("org.freedesktop.secrets.service"),
            format!(
                "[D-BUS Service]\nName={SERVICE}\nExec={}\n",
                program.display()
            ),
        )
        .unwrap();
    }
    std::fs::write(
        &configuration,
        format!(
            "<!DOCTYPE busconfig PUBLIC \"-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN\"\n \
             \"http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd\">\n\
             <busconfig>\n\
             <type>session</type>\n\
             <listen>unix:dir={}</listen>\n\
             <auth>EXTERNAL</auth>\n\
             <servicedir>{}</servicedir>\n\
             <policy context=\"default\">\n\
             <allow send_destination=\"*\" eavesdrop=\"true\"/>\n\
             <allow eavesdrop=\"true\"/>\n\
             <allow own=\"*\"/>\n\
             </policy>\n\
             </busconfig>\n",
            place.path().display(),
            services.display()
        ),
    )
    .unwrap();
    let mut daemon = tokio::process::Command::new(DBUS_DAEMON)
        .arg(format!("--config-file={}", configuration.display()))
        .arg("--nofork")
        .arg("--print-address=1")
        // Nothing of the environment of the test: no address of another
        // bus, no home.
        .env_clear()
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .expect("dbus-daemon starts");
    let stdout = daemon.stdout.take().unwrap();
    let mut lines = tokio::io::BufReader::new(stdout).lines();
    let address = timeout(PATIENCE, lines.next_line())
        .await
        .expect("dbus-daemon says its address in time")
        .unwrap()
        .expect("dbus-daemon says its address");
    Some(Bus {
        _daemon: daemon,
        address: address.trim().to_owned(),
        _place: place,
    })
}

/// Says that a test checked nothing because `dbus-daemon` is missing, where
/// it can be seen (finding VK-L8): a test that passes prints nothing a
/// check shows, so the skip is also written into the file the check names
/// (`MIMIR_SKIPS`, read by `ci/check.sh` for its summary). Where the check
/// says that the bus must be there (`MIMIR_REQUIRE_DBUS=1`, which
/// `ci/check.sh` sets on a machine that has `dbus-daemon`), a skip is a
/// failure.
fn skipped() {
    let said = "SKIPPED: dbus-daemon is not installed; nothing of the keyring client was tested";
    assert!(
        std::env::var_os("MIMIR_REQUIRE_DBUS").is_none_or(|must| must != "1"),
        "{said} (MIMIR_REQUIRE_DBUS=1)"
    );
    eprintln!("{said}");
    println!("{said}");
    if let Some(file) = std::env::var_os("MIMIR_SKIPS") {
        use std::io::Write;
        let noted = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(file)
            .and_then(|mut file| writeln!(file, "{said}"));
        assert!(noted.is_ok(), "the skip could not be written down");
    }
}

/// What the stand-in does when it is asked to put its question.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Asked {
    /// The user opens the keyring.
    Opens,
    /// The user dismisses the question.
    Dismisses,
    /// Nobody answers.
    Silent,
}

/// One entry of the stand-in.
#[derive(Debug, Clone)]
pub struct Item {
    pub path: String,
    pub label: String,
    pub attributes: HashMap<String, String>,
    pub secret: Vec<u8>,
}

/// What the stand-in holds and how it behaves; a test changes it through
/// [`Service::state`].
#[derive(Default)]
pub struct State {
    pub items: Vec<Item>,
    next: u32,
    sessions: HashMap<String, SessionKey>,
    /// The collection and everything in it is locked.
    pub locked: bool,
    /// What happens when its question is put; `None`: it unlocks without
    /// one.
    pub asked: Option<Asked>,
    /// It speaks only the session `plain`.
    pub plain_only: bool,
    /// It has no default collection.
    pub no_collection: bool,
    /// A search returns every item, whatever was searched for.
    pub search_returns_everything: bool,
    /// It answers `OpenSession` with this public value instead of its own.
    pub public_value: Option<Vec<u8>>,
    /// It answers no call at all.
    pub silent: bool,
    /// A search returns so many items that its reply is larger than
    /// anything Mimir could have asked for.
    pub floods: bool,
    /// Items a search still returns although they are gone: asking for
    /// their properties is an error.
    pub ghosts: Vec<String>,
    /// Items it does not let anybody read, although they are there: asking
    /// for their properties is "access denied".
    pub denied: Vec<String>,
    /// It gives the name of the keyring away while it answers a search, as
    /// a keyring that ends or is replaced in the middle of a call.
    pub gives_name_away: bool,
    /// The last call it got, as it came: whom to answer, and which call.
    pub last_call: Option<Message>,
    /// Every call it got: `Interface.Member`, in order.
    pub calls: Vec<String>,
    /// Every algorithm `OpenSession` was asked for.
    pub algorithms: Vec<String>,
    /// The bytes of every secret as they came over the bus (the `value` of
    /// `CreateItem`), and as they went out (`GetSecret`).
    pub on_the_bus: Vec<Vec<u8>>,
}

impl State {
    /// Puts an entry in, as another program would have.
    pub fn plant(&mut self, label: &str, attributes: &[(&str, &str)], secret: &[u8]) -> String {
        self.next += 1;
        let path = format!("{COLLECTION}/{}", self.next);
        self.items.push(Item {
            path: path.clone(),
            label: label.to_owned(),
            attributes: attributes
                .iter()
                .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
                .collect(),
            secret: secret.to_vec(),
        });
        path
    }

    pub fn called(&self, call: &str) -> usize {
        self.calls.iter().filter(|known| *known == call).count()
    }
}

/// The stand-in on a bus. It ends with this.
pub struct Service {
    pub state: Arc<Mutex<State>>,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for Service {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Service {
    pub fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap()
    }
}

/// Puts the stand-in on the bus under the name of the keyring.
pub async fn serve(bus: &Bus) -> Service {
    serve_at(&bus.address).await
}

/// A connection of its own to a private bus: somebody else on it.
pub async fn somebody_at(address: &str) -> Connection {
    zbus::connection::Builder::address(address)
        .build()
        .await
        .expect("the private bus is reached")
}

/// [`serve`] by the address of the bus, for a stand-in in a process of its
/// own.
pub async fn serve_at(address: &str) -> Service {
    let connection = somebody_at(address).await;
    let calls = MessageStream::from(&connection);
    connection
        .request_name(SERVICE)
        .await
        .expect("the stand-in has the name of the keyring");
    let state = Arc::new(Mutex::new(State::default()));
    let task = tokio::spawn(answer_all(connection, calls, Arc::clone(&state)));
    Service { state, task }
}

async fn next(stream: &mut MessageStream) -> Option<zbus::Result<Message>> {
    std::future::poll_fn(|context| Pin::new(&mut *stream).poll_next(context)).await
}

fn path(text: &str) -> OwnedObjectPath {
    OwnedObjectPath::try_from(text).expect("an object path")
}

async fn answer_all(connection: Connection, mut calls: MessageStream, state: Arc<Mutex<State>>) {
    while let Some(Ok(message)) = next(&mut calls).await {
        let header = message.header();
        if header.message_type() != MessageType::MethodCall {
            continue;
        }
        let interface = header.interface().map(|name| name.as_str().to_owned());
        let member = header.member().map(|name| name.as_str().to_owned());
        let object = header.path().map(|path| path.as_str().to_owned());
        let (Some(interface), Some(member), Some(object)) = (interface, member, object) else {
            continue;
        };
        // What the bus itself asks of a connection is not the keyring's.
        if !interface.starts_with("org.freedesktop.Secret") && interface != PROPERTIES {
            continue;
        }
        drop(header);
        let (silent, gives_name_away) = {
            let mut state = state.lock().unwrap();
            state.calls.push(format!("{interface}.{member}"));
            state.last_call = Some(message.clone());
            (state.silent, state.gives_name_away)
        };
        if gives_name_away && member == "SearchItems" {
            connection
                .release_name(SERVICE)
                .await
                .expect("the stand-in gives the name away");
        }
        if silent {
            continue;
        }
        answer(&connection, &message, &interface, &member, &object, &state).await;
    }
}

/// What a call is answered with: decided with the state in hand, sent
/// without it.
enum Reply {
    Session(Vec<u8>, String),
    Found(Vec<String>, Vec<String>),
    Unlocked(Vec<String>, String),
    Path(String),
    Made(String),
    Secret(String, Vec<u8>, Vec<u8>),
    Attributes(HashMap<String, String>),
    Label(String),
    Nothing,
    /// Nothing, and then the end of the question as a signal.
    Completed(bool),
    Error(&'static str),
}

async fn answer(
    connection: &Connection,
    message: &Message,
    interface: &str,
    member: &str,
    object: &str,
    state: &Arc<Mutex<State>>,
) {
    let reply = decide(message, interface, member, object, state);
    let header = message.header();
    let paths = |texts: &[String]| texts.iter().map(|text| path(text)).collect::<Vec<_>>();
    let sent = match reply {
        Reply::Session(public, session) => {
            connection
                .reply(&header, &(Variant::from(public), path(&session)))
                .await
        }
        Reply::Found(unlocked, locked) => {
            connection
                .reply(&header, &(paths(&unlocked), paths(&locked)))
                .await
        }
        Reply::Unlocked(unlocked, prompt) => {
            connection
                .reply(&header, &(paths(&unlocked), path(&prompt)))
                .await
        }
        Reply::Path(object) => connection.reply(&header, &path(&object)).await,
        Reply::Made(item) => connection.reply(&header, &(path(&item), path(NONE))).await,
        Reply::Secret(session, iv, sealed) => {
            let secret = (path(&session), iv, sealed, "text/plain".to_owned());
            // One argument that is a structure.
            connection.reply(&header, &(secret,)).await
        }
        Reply::Attributes(attributes) => {
            connection.reply(&header, &Variant::from(attributes)).await
        }
        Reply::Label(label) => connection.reply(&header, &Variant::from(label)).await,
        Reply::Nothing => connection.reply(&header, &()).await,
        Reply::Completed(dismissed) => {
            let replied = connection.reply(&header, &()).await;
            let _ = connection
                .emit_signal(
                    None::<&str>,
                    object,
                    PROMPT_INTERFACE,
                    "Completed",
                    &(dismissed, Variant::from("")),
                )
                .await;
            replied
        }
        Reply::Error(name) => connection.reply_error(&header, name, &"refused").await,
    };
    sent.expect("the stand-in answers");
}

fn decide(
    message: &Message,
    interface: &str,
    member: &str,
    object: &str,
    state: &Arc<Mutex<State>>,
) -> Reply {
    let body = message.body();
    let mut state = state.lock().unwrap();
    match (interface, member) {
        (SERVICE_INTERFACE, "OpenSession") => {
            let Ok((algorithm, input)) = body.deserialize::<(String, OwnedVariant)>() else {
                return Reply::Error(UNKNOWN);
            };
            state.algorithms.push(algorithm.clone());
            if algorithm != DH || state.plain_only {
                return Reply::Error(NOT_SUPPORTED);
            }
            let Ok(theirs) = Vec::<u8>::try_from(input) else {
                return Reply::Error(UNKNOWN);
            };
            let exchange = Exchange::new().expect("randomness");
            let Some(key) = exchange.key_with(&theirs) else {
                return Reply::Error(UNKNOWN);
            };
            state.next += 1;
            let session = format!("/org/freedesktop/secrets/session/s{}", state.next);
            state.sessions.insert(session.clone(), key);
            let public = state
                .public_value
                .clone()
                .unwrap_or_else(|| exchange.public().to_vec());
            Reply::Session(public, session)
        }
        (SERVICE_INTERFACE, "SearchItems") => {
            let Ok(wanted) = body.deserialize::<HashMap<String, String>>() else {
                return Reply::Error(UNKNOWN);
            };
            let found: Vec<String> = state
                .items
                .iter()
                .filter(|item| {
                    state.search_returns_everything
                        || wanted
                            .iter()
                            .all(|(name, value)| item.attributes.get(name) == Some(value))
                })
                .map(|item| item.path.clone())
                .chain(state.ghosts.iter().cloned())
                .chain(
                    (0..if state.floods { 40_000 } else { 0 })
                        .map(|number| format!("{COLLECTION}/flood{number:08}")),
                )
                .collect();
            if state.locked {
                Reply::Found(Vec::new(), found)
            } else {
                Reply::Found(found, Vec::new())
            }
        }
        (SERVICE_INTERFACE, "Unlock") => {
            let Ok(objects) = body.deserialize::<Vec<OwnedObjectPath>>() else {
                return Reply::Error(UNKNOWN);
            };
            let objects: Vec<String> = objects
                .iter()
                .map(|object| object.as_str().to_owned())
                .collect();
            if !state.locked {
                return Reply::Unlocked(objects, NONE.to_owned());
            }
            match state.asked {
                None => {
                    state.locked = false;
                    Reply::Unlocked(objects, NONE.to_owned())
                }
                Some(_) => Reply::Unlocked(Vec::new(), PROMPT.to_owned()),
            }
        }
        (SERVICE_INTERFACE, "ReadAlias") => {
            if state.no_collection {
                Reply::Path(NONE.to_owned())
            } else {
                Reply::Path(COLLECTION.to_owned())
            }
        }
        (COLLECTION_INTERFACE, "CreateItem") => create(&body, &mut state),
        (ITEM_INTERFACE, "GetSecret") => {
            if state.locked {
                return Reply::Error(IS_LOCKED);
            }
            let Ok(session) = body.deserialize::<OwnedObjectPath>() else {
                return Reply::Error(UNKNOWN);
            };
            let Some(item) = state.items.iter().find(|item| item.path == object) else {
                return Reply::Error(UNKNOWN);
            };
            let secret = Secret::new(item.secret.clone());
            let Some(key) = state.sessions.get(session.as_str()) else {
                return Reply::Error(UNKNOWN);
            };
            let (iv, sealed) = key.seal(&secret).expect("randomness");
            state.on_the_bus.push(sealed.clone());
            Reply::Secret(session.as_str().to_owned(), iv, sealed)
        }
        (ITEM_INTERFACE, "Delete") => {
            if state.locked {
                return Reply::Error(IS_LOCKED);
            }
            state.items.retain(|item| item.path != object);
            Reply::Path(NONE.to_owned())
        }
        (PROPERTIES, "Get") => {
            let Ok((_, name)) = body.deserialize::<(String, String)>() else {
                return Reply::Error(UNKNOWN);
            };
            if state.denied.iter().any(|path| path == object) {
                return Reply::Error(ACCESS_DENIED);
            }
            let Some(item) = state.items.iter().find(|item| item.path == object) else {
                return Reply::Error(UNKNOWN);
            };
            match name.as_str() {
                "Attributes" => Reply::Attributes(item.attributes.clone()),
                "Label" => Reply::Label(item.label.clone()),
                _ => Reply::Error(UNKNOWN),
            }
        }
        (PROMPT_INTERFACE, "Prompt") => match state.asked {
            Some(Asked::Opens) => {
                state.locked = false;
                Reply::Completed(false)
            }
            Some(Asked::Dismisses) => Reply::Completed(true),
            _ => Reply::Nothing,
        },
        (PROMPT_INTERFACE, "Dismiss") | (SESSION_INTERFACE, "Close") => Reply::Nothing,
        _ => Reply::Error(UNKNOWN),
    }
}

fn create(body: &zbus::message::Body, state: &mut State) -> Reply {
    type Sealed = (OwnedObjectPath, Vec<u8>, Vec<u8>, String);
    let Ok((mut properties, (session, iv, sealed, _kind), replace)) =
        body.deserialize::<(HashMap<String, OwnedVariant>, Sealed, bool)>()
    else {
        return Reply::Error(UNKNOWN);
    };
    if state.locked {
        return Reply::Error(IS_LOCKED);
    }
    state.on_the_bus.push(sealed.clone());
    let label = properties
        .remove("org.freedesktop.Secret.Item.Label")
        .and_then(|label| String::try_from(label).ok())
        .unwrap_or_default();
    let Some(attributes) = properties
        .remove("org.freedesktop.Secret.Item.Attributes")
        .and_then(|attributes| HashMap::<String, String>::try_from(attributes).ok())
    else {
        return Reply::Error(UNKNOWN);
    };
    let Some(secret) = state
        .sessions
        .get(session.as_str())
        .and_then(|key| key.open(&iv, &sealed))
    else {
        return Reply::Error(UNKNOWN);
    };
    if replace {
        state.items.retain(|item| item.attributes != attributes);
    }
    state.next += 1;
    let path = format!("{COLLECTION}/{}", state.next);
    state.items.push(Item {
        path: path.clone(),
        label,
        attributes,
        secret: secret.expose().to_vec(),
    });
    Reply::Made(path)
}
