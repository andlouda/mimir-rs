//! The entries of the open sessions, as the window reads them back
//! (`docs/SPEC.md`, "Was Mimir sich über einen Neustart merkt, und wo").
//!
//! The window writes them (`mimir_ui::session_list`) and brings the panes
//! back from them. An entry that says "not isolated" gives clients a right,
//! so its kind is one of those no other crate reads as it stands on the
//! disk ([`crate::store::PlainKind`]): this is the one reader of it for
//! the window. What it gives is checked for its form, not for its seal.
//! **`isolated: false` is a claim of the file**: a pane that comes back for
//! such an entry is held by the gate until the seal says the same
//! (`crate::access::Gate::hold_pane`); `true` holds without one.

use serde::{Deserialize, Serialize};

use crate::pane_name::is_refused;
use crate::seal::SESSION_KIND;
use crate::store::{Store, StoreError};

/// One entry of the list, as it is on disk. A field more or less makes the
/// entry one that is not used.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OpenSession {
    /// The id of the SSH profile of the host; `None` for a session on this
    /// machine.
    pub profile: Option<String>,
    /// The name of the tmux session.
    pub session: String,
    /// Whether its pane is isolated, or was when it went.
    pub isolated: bool,
    /// Where the shell of a session on this machine works, as far as it
    /// is known: the path, never anything in it. A session on a host has
    /// none, and an entry written before 22 December 2026 has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub directory: Option<String>,
}

/// The most bytes of a directory that is kept, as the core tells one.
pub const MAX_DIRECTORY_BYTES: usize = 4096;
/// The most characters a session or a profile id read from the disk may
/// have. Mimir's own are far shorter; anything longer is not one of them.
const MAX_KEY_CHARS: usize = 256;

/// Whether a directory can be one the core told: an absolute path of at
/// most [`MAX_DIRECTORY_BYTES`] without control characters. What is read
/// from the disk is data; any other is not used.
pub fn is_sound_directory(directory: &str) -> bool {
    directory.starts_with('/')
        && directory.len() <= MAX_DIRECTORY_BYTES
        && !directory.chars().any(char::is_control)
}

/// Whether a session can be named by these: a session and, if there is
/// one, a profile id that are not empty, not too long and free of
/// characters a name refuses.
pub fn is_sound_key(profile: Option<&str>, session: &str) -> bool {
    let sound = |text: &str| {
        !text.is_empty() && text.chars().count() <= MAX_KEY_CHARS && !text.chars().any(is_refused)
    };
    sound(session) && profile.is_none_or(sound)
}

impl OpenSession {
    /// Whether the entry can be one of Mimir's: the same rules as the key
    /// of a pane's name, and a directory only on this machine and only one
    /// the core could have told.
    pub fn is_sound(&self) -> bool {
        let directory = match (&self.profile, &self.directory) {
            (_, None) => true,
            (None, Some(directory)) => is_sound_directory(directory),
            (Some(_), Some(_)) => false,
        };
        directory && is_sound_key(self.profile.as_deref(), &self.session)
    }
}

/// The files of entries Mimir wrote and that do not say any more what they
/// remember: damaged, or of a session that cannot be. The window says so; a
/// session of theirs that still runs begins isolated, like every one the list
/// does not name (survey of 26 December 2026, S1 5: it was gone from the list
/// without a word).
pub fn unreadable(store: &Store) -> Result<Vec<std::path::PathBuf>, StoreError> {
    let listing = store.list::<OpenSession>(SESSION_KIND)?;
    let kept = store.directory().join(SESSION_KIND);
    let damaged = listing.damaged.iter().filter_map(|damaged| {
        // A file whose name is no id is none that Mimir wrote.
        let id = damaged.file.file_stem()?.to_str()?;
        crate::audit::is_profile_id(id).then(|| damaged.file.clone())
    });
    let unsound = listing
        .live()
        .filter(|entry| entry.device == store.device())
        .filter(|entry| entry.value.as_ref().is_none_or(|value| !value.is_sound()))
        .map(|entry| kept.join(format!("{}.json", entry.id)));
    Ok(damaged.chain(unsound).collect())
}

/// The live, sound entries of this device, with their ids and when they
/// were last changed.
pub fn of_this_device(store: &Store) -> Result<Vec<(String, u64, OpenSession)>, StoreError> {
    let listing = store.list::<OpenSession>(SESSION_KIND)?;
    Ok(listing
        .live()
        .filter(|entry| entry.device == store.device())
        .filter_map(|entry| {
            let value = entry.value.as_ref().filter(|value| value.is_sound())?;
            Some((entry.id.clone(), entry.modified, value.clone()))
        })
        .collect())
}
