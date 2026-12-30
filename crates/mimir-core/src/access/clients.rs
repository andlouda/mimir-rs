//! The clients the user made, and who is let in (`docs/SPEC.md`, "Schlüssel
//! je KI-Client"; [`crate::client_keys`] has what a key and an entry are).
//!
//! # Who is let in
//!
//! The server hands the gate every hello that came over its socket with what
//! the system says of the process at the other end ([`Knock`]). Nobody gets
//! further without the key of a client that counts: its entry carries its
//! seal where there is a vault, or the note of the user's own click where
//! there is none. While the seals cannot be checked nobody new is let in. A
//! client the user pinned to a program is let in only from that program
//! (`peer`); what cannot be proven is another one.
//!
//! From then on the client is called what the user called it: in the log,
//! in every question and by the limits. What it says of itself is written
//! down only where it was refused, and never where that is the name of a
//! client the user made.
//!
//! # What it may do
//!
//! At most its highest level ([`Gate::within_client`]), on top of the
//! switches of the levels, the levels of panes and the register: each of
//! them only takes away. The entry is read anew for every call, so what the
//! user changes holds from the next check on, and a client that was removed
//! has its connection ended at once ([`Gate::until_client_is_gone`]), with
//! whatever it waits for.
//!
//! A connection that was let in while the vault was open stays when it locks,
//! with at most what it had then: a lower level and a removal hold at once,
//! and are kept beside the vault until it opens (`settled`,
//! [`crate::seal::beside::clients`]). Where that cannot be read nobody is let
//! in and nobody calls until the user has looked at the list.
//!
//! # Who changes this
//!
//! The user alone, on the page "AI". Making a client, raising its level and
//! letting go of its program give an AI more, and need their ticket
//! ([`super::Widening`]) and the open vault; the rest is done at the click
//! ([`Gate::begin`]). No tool does any of it, and none ever may.

use std::collections::{BTreeMap, BTreeSet};

use std::path::PathBuf;

use mimir_proto::control::{HelloKey, Level, Levels, RefusalCode, ServerMessage, Tool, PROTOCOL};

use super::{
    clean_name, fixed, is_due, refused, ClientInfo, Gate, Refusal, Role, DISABLED, HELLO,
    HELLO_NOT_RECORDED, TOO_MANY_HELLOS, UNKNOWN_ROLE, UNNAMED, WRONG_PROTOCOL, WRONG_ROLE,
};
use crate::audit::{AuditEntry, AuditOutcome, HELLO_WRONG_PROGRAM, NO_HELLO};
use crate::client_keys::{key_file_of, named_in_log, ClientKey, ClientValue, Digest, CLIENT_KIND};
use crate::lineage::ProgramFile;
use crate::pace::{Limit, Pace};
use crate::seal::beside::clients::ClientNos;
use crate::seal::Reading;
use crate::store::Store;

mod changed;
mod peer;
mod settled;

pub use peer::Peer;
use peer::{is_file, Digests};

/// The words of the log for what the user does with clients
/// (`crate::audit::AI_CLIENT_ACTIONS`). Each entry says which client.
pub const CLIENT_MADE: &str = "ai_client_made";
pub const CLIENT_REMOVED: &str = "ai_client_removed";
pub const CLIENT_LEVEL: &str = "ai_client_level";
pub const CLIENT_PINNED: &str = "ai_client_pinned";
pub const CLIENT_UNPINNED: &str = "ai_client_unpinned";

/// How many hellos over the socket are refused each with its reason and its
/// entry in the log, for all together. Beyond it the answer is
/// `RefusalCode::RateLimited`, and the log gets one entry a minute. A key
/// that counts is let in all the same: else any program without one could
/// lock the user's clients out.
pub const REFUSED_HELLOS: Limit = Limit {
    at_once: 10,
    every_ms: 10_000,
};

/// How many hellos with the right key from the wrong program are written down
/// each. Apart from [`REFUSED_HELLOS`]: whoever uses those up must not hide
/// the one line that says a key is in other hands.
const WRONG_PROGRAMS: Limit = REFUSED_HELLOS;
/// How often one client is let in, so that one that connects in a loop keeps
/// nobody else out and does not fill the log.
pub const CLIENT_HELLOS: Limit = Limit {
    at_once: 20,
    every_ms: 1_000,
};

const NO_KEY: &str =
    "This needs the key of a client the user made on Mimir's page \"AI\", said by \
    the program the client is for.";
const LIST_LOCKED: &str = "Mimir's vault is not open, so Mimir cannot check who may connect. Only \
    the user opens it, in Mimir's window.";
const CLIENT_GONE: &str = "The user removed this client, or it does not count any more.";
const LIST_IN_DOUBT: &str = "Mimir cannot say which clients the user removed. Nobody connects \
    until the user has looked at the list on Mimir's page \"AI\".";
const NO_PLACE: &str = "As many clients are connected as Mimir serves at once.";
const CLIENT_LEVEL_LOW: &str = "The user lets this client use Mimir only up to a lower level than \
    this call needs.";

/// A hello as it came over the socket.
#[derive(Debug, Clone, Copy)]
pub struct Knock<'a> {
    /// The number of the connection: never zero, never used twice.
    pub connection: u64,
    pub peer: Option<&'a Peer>,
    pub protocol: u32,
    pub role: &'a str,
    pub name: &'a str,
    pub key: Option<&'a HelloKey>,
}

/// Who a connection was let in as.
#[derive(Debug, Clone)]
enum Admitted {
    /// Without a key: a test of a run in test mode.
    Unkeyed,
    Client {
        id: String,
        /// The key it was let in with.
        digest: Digest,
        /// Its highest level then.
        highest: Level,
        /// The program that said the key, as far as the system told.
        program: Option<ProgramFile>,
    },
}

/// What the gate keeps of clients in memory.
#[derive(Debug, Default)]
pub(super) struct Connections {
    /// Who is on which connection.
    admitted: BTreeMap<u64, Admitted>,
    /// The process at the other end of each of them, as far as the system
    /// named it.
    peers: BTreeMap<u64, Peer>,
    /// The clients the user removed in this run: they count for nothing,
    /// also where their entry could not be deleted.
    removed: BTreeSet<String>,
    /// The program that last used the key of each client in this run, for
    /// the page to offer it for pinning.
    spoke: BTreeMap<String, ProgramFile>,
    /// The digests of programs that were made in this run.
    digests: Digests,
    /// How often each client was let in lately, by its id; one place for
    /// everybody without a key (a test).
    hellos: BTreeMap<String, Pace>,
    refused: Pace,
    refused_noted: Option<u64>,
    wrong_program: Pace,
    wrong_program_noted: Option<u64>,
    no_hello_noted: Option<u64>,
    /// Where the files with the keys are written ([`Gate::use_key_files`]).
    key_files: Option<PathBuf>,
}

impl Connections {
    /// The connection has ended.
    pub(super) fn left(&mut self, connection: u64) {
        self.admitted.remove(&connection);
        self.peers.remove(&connection);
    }

    /// The number of the process at the other end of a connection, while it
    /// is still that process.
    pub(super) fn number_of(&self, connection: u64) -> Option<u32> {
        self.peers.get(&connection)?.number()
    }

    /// The user removed this client.
    pub(super) fn removed(&mut self, client: &str) {
        self.removed.insert(client.to_owned());
        self.spoke.remove(client);
        self.hellos.remove(client);
    }
}

/// Why a hello is refused.
struct NotLetIn {
    refusal: Refusal,
    /// The key was the one of the client of this name, and the program was
    /// not its program.
    wrong_program: Option<String>,
}

impl NotLetIn {
    fn plain(code: RefusalCode, message: &'static str) -> Self {
        Self {
            refusal: fixed(code, message),
            wrong_program: None,
        }
    }
}

/// A client the user has just made. The key is in no other place: whoever
/// drops this drops it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MadeClient {
    pub id: String,
    pub name: String,
    pub key: ClientKey,
    /// The file Mimir wrote it into, where it has a place for one.
    pub file: Option<PathBuf>,
}

/// Why no client was made.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClientNotMade {
    /// The name is none a client can have ([`usable_client_name`]).
    Name,
    /// A client has that name already.
    NameTaken,
    /// There are [`crate::client_keys::MAX_CLIENTS`].
    Full,
    /// The vault has to be opened first.
    VaultLocked,
    /// The user did not confirm it, or took something away since.
    NotConfirmed,
    /// The store, the vault, the log or the system did not do its part.
    NotKept,
    /// The file with its key could not be written, or something is there.
    KeyFile,
}

/// A client as the page "AI" lists it. Read from a file: data.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListedClient {
    pub id: String,
    /// Its name, or its id where the entry does not read.
    pub name: String,
    pub highest: Level,
    /// The program it is pinned to.
    pub program: Option<String>,
    /// When it was made, in milliseconds since the Unix epoch.
    pub made: u64,
    /// Whether its key lets anybody in right now: not while its seal is
    /// missing or cannot be checked.
    pub counts: bool,
    /// The program that last used its key in this run.
    pub spoke: Option<String>,
    /// The file with its key, while it is where Mimir wrote it.
    pub key_file: Option<PathBuf>,
}

/// The name as a client can have it, or `None`: one line of at most 64
/// characters without quotation marks and control characters that is none of
/// Mimir's own words. A name that would have to be changed for that is none:
/// the user sees in the log what they typed.
pub fn usable_client_name(name: &str) -> Option<String> {
    let typed = name.trim();
    let clean = clean_name(typed);
    (!typed.is_empty() && clean == typed && !clean.eq_ignore_ascii_case(UNNAMED)).then_some(clean)
}

/// The levels without those above the highest one.
fn up_to(levels: Levels, highest: Level) -> Levels {
    let on = |level: Level| levels.allows(level) && level <= highest;
    Levels {
        read: on(Level::Read),
        navigate: on(Level::Navigate),
        write: on(Level::Write),
        run: on(Level::Run),
    }
}

/// The clients whose entries count under this reading, each from one read of
/// its entry.
fn counting_clients(store: &Store, reading: &Reading) -> Vec<(String, ClientValue)> {
    reading
        .entries(store, CLIENT_KIND)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|read| {
            let value = read
                .counted_as::<ClientValue>()
                .filter(ClientValue::is_sound)?;
            Some((read.id().to_owned(), value))
        })
        .collect()
}

impl Gate {
    /// Answers a hello that came over the socket: the one door for clients.
    ///
    /// Nothing is kept of the connection before the last step, and there is no
    /// wait after it: dropped before that, it leaves nothing.
    pub(super) async fn answer_knock(
        &self,
        knock: &Knock<'_>,
    ) -> Result<(ClientInfo, ServerMessage), ServerMessage> {
        let test_mode = self.state().test_clients;
        let role = Role::from_name(knock.role).filter(|role| role.is_for_clients(test_mode));
        let settings = self.settings();
        let let_in = if !settings.enabled {
            Err(NotLetIn::plain(RefusalCode::Disabled, DISABLED))
        } else if knock.protocol != PROTOCOL {
            Err(NotLetIn::plain(RefusalCode::Protocol, WRONG_PROTOCOL))
        } else {
            match role {
                None => Err(NotLetIn::plain(RefusalCode::Protocol, WRONG_ROLE)),
                // Only in a program built with test mode, and there only in
                // a run in test mode (`Role::is_for_clients`).
                Some(Role::Test) => Ok((Role::Test, clean_name(knock.name), Admitted::Unkeyed)),
                Some(role) => self
                    .recognise(knock)
                    .await
                    .map(|(name, admitted)| (role, name, admitted)),
            }
        };
        let (role, name, admitted) = match let_in {
            Ok(let_in) => let_in,
            Err(why) => return Err(self.refuse_knock(knock, role, why)),
        };
        let (id, highest) = match &admitted {
            Admitted::Unkeyed => (None, Level::Run),
            Admitted::Client { id, highest, .. } => (Some(id.clone()), *highest),
        };
        // The name is the user's to give again once a client is gone: the id
        // beside it says which one it was.
        let entry = |outcome| AuditEntry {
            allowed_by: id.as_deref().map(named_in_log),
            ..self.hello_entry(role.name(), name.clone(), HELLO, outcome)
        };
        // Every hello is an entry in the log: those that are let in have a
        // limit too, each client its own.
        let (room, noted) = {
            let now = (self.clock)();
            let mut state = self.state();
            let state = &mut *state;
            let pace = state
                .clients
                .hellos
                .entry(id.clone().unwrap_or_default())
                .or_default();
            let room = pace.has_room(now, CLIENT_HELLOS);
            if room {
                pace.count(now, CLIENT_HELLOS);
            }
            (room, room || is_due(&mut state.hellos_noted, now))
        };
        if !room {
            let refusal = fixed(RefusalCode::RateLimited, TOO_MANY_HELLOS);
            if noted {
                let outcome = AuditOutcome::Refused(refusal.code);
                self.audit.record_or_count(&entry(outcome));
            }
            return Err(refused(None, refusal));
        }
        // No client without its entry.
        if self.audit.record(&entry(AuditOutcome::Allowed)).is_err() {
            let refusal = fixed(RefusalCode::Busy, HELLO_NOT_RECORDED);
            return Err(refused(None, refusal));
        }
        {
            let mut state = self.state();
            if let Admitted::Client {
                id,
                program: Some(program),
                ..
            } = &admitted
            {
                state.clients.spoke.insert(id.clone(), program.clone());
            }
            state.clients.admitted.insert(knock.connection, admitted);
            if let Some(peer) = knock.peer {
                state.clients.peers.insert(knock.connection, peer.clone());
            }
        }
        Ok((
            ClientInfo { role, name },
            ServerMessage::Welcome {
                protocol: PROTOCOL,
                levels: up_to(settings.levels, highest),
                guide: Self::guide().to_owned(),
            },
        ))
    }

    /// Whose key it is. The digest of the key is held against the one of
    /// every client, each in constant time and none left out once one fits.
    async fn recognise(&self, knock: &Knock<'_>) -> Result<(String, Admitted), NotLetIn> {
        let no_key = || NotLetIn::plain(RefusalCode::Key, NO_KEY);
        let store = self.store().ok_or_else(no_key)?;
        // Another window may have taken the seal of this client away.
        self.seals().look_again();
        let reading = self.seals().reading();
        if matches!(reading, Reading::Withheld(_)) {
            return Err(NotLetIn::plain(RefusalCode::Locked, LIST_LOCKED));
        }
        let said = knock
            .key
            .and_then(|key| ClientKey::read(key.reveal()))
            .ok_or_else(no_key)?
            .digest();
        let nos = self.client_nos.now();
        if nos.doubt {
            return Err(NotLetIn::plain(RefusalCode::Key, LIST_IN_DOUBT));
        }
        let removed = self.state().clients.removed.clone();
        let mut found = None;
        for (id, value) in counting_clients(&store, &reading) {
            let same = value.digest().is_some_and(|kept| kept.is_same(&said));
            if same && !removed.contains(&id) && !self.client_nos.is_removed(&nos, &id) {
                found = Some((id, value));
            }
        }
        let (id, value) = found.ok_or_else(no_key)?;
        let program = knock.peer.and_then(Peer::program);
        if let Some(pinned) = &value.program {
            let is_it = match (knock.peer, &program) {
                (Some(peer), Some(program)) => {
                    is_file(program, pinned) && self.runs_as_pinned(peer, pinned).await
                }
                _ => false,
            };
            if !is_it {
                return Err(NotLetIn {
                    refusal: fixed(RefusalCode::Key, NO_KEY),
                    wrong_program: Some(value.name),
                });
            }
        }
        let admitted = Admitted::Client {
            highest: self.client_level(&nos, &id, value.highest),
            id,
            digest: said,
            program,
        };
        Ok((value.name, admitted))
    }

    /// The refusal of a hello, with its entry in the log.
    fn refuse_knock(&self, knock: &Knock<'_>, role: Option<Role>, why: NotLetIn) -> ServerMessage {
        let (room, noted) = {
            let now = (self.clock)();
            let mut state = self.state();
            let kept = &mut state.clients;
            let (pace, limit, last) = if why.wrong_program.is_some() {
                let last = &mut kept.wrong_program_noted;
                (&mut kept.wrong_program, WRONG_PROGRAMS, last)
            } else {
                (&mut kept.refused, REFUSED_HELLOS, &mut kept.refused_noted)
            };
            let room = pace.has_room(now, limit);
            if room {
                pace.count(now, limit);
            }
            (room, room || is_due(last, now))
        };
        let refusal = if room {
            why.refusal
        } else {
            fixed(RefusalCode::RateLimited, TOO_MANY_HELLOS)
        };
        if noted {
            let (name, tool) = match why.wrong_program {
                Some(name) => (name, HELLO_WRONG_PROGRAM),
                None => (self.name_of_nobody(knock.name), HELLO),
            };
            let role = role.map_or(UNKNOWN_ROLE, Role::name);
            // Refused either way; an entry that cannot be written is counted.
            let entry = self.hello_entry(role, name, tool, AuditOutcome::Refused(refusal.code));
            self.audit.record_or_count(&entry);
        }
        refused(None, refusal)
    }

    /// What a client that was not let in calls itself, but never the name of
    /// one the user made: the log would read as if that one had been there.
    fn name_of_nobody(&self, said: &str) -> String {
        let said = clean_name(said);
        let is_a_clients = self
            .ai_clients()
            .iter()
            .any(|client| client.name.to_lowercase() == said.to_lowercase());
        if is_a_clients {
            UNNAMED.to_owned()
        } else {
            said
        }
    }

    /// A connection ended before a whole hello came over it: silent for too
    /// long, or something else than a hello. Written down once in a while.
    pub(super) fn note_no_hello(&self) {
        let now = (self.clock)();
        if is_due(&mut self.state().clients.no_hello_noted, now) {
            let outcome = AuditOutcome::Refused(RefusalCode::Protocol);
            let entry = self.hello_entry(UNKNOWN_ROLE, UNNAMED.to_owned(), NO_HELLO, outcome);
            self.audit.record_or_count(&entry);
        }
    }

    /// A client that was let in found no place at the server.
    pub(super) fn refuse_for_place(&self, connection: u64, client: &ClientInfo) -> ServerMessage {
        let id = match self.state().clients.admitted.get(&connection) {
            Some(Admitted::Client { id, .. }) => Some(named_in_log(id)),
            _ => None,
        };
        let outcome = AuditOutcome::Refused(RefusalCode::Busy);
        let entry = AuditEntry {
            allowed_by: id,
            ..self.hello_entry(client.role.name(), client.name.clone(), HELLO, outcome)
        };
        self.audit.record_or_count(&entry);
        refused(None, fixed(RefusalCode::Busy, NO_PLACE))
    }

    fn hello_entry(
        &self,
        role: &'static str,
        client: String,
        tool: &'static str,
        outcome: AuditOutcome,
    ) -> AuditEntry {
        AuditEntry {
            role,
            client,
            pane: None,
            outcome,
            ..self.pane_entry(0, tool)
        }
    }

    /// The highest level of whoever is on this connection, read anew. An
    /// error for a connection nobody was let in on, for a client that was
    /// removed or does not count any more, and for one that was pinned to
    /// another program since.
    ///
    /// Zero is no connection: Mimir itself, which no client can be.
    fn highest_on(&self, connection: u64) -> Result<Level, Refusal> {
        if connection == 0 {
            return Ok(Level::Run);
        }
        let gone = || fixed(RefusalCode::Key, CLIENT_GONE);
        let (admitted, is_removed) = {
            let state = self.state();
            let admitted = state.clients.admitted.get(&connection).cloned();
            let is_removed = matches!(
                &admitted,
                Some(Admitted::Client { id, .. }) if state.clients.removed.contains(id)
            );
            (admitted, is_removed)
        };
        let (id, digest, then, program) = match admitted {
            Some(Admitted::Unkeyed) => return Ok(Level::Run),
            Some(Admitted::Client {
                id,
                digest,
                highest,
                program,
            }) if !is_removed => (id, digest, highest, program),
            _ => return Err(gone()),
        };
        let nos = self.client_nos.now();
        if nos.doubt || self.client_nos.is_removed(&nos, &id) {
            return Err(gone());
        }
        let store = self.store().ok_or_else(gone)?;
        let reading = self.seals().reading();
        // Since the vault locked nothing can be checked: the client has what
        // it was let in with, or less where its entry says less by now.
        let withheld = matches!(reading, Reading::Withheld(_));
        let read = match reading.entry(&store, CLIENT_KIND, &id) {
            Ok(Some(read)) => read,
            _ => return Err(gone()),
        };
        let value = if withheld {
            read.shown_as::<ClientValue>()
        } else {
            read.counted_as::<ClientValue>()
        };
        let value = value
            .filter(ClientValue::is_sound)
            .filter(|value| value.digest().is_some_and(|kept| kept.is_same(&digest)))
            .filter(|value| {
                value.program.as_ref().is_none_or(|pinned| {
                    let runs = program.as_ref();
                    runs.is_some_and(|runs| is_file(runs, pinned))
                })
            })
            .ok_or_else(gone)?;
        let highest = self.client_level(&nos, &id, value.highest);
        Ok(if withheld { highest.min(then) } else { highest })
    }

    /// The level a client has of the one its entry says: by what is kept beside
    /// the entries, and by a click that is not on the disk yet. Not with the
    /// state locked.
    pub(super) fn client_level(&self, nos: &ClientNos, client: &str, highest: Level) -> Level {
        let highest = self.client_nos.at_most(nos, client, highest);
        self.state().client_at_most(client, highest)
    }

    /// Whether whoever is on this connection may make a call of this tool at
    /// all. The one place that checks the level of a client; every other
    /// check stands beside it, and the strictest holds. Every call begins with
    /// it, so here the seals are looked at again: another window may have taken
    /// one away.
    pub(super) fn within_client(&self, connection: u64, tool: &Tool) -> Result<(), Refusal> {
        self.seals().look_again();
        match self.highest_on(connection) {
            Ok(highest) if tool.level() <= highest => Ok(()),
            Ok(_) => Err(fixed(RefusalCode::Level, CLIENT_LEVEL_LOW)),
            Err(refusal) => {
                // Its entry changed on the disk without a click here: the
                // connection ends now, too.
                self.look_at_clients();
                Err(refusal)
            }
        }
    }

    /// The levels as they are for whoever is on this connection.
    pub(super) fn levels_on(&self, connection: u64, levels: Levels) -> Levels {
        match self.highest_on(connection) {
            Ok(highest) => up_to(levels, highest),
            Err(_) => Levels {
                read: false,
                navigate: false,
                write: false,
                run: false,
            },
        }
    }

    /// Comes back when whoever is on this connection may not be there any
    /// more. The server ends the connection then.
    pub(super) async fn until_client_is_gone(&self, connection: u64) {
        // Subscribed before the first look: what changes after it wakes.
        let mut bell = self.clients_bell.subscribe();
        loop {
            bell.borrow_and_update();
            if self.highest_on(connection).is_err() {
                return;
            }
            if bell.changed().await.is_err() {
                return;
            }
        }
    }

    /// Has every connection looked at anew: a client was changed or removed,
    /// or the seals read otherwise.
    pub(super) fn look_at_clients(&self) {
        self.clients_bell.send_modify(|_| {});
    }

    /// Whether it cannot be said which clients the user removed: nobody is
    /// let in until they have looked at the list
    /// ([`Gate::clients_are_checked`]).
    pub fn clients_in_doubt(&self) -> bool {
        self.client_nos.now().doubt
    }

    /// Where the file with the key of each client is written when it is
    /// made. Without this the key is only in the answer.
    pub fn use_key_files(&self, directory: PathBuf) {
        self.state().clients.key_files = Some(directory);
    }

    /// Every client there is, by their names, for the page "AI".
    pub fn ai_clients(&self) -> Vec<ListedClient> {
        let Some(store) = self.store() else {
            return Vec::new();
        };
        let reading = self.seals().reading();
        let entries = reading.entries(&store, CLIENT_KIND).unwrap_or_default();
        let nos = self.client_nos.now();
        // Before the state is locked: it reads files.
        let entries: Vec<_> = entries
            .into_iter()
            .map(|read| {
                let most = self.client_level(&nos, read.id(), Level::Run);
                let is_removed = self.client_nos.is_removed(&nos, read.id());
                (read, most, is_removed)
            })
            .collect();
        let state = self.state();
        let file_of = |id: &str| key_file_of(state.clients.key_files.as_deref()?, id);
        let mut listed: Vec<ListedClient> = entries
            .into_iter()
            .map(|(read, most, is_removed)| {
                let id = read.id().to_owned();
                let spoke = state.clients.spoke.get(&id);
                let spoke = spoke.and_then(|program| program.path.to_str().map(str::to_owned));
                let value = read.shown_as::<ClientValue>().filter(ClientValue::is_sound);
                match value {
                    Some(value) => ListedClient {
                        counts: read.counts()
                            && !nos.doubt
                            && !is_removed
                            && !state.clients.removed.contains(&id),
                        name: value.name,
                        highest: value.highest.min(most),
                        program: value.program.map(|pinned| pinned.path),
                        key_file: file_of(&id),
                        made: value.made,
                        spoke,
                        id,
                    },
                    // None Mimir wrote: listed, so that it can be taken away.
                    None => ListedClient {
                        name: id.clone(),
                        highest: Level::Read,
                        program: None,
                        made: 0,
                        counts: false,
                        spoke: None,
                        key_file: file_of(&id),
                        id,
                    },
                }
            })
            .collect();
        listed.sort_by(|a, b| (&a.name, &a.id).cmp(&(&b.name, &b.id)));
        listed
    }

    /// Lets whoever calls on this connection through without a key. For
    /// `super::unticketed` alone.
    pub(super) fn admit_unkeyed(&self, connection: u64) {
        let mut state = self.state();
        state.clients.admitted.insert(connection, Admitted::Unkeyed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_is_taken_as_typed_or_not_at_all() {
        assert_eq!(
            usable_client_name(" Claude laptop "),
            Some("Claude laptop".to_owned())
        );
        for none in [
            "",
            "  ",
            "two\nlines",
            "a\"b",
            "window",
            "Mimir",
            "unnamed",
            "Unnamed",
            "core",
        ] {
            assert_eq!(usable_client_name(none), None, "{none:?}");
        }
        assert_eq!(usable_client_name(&"x".repeat(64)), Some("x".repeat(64)));
        assert_eq!(usable_client_name(&"x".repeat(65)), None);
    }

    #[test]
    fn a_highest_level_only_takes_away() {
        let some = Levels {
            read: true,
            navigate: false,
            write: true,
            run: true,
        };
        let capped = up_to(some, Level::Write);
        assert!(capped.read && !capped.navigate && capped.write && !capped.run);
        assert_eq!(up_to(some, Level::Run), some);
    }
}
