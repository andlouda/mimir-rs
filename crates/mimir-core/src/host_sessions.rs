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
//! Without a place for its data the core remembers nothing and says so to
//! nobody: sessions work all the same, they are just not opened again.

use std::path::Path;
use std::sync::Arc;

use mimir_proto::HostSession;
use serde::{Deserialize, Serialize};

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
}

/// The remembered sessions, or nothing if the core has no place for them.
#[derive(Clone)]
pub(crate) struct HostSessions {
    store: Option<Arc<Store>>,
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
    pub(crate) fn open(data: Option<&Path>) -> Self {
        let store = data
            .and_then(|directory| Store::open(directory).ok())
            .map(Arc::new);
        Self { store }
    }

    /// The entries that are not deleted and that the core would have
    /// written, with their ids.
    fn entries(&self) -> Vec<(String, HostSession)> {
        let Some(store) = &self.store else {
            return Vec::new();
        };
        let Ok(listing) = store.list::<Remembered>(KIND) else {
            return Vec::new();
        };
        listing
            .live()
            .filter_map(|entry| {
                let value = entry.value.as_ref()?;
                belongs(&value.profile, &value.session).then(|| {
                    let session = HostSession {
                        profile: value.profile.clone(),
                        session: value.session.clone(),
                    };
                    (entry.id.clone(), session)
                })
            })
            .collect()
    }

    /// The remembered sessions in the order of their names, each once.
    pub(crate) fn list(&self) -> Vec<HostSession> {
        let mut sessions: Vec<HostSession> = self
            .entries()
            .into_iter()
            .map(|(_, session)| session)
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
        let Some(store) = &self.store else {
            return;
        };
        if !belongs(profile, session) || self.knows(profile, session) {
            return;
        }
        let Ok(id) = Store::new_id() else {
            return;
        };
        let entry = Remembered {
            profile: profile.to_owned(),
            session: session.to_owned(),
        };
        // A session that cannot be written down still runs: it is just
        // not opened again by the next run.
        let _ = store.put(KIND, &id, &entry);
    }

    /// Forgets a session: it is over. The entry keeps its place with a
    /// mark that says when it went.
    pub(crate) fn forget(&self, session: &str) {
        let Some(store) = &self.store else {
            return;
        };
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
