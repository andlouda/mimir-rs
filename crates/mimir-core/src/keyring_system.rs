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
//! opened while Mimir runs is found. First it asks the bus who owns the
//! name `org.freedesktop.secrets` and which process that is
//! (`GetNameOwner`, `GetConnectionUnixProcessID`). A program in one of
//! Mimir's own panes, or one that cannot be read, is not used
//! ([`KeyringError::Refused`]; `keyring_system/owner.rs`, finding KR-M1).
//! Every message of the call then goes to the unique name of that owner,
//! and only what comes from there is an answer. It calls that connection
//! and nobody else, and only this:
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
//! - of the bus itself, beside the two questions above, whether the
//!   service can be started (`ListActivatableNames`), and its start
//!   (`StartServiceByName`) for something the user did.
//!
//! # A list starts nothing
//!
//! What a page wants to know (is a keyring there, what does Mimir hold in
//! it) never starts the keyring's service: every call carries the flag
//! `NO_AUTO_START`, so a bus that could start the service on a call does
//! not (finding VK-M3). A keyring that is not running is "no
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
//! bounds add up to. A login that ends calls its question off
//! ([`Asking::call_off`]): the client stops where it is, has the keyring
//! take its question off the screen, and gives its turn back at once
//! (finding KR-M4). At most [`MOST_AT_ONCE`] such threads exist. A
//! bound that is over is [`KeyringError::Slow`].
//!
//! # Nothing secret is said
//!
//! No error carries what the keyring said: only its kind. Nothing is
//! written to a log here. A secret lives in [`Secret`] (wiped when dropped)
//! on both sides of the thread, and what crosses the bus is sealed.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{mpsc, Arc, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

mod client;
mod failure;
mod owner;

pub use client::{APPLICATION, ID, SERVICE};

use mimir_proto::KeyringOwner;

use crate::keyring::{
    plain_label, Asking, KeyringBackend, KeyringError, KeyringGuard, KeyringItem,
};
use crate::secrets::Secret;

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
const STEPS: u32 = 10;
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
    /// deadline (`client::Client::left`) always comes first, so a question the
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
    seen: Mutex<Option<(Instant, Standing)>>,
    /// What the core knows of its panes, once it handed that over.
    guard: OnceLock<Arc<dyn KeyringGuard>>,
}

/// What a page wants to know of the keyring before anything is asked of it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Standing {
    /// A keyring Mimir uses answers, or the bus could start one.
    available: bool,
    /// Who owns the name now, used or not.
    owner: Option<KeyringOwner>,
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
            guard: OnceLock::new(),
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

    /// What the bus said last of whoever is the keyring, believed for a few
    /// seconds ([`SEEN_FOR`]). Nothing is started and nothing opened by
    /// asking.
    fn standing(&self) -> Standing {
        let seen = self
            .seen
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        if let Some((when, standing)) = &seen {
            if when.elapsed() < SEEN_FOR {
                return standing.clone();
            }
        }
        // Only what the bus said is believed and kept (finding VK-L4): the
        // bus's own yes or no, and "there is no bus". A question that got
        // no turn or no answer in time says nothing about the keyring;
        // then the last answer of the bus stands, however old, and without
        // one the keyring is not offered for now and asked again next time.
        let said = match self.ask(Ask::Standing) {
            Ok(Answer::Standing(standing)) => Some(standing),
            Err(KeyringError::Missing) => Some(Standing::default()),
            _ => None,
        };
        match said {
            Some(standing) => {
                let mut seen = self.seen.lock().unwrap_or_else(PoisonError::into_inner);
                *seen = Some((Instant::now(), standing.clone()));
                standing
            }
            None => seen.map(|(_, standing)| standing).unwrap_or_default(),
        }
    }

    /// [`Self::ask_for`] for whoever does not want to know who answered.
    fn ask(&self, ask: Ask) -> Result<Answer, KeyringError> {
        self.ask_for(ask, &Asking::new())
    }

    /// Does `ask` on a thread of its own, with a clock of its own, and
    /// waits for its word no longer than the bounds add up to.
    ///
    /// A list takes a turn among the lists, anything else among the calls
    /// of logins: neither can use up the turns of the other.
    fn ask_for(&self, ask: Ask, asking: &Arc<Asking>) -> Result<Answer, KeyringError> {
        let turn = if ask.is_list() {
            Turn::take(&self.listing, LISTS_AT_ONCE)
        } else {
            Turn::take(&self.under_way, MOST_AT_ONCE)
        };
        let turn = turn.ok_or(KeyringError::Slow)?;
        let (word, heard) = mpsc::sync_channel(1);
        let place = self.place.clone();
        let guard = self.guard.get().cloned();
        let asking = Arc::clone(asking);
        let whole = place.patience.whole();
        std::thread::Builder::new()
            .name("keyring".to_owned())
            .spawn(move || {
                // Given back when the work is over, however it ends, and
                // before the caller hears of it.
                let turn = turn;
                // With the sockets as well as the time: zbus runs on the
                // tokio runtime it is called in wherever another crate of
                // the program switches its feature `tokio` on, and a
                // runtime without them panics at the first connection
                // (finding KR-H1).
                let clock = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build();
                let answer = match clock {
                    Ok(clock) => clock.block_on(async {
                        let answer = client::answer(&place, guard.as_deref(), &asking, ask);
                        tokio::time::timeout(whole, answer)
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
        word_of(&heard, whole.saturating_add(BACKSTOP))
    }
}

/// The word of the thread of a call, waited for no longer than `patience`.
///
/// A thread that ended without a word (it panicked) is a refusal, at once:
/// it was not slow, and "did not answer in time" would send whoever looks
/// for the mistake the wrong way (finding KR-H1).
fn word_of(
    heard: &mpsc::Receiver<Result<Answer, KeyringError>>,
    patience: Duration,
) -> Result<Answer, KeyringError> {
    match heard.recv_timeout(patience) {
        Ok(answer) => answer,
        Err(mpsc::RecvTimeoutError::Timeout) => Err(KeyringError::Slow),
        Err(mpsc::RecvTimeoutError::Disconnected) => Err(KeyringError::Refused),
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
    /// Whether a keyring could answer and who does, for a page: starts
    /// nothing.
    Standing,
}

impl Ask {
    /// What only a page wants to know. It starts no service and has a turn
    /// apart from the calls of logins.
    fn is_list(&self) -> bool {
        matches!(self, Self::Entries | Self::Standing)
    }
}

/// What came of it.
enum Answer {
    Secret(Option<Secret>),
    Done,
    Deleted(bool),
    Entries(Vec<KeyringItem>),
    Standing(Standing),
}

impl KeyringBackend for SystemKeyring {
    fn get(&self, id: &str) -> Result<Option<Secret>, KeyringError> {
        self.get_for(id, &Asking::new())
    }

    fn get_for(&self, id: &str, asking: &Arc<Asking>) -> Result<Option<Secret>, KeyringError> {
        match self.ask_for(Ask::Get(id.to_owned()), asking)? {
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

    /// The core's word on its panes; the first one stands.
    fn guard_with(&self, guard: Arc<dyn KeyringGuard>) {
        let _ = self.guard.set(guard);
    }

    fn owner(&self) -> Option<KeyringOwner> {
        self.standing().owner
    }

    /// Whether the name of the keyring has an owner on the bus that Mimir
    /// uses, or the bus could start one.
    fn available(&self) -> bool {
        self.standing().available
    }
}

#[cfg(test)]
mod tests;
