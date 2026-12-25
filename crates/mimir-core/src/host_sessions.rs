//! The sessions on hosts that the core remembers: one entry each in the
//! store, written when a session is made for a pane and marked as deleted
//! when the session is over.
//!
//! They are what the next run of the program opens again. A session that
//! was only lost (the connection broke, Mimir was stopped) stays
//! remembered: its program runs on. A session whose program has ended, or
//! whose pane was closed, is forgotten.
//!
//! What is on disk is data. A file may have been changed behind the core's
//! back, so an entry is only handed out if its names are what the core
//! itself would have written: the id of a profile and the name of a
//! session of Mimir's making. An entry never holds a secret, and never
//! anything a session showed.
//!
//! An entry says as well whether the user isolated the pane of the session.
//! The window keeps that in its own list of sessions, but a Mimir that was
//! started beside another one writes no such list, and the first one took
//! its sessions up as if nobody had isolated them (finding R8 of the
//! seventh review). The word in an entry only ever hides: a session is kept
//! from clients if this or the window's list says so, and an entry without
//! it says nothing.
//!
//! Without a place for its data the core remembers nothing and says so to
//! nobody: sessions work all the same, they are just not opened again.

use std::collections::{BTreeSet, HashMap};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use mimir_proto::HostSession;
use serde::{Deserialize, Serialize};

use crate::data_place::DataPlace;
use crate::store::Store;
use crate::tmux::check_session;

/// The kind of the entries in the store.
pub const KIND: &str = "host_session";
/// What the name of every session of Mimir's making on a host starts with.
pub(crate) const SESSION_PREFIX: &str = "mimir-";
/// How many characters of the id of the profile stand in the name.
const OWNER_LENGTH: usize = 8;
/// How many random characters end the name.
const RANDOM_LENGTH: usize = 12;

/// An entry as it is written.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Remembered {
    profile: String,
    session: String,
    /// The user isolated its pane.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    isolated: bool,
}

/// What the user last said about the isolation of a session in this run,
/// with the turn it was said in.
type Said = HashMap<String, (u64, bool)>;

/// The remembered sessions, or nothing if the core has no place for them.
#[derive(Clone)]
pub(crate) struct HostSessions {
    /// The place of the entries. One that cannot be used is not "none":
    /// then nothing can be said of any session ([`HostSessions::read`]).
    place: DataPlace,
    /// Shared by every clone, and held for as long as an entry is written:
    /// two words about one session come to the disk in the order they were
    /// said, on whatever thread.
    said: Arc<Mutex<Said>>,
    turns: Arc<AtomicU64>,
}

/// The name of a new session of this profile: it says whose it is, and
/// nobody can guess the rest.
pub(crate) fn new_name(profile: &str) -> Result<String, String> {
    let random = Store::new_id().map_err(|failure| failure.to_string())?;
    let owner = profile.get(..OWNER_LENGTH).unwrap_or(profile);
    let random = random.get(..RANDOM_LENGTH).unwrap_or(&random);
    Ok(format!("{SESSION_PREFIX}{owner}-{random}"))
}

/// Whether this is the id of a profile as the store gives them: 32 small
/// hexadecimal digits.
fn is_profile_id(id: &str) -> bool {
    id.len() == 32
        && id
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

/// Whether a session of this name can be one of this profile: a name tmux
/// takes, of Mimir's making, with the start of the profile's id in it.
pub(crate) fn belongs(profile: &str, session: &str) -> bool {
    let owner = profile.get(..OWNER_LENGTH).unwrap_or(profile);
    is_profile_id(profile)
        && check_session(session).is_ok()
        && session
            .strip_prefix(SESSION_PREFIX)
            .and_then(|rest| rest.strip_prefix(owner))
            .is_some_and(|rest| rest.starts_with('-') && rest.len() > 1)
}

impl HostSessions {
    /// Opens the remembered sessions below the data directory of the core.
    #[cfg(test)]
    pub(crate) fn open(data: Option<&std::path::Path>) -> Self {
        Self::of(DataPlace::of_embedded(data))
    }

    /// The remembered sessions in the place of the entries of this run.
    pub(crate) fn of(place: DataPlace) -> Self {
        Self {
            place,
            said: Arc::default(),
            turns: Arc::default(),
        }
    }

    /// The store, where entries can be written: nothing is written without
    /// a place, nor into one that cannot be used.
    fn store(&self) -> Option<&Arc<Store>> {
        match &self.place {
            DataPlace::Open(store) => Some(store),
            DataPlace::NoPlace(_) | DataPlace::Unusable(_) => None,
        }
    }

    /// The entries that are not deleted and that the core would have
    /// written, with their ids; none where they cannot be listed.
    fn entries(&self) -> Vec<(String, Remembered)> {
        self.listed().unwrap_or_default()
    }

    /// The same, and `None` where they cannot be listed.
    fn listed(&self) -> Option<Vec<(String, Remembered)>> {
        self.read().map(|(entries, _)| entries)
    }

    /// The entries, and whether a file among them that has the name of an
    /// entry does not read as one: then one session is there that nothing
    /// can be said of. `None` where they cannot be listed, also where the
    /// data directory does not open (finding SF-1 of the audit of 25
    /// December 2026: that was "no sessions, none isolated", so that
    /// damaging the directory lifted every isolation kept in it).
    fn read(&self) -> Option<(Vec<(String, Remembered)>, bool)> {
        let store = match &self.place {
            // Nothing was ever kept: there are none.
            DataPlace::NoPlace(_) => return Some((Vec::new(), false)),
            DataPlace::Unusable(_) => return None,
            DataPlace::Open(store) => store,
        };
        let listing = store.list::<Remembered>(KIND).ok()?;
        // A file whose name is no id is none that Mimir wrote.
        let damaged = listing.damaged.iter().any(|damaged| {
            damaged
                .file
                .file_stem()
                .and_then(|stem| stem.to_str())
                .is_some_and(is_profile_id)
        });
        let entries = listing.live().filter_map(|entry| {
            let value = entry.value.clone()?;
            belongs(&value.profile, &value.session).then(|| (entry.id.clone(), value))
        });
        Some((entries.collect(), damaged))
    }

    fn said(&self) -> MutexGuard<'_, Said> {
        self.said.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The names of the sessions whose pane the user isolated, by the
    /// entries of now, whichever run wrote them. `None` where they cannot
    /// be read: then nobody can say that one is not among them. Also where
    /// a single entry does not read (finding C11 of the review of 24
    /// December 2026): it may be the one that said "isolated", and whoever
    /// damages that one file must not lift an isolation by it.
    pub(crate) fn isolated(&self) -> Option<BTreeSet<String>> {
        let (listed, damaged) = self.read()?;
        if damaged {
            return None;
        }
        let names = listed
            .into_iter()
            .filter(|(_, known)| known.isolated)
            .map(|(_, known)| known.session);
        Some(names.collect())
    }

    /// Whether a client may be told of this session, as far as the entries
    /// say.
    pub(crate) fn hides(&self, session: &str) -> bool {
        self.isolated().is_none_or(|names| names.contains(session))
    }

    /// Whether a pane that takes this session up begins isolated. Its own
    /// entry says it where that reads. A session without an entry that
    /// reads begins isolated while some entry does not read, for that one
    /// may be its own; and every session while they cannot be listed at
    /// all. The user lifts it in the window.
    pub(crate) fn was_isolated(&self, session: &str) -> bool {
        let Some((entries, damaged)) = self.read() else {
            return true;
        };
        let mut own = entries
            .iter()
            .filter(|(_, known)| known.session == session)
            .peekable();
        if own.peek().is_none() {
            damaged
        } else {
            own.any(|(_, known)| known.isolated)
        }
    }

    /// The turn of a word of the user's about an isolation: taken where the
    /// word comes in, so that the later one holds.
    pub(crate) fn turn(&self) -> u64 {
        self.turns.fetch_add(1, Ordering::SeqCst)
    }

    /// Keeps the user's word that the pane of a session is isolated, or no
    /// longer. A session that is not remembered yet gets it with its entry.
    pub(crate) fn keep_isolation(&self, session: &str, isolated: bool, turn: u64) {
        let mut said = self.said();
        if said.get(session).is_some_and(|(later, _)| *later > turn) {
            return;
        }
        said.insert(session.to_owned(), (turn, isolated));
        let Some(store) = self.store() else {
            return;
        };
        for (id, known) in self.entries() {
            if known.session == session && known.isolated != isolated {
                let _ = store.put(KIND, &id, &Remembered { isolated, ..known });
            }
        }
    }

    /// The remembered sessions in the order of their names, each once.
    pub(crate) fn list(&self) -> Vec<HostSession> {
        let mut sessions: Vec<HostSession> = self
            .entries()
            .into_iter()
            .map(|(_, known)| HostSession {
                profile: known.profile,
                session: known.session,
            })
            .collect();
        sessions.sort_by(|a, b| (&a.session, &a.profile).cmp(&(&b.session, &b.profile)));
        sessions.dedup();
        sessions
    }

    /// Whether this session is remembered for this profile.
    pub(crate) fn knows(&self, profile: &str, session: &str) -> bool {
        self.entries()
            .iter()
            .any(|(_, known)| known.profile == profile && known.session == session)
    }

    /// Remembers a session of a profile. Remembering it twice changes
    /// nothing. A name that could not be a session of that profile is not
    /// written.
    pub(crate) fn remember(&self, profile: &str, session: &str) {
        let Some(store) = self.store() else {
            return;
        };
        let said = self.said();
        if !belongs(profile, session) || self.knows(profile, session) {
            return;
        }
        let Ok(id) = Store::new_id() else {
            return;
        };
        let entry = Remembered {
            profile: profile.to_owned(),
            session: session.to_owned(),
            isolated: said.get(session).is_some_and(|(_, isolated)| *isolated),
        };
        // A session that cannot be written down still runs: it is just
        // not opened again by the next run.
        let _ = store.put(KIND, &id, &entry);
    }

    /// Forgets a session: it is over. The entry keeps its place with a
    /// mark that says when it went.
    pub(crate) fn forget(&self, session: &str) {
        let Some(store) = self.store() else {
            return;
        };
        let mut said = self.said();
        said.remove(session);
        for (id, known) in self.entries() {
            if known.session == session {
                let _ = store.delete(KIND, &id);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PROFILE: &str = "0123456789abcdef0123456789abcdef";
    const OTHER: &str = "fedcba9876543210fedcba9876543210";

    fn opened() -> (tempfile::TempDir, HostSessions) {
        let directory = tempfile::tempdir().unwrap();
        let sessions = HostSessions::open(Some(directory.path()));
        (directory, sessions)
    }

    fn of(profile: &str, session: &str) -> HostSession {
        HostSession {
            profile: profile.to_owned(),
            session: session.to_owned(),
        }
    }

    #[test]
    fn a_new_name_says_whose_the_session_is_and_differs_every_time() {
        let first = new_name(PROFILE).unwrap();
        let second = new_name(PROFILE).unwrap();

        assert!(first.starts_with("mimir-01234567-"), "{first}");
        assert_eq!(first.len(), "mimir-01234567-".len() + 12);
        assert_ne!(first, second);
        assert!(belongs(PROFILE, &first));
        assert!(!belongs(OTHER, &first));
    }

    #[test]
    fn what_is_remembered_is_there_for_the_next_one_who_opens_the_data() {
        let (directory, sessions) = opened();
        let later = new_name(PROFILE).unwrap();
        let earlier = new_name(OTHER).unwrap();
        sessions.remember(PROFILE, &later);
        sessions.remember(OTHER, &earlier);
        // Twice is once.
        sessions.remember(PROFILE, &later);

        let again = HostSessions::open(Some(directory.path()));

        let mut expected = vec![of(PROFILE, &later), of(OTHER, &earlier)];
        expected.sort_by(|a, b| a.session.cmp(&b.session));
        assert_eq!(again.list(), expected);
        assert!(again.knows(PROFILE, &later));
        assert!(!again.knows(OTHER, &later), "a session has one profile");
    }

    #[test]
    fn a_forgotten_session_is_gone_and_leaves_a_mark() {
        let (directory, sessions) = opened();
        let name = new_name(PROFILE).unwrap();
        let stays = new_name(PROFILE).unwrap();
        sessions.remember(PROFILE, &name);
        sessions.remember(PROFILE, &stays);

        sessions.forget(&name);
        // Forgetting what is not there is nothing.
        sessions.forget(&name);
        sessions.forget("mimir-01234567-never");

        assert_eq!(sessions.list(), [of(PROFILE, &stays)]);
        assert!(!sessions.knows(PROFILE, &name));
        // The entry is not removed without a trace: its file is still
        // there and says when it went.
        let files = std::fs::read_dir(directory.path().join(KIND))
            .unwrap()
            .count();
        assert_eq!(files, 2);
        // Remembered again, it is there again.
        sessions.remember(PROFILE, &name);
        assert!(sessions.knows(PROFILE, &name));
    }

    /// Finding R8 of the seventh review: another run that takes the session
    /// up has to know that it was isolated. Fails if the word is not in the
    /// entry, or if of two words the earlier one can come last.
    #[test]
    fn an_isolation_is_kept_with_the_session_whoever_reads_it() {
        let (directory, sessions) = opened();
        let (early, late) = (new_name(PROFILE).unwrap(), new_name(PROFILE).unwrap());
        let another_run = || HostSessions::open(Some(directory.path()));
        // Isolated while the session is still on its way.
        sessions.keep_isolation(&early, true, sessions.turn());
        assert_eq!(sessions.list(), [], "no session is made up by it");
        sessions.remember(PROFILE, &early);
        assert!(another_run().hides(&early));

        sessions.remember(PROFILE, &late);
        assert!(!another_run().hides(&late));
        let (first, second) = (sessions.turn(), sessions.turn());
        sessions.keep_isolation(&late, true, second);
        sessions.keep_isolation(&late, false, first);
        assert!(another_run().hides(&late), "the later word holds");
        sessions.keep_isolation(&late, false, sessions.turn());
        assert!(!another_run().hides(&late));
        assert_eq!(another_run().list().len(), 2, "one entry each");

        // Entries that cannot be listed hide every session from clients.
        std::fs::remove_dir_all(directory.path().join(KIND)).unwrap();
        std::fs::write(directory.path().join(KIND), b"no directory").unwrap();
        assert!(another_run().hides(&late));
    }

    /// Finding C11 of the review of 24 December 2026: only a list that
    /// could not be read hid the sessions; one damaged entry was skipped,
    /// and with it the word that its session was isolated. Fails if
    /// `isolated` answers while an entry does not read, or if `was_isolated`
    /// takes a session without an entry for one nobody isolated.
    #[test]
    fn one_entry_that_does_not_read_hides_every_session_from_clients() {
        let (directory, sessions) = opened();
        let (kept, lost) = (new_name(PROFILE).unwrap(), new_name(PROFILE).unwrap());
        sessions.remember(PROFILE, &kept);
        sessions.remember(PROFILE, &lost);
        sessions.keep_isolation(&lost, true, sessions.turn());
        assert!(sessions.hides(&lost) && !sessions.hides(&kept));

        // Somebody damages the one entry that says "isolated".
        let entries = std::fs::read_dir(directory.path().join(KIND)).unwrap();
        let mut damaged = 0;
        for file in entries.map(|entry| entry.unwrap().path()) {
            if std::fs::read_to_string(&file).unwrap().contains(&lost) {
                std::fs::write(&file, "{").unwrap();
                damaged += 1;
            }
        }
        assert_eq!(damaged, 1);

        let again = HostSessions::open(Some(directory.path()));
        assert!(again.isolated().is_none(), "nobody can say which are not");
        assert!(again.hides(&lost) && again.hides(&kept));
        // For the user's own pane: the one nothing is known of begins
        // isolated, the one whose entry reads does as its entry says.
        assert!(again.was_isolated(&lost));
        assert!(!again.was_isolated(&kept));
        // A file that is none of Mimir's entries damages nothing.
        let (other, clean) = opened();
        clean.remember(PROFILE, &kept);
        std::fs::write(other.path().join(KIND).join("notes.json"), "{").unwrap();
        assert!(clean.isolated().is_some());
    }

    #[test]
    fn a_name_that_could_not_be_mimirs_is_neither_written_nor_handed_out() {
        let (directory, sessions) = opened();
        for wrong in [
            "",
            "work",
            "mimir-",
            "mimir-01234567",
            "mimir-01234567-",
            "mimir-76543210-0123456789ab",
            "mimir-01234567-with space",
            "mimir-01234567-a;b",
            "-mimir-01234567-0123456789ab",
        ] {
            sessions.remember(PROFILE, wrong);
            assert!(!sessions.knows(PROFILE, wrong), "{wrong:?}");
        }
        sessions.remember("not a profile", "mimir-not a pr-0123456789ab");
        assert_eq!(sessions.list(), []);

        // An entry that was put on the disk behind the core's back with
        // such a name is not handed out either.
        let store = Store::open(directory.path()).unwrap();
        let planted = Remembered {
            profile: PROFILE.to_owned(),
            session: "someone-elses-session".to_owned(),
            isolated: false,
        };
        store
            .put(KIND, &Store::new_id().unwrap(), &planted)
            .unwrap();
        assert_eq!(sessions.list(), []);
        assert!(!sessions.knows(PROFILE, "someone-elses-session"));
    }

    #[test]
    fn without_a_place_for_data_nothing_is_remembered_and_nothing_fails() {
        let sessions = HostSessions::open(None);
        let name = new_name(PROFILE).unwrap();

        sessions.remember(PROFILE, &name);
        sessions.forget(&name);

        assert_eq!(sessions.list(), []);
        assert!(!sessions.knows(PROFILE, &name));
    }
}
