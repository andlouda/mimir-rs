//! What the user wrote or confirmed in the window, where there is no vault
//! (`docs/SPEC.md`, "Ohne Tresor"; finding R3, part c, of the seventh
//! review).
//!
//! Without a vault nothing is sealed, and an entry that gives a right used to
//! count as it was stored: a program of the user's, an agent among them,
//! wrote itself a rule and had the right at once. Now such an entry counts
//! only if there is a note here of exactly its content. The window's writes
//! leave one, and so does the user's yes on the page "AI"; a note is asked
//! for once per change of an entry and stays over a restart.
//!
//! # What this is worth
//!
//! **It is no seal.** There is no secret here, so whoever may write Mimir's
//! directory and knows this form can write the note as well. It stops what
//! only writes an entry (a script, an agent that found the rules), and it
//! shows it to the user. Against somebody who means it only a vault helps,
//! and the page says so, with the way to one.
//!
//! **Copies.** A note counts only if this device wrote it (finding C12 of
//! the review of 24 December 2026): entries copied here from another device
//! with their notes wait, like any entry nobody here said yes to. What that
//! cannot tell is a copy of the whole data directory, for the id of the
//! device lies in it and comes along: such a copy is this device, as far as
//! any file says.
//!
//! Notes are read from the disk at every look, one small file for one entry,
//! so that two windows without a vault know of each other's.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

use super::{message, sealed_content};
use crate::store::Store;

/// The kind of the notes.
pub const KNOWN_KIND: &str = "known_entry";

/// Characters of an id of the store.
const ID_LENGTH: usize = 32;

/// A note: which entry, and the digest of what it said.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Known {
    pub(super) kind: String,
    pub(super) entry: String,
    digest: String,
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// The note of an entry has one place, found without a listing: its id is
/// made of the kind and the id of the entry.
fn place(kind: &str, id: &str) -> String {
    let mut place = hex(&Sha256::digest(message(kind, id, &Value::Null)));
    place.truncate(ID_LENGTH);
    place
}

/// The note of this content: of the part a seal would be made over.
pub(super) fn note(kind: &str, id: &str, content: &Value) -> Known {
    let content = sealed_content(kind, content);
    Known {
        kind: kind.to_owned(),
        entry: id.to_owned(),
        digest: hex(&Sha256::digest(message(kind, id, &content))),
    }
}

/// Whether the user wrote or confirmed exactly this. Not where the note
/// cannot be read.
pub(super) fn is_known(store: &Store, kind: &str, id: &str, content: &Value) -> bool {
    matches!(
        store.get::<Known>(KNOWN_KIND, &place(kind, id)),
        Ok(Some(entry)) if entry.device == store.device()
            && entry.value.as_ref() == Some(&note(kind, id, content))
    )
}

/// The user wrote or confirmed this content of the entry, or (`None`) took
/// the entry away. `false` if that could not be kept.
pub(super) fn keep(store: &Store, kind: &str, id: &str, content: Option<&Value>) -> bool {
    let place = place(kind, id);
    match content {
        Some(content) => {
            is_known(store, kind, id, content)
                || store
                    .put(KNOWN_KIND, &place, &note(kind, id, content))
                    .is_ok()
        }
        None => store.delete(KNOWN_KIND, &place).is_ok(),
    }
}

/// The one note that is about no entry: what exists was taken over once
/// (`super::taken_over`). It stands for good, so that the store always
/// knows of a note from then on, whatever becomes of the others.
const FIRST_START: (&str, &str) = ("first_start", "taken_over");

/// Leaves the note of the first start. `false` if it could not be kept.
pub(super) fn keep_first_start(store: &Store) -> bool {
    let (kind, entry) = FIRST_START;
    let note = Known {
        kind: kind.to_owned(),
        entry: entry.to_owned(),
        digest: String::new(),
    };
    store.put(KNOWN_KIND, &place(kind, entry), &note).is_ok()
}

#[cfg(test)]
mod tests {
    use super::super::*;
    use super::*;

    const RULE: &str = crate::access::RULE_KIND;
    const ID: &str = "aa11aa11aa11aa11aa11aa11aa11aa11";
    const PLANTED: &str = "bb11bb11bb11bb11bb11bb11bb11bb11";

    /// A start without a vault, on this store.
    fn start(store: &Arc<Store>) -> Seals {
        let seals = Seals::new(MemorySeals::not_set_up());
        seals.load_held(store, false);
        seals
    }

    fn counts(seals: &Seals, store: &Store, kind: &str, id: &str) -> bool {
        let read = seals.reading().entry(store, kind, id);
        read.unwrap().expect("there").counts()
    }

    /// Before, every entry counted as it was stored. Fails if `counts` does
    /// not ask for the note, or if the note is not kept over a restart.
    #[test]
    fn without_a_vault_an_entry_counts_once_the_user_wrote_or_confirmed_it() {
        let directory = tempfile::tempdir().unwrap();
        let store = Arc::new(Store::open(directory.path()).unwrap());
        let rule = serde_json::json!({"tool": "focus_pane"});
        let seals = start(&store);
        assert_eq!(seals.state(), SealState::NoVault);
        for id in [ID, PLANTED] {
            store.put(RULE, id, &rule).unwrap();
        }
        assert!(seals.seal_written(RULE, ID, &rule));
        assert!(counts(&seals, &store, RULE, ID));
        assert!(!counts(&seals, &store, RULE, PLANTED));

        // Not asked again at the next start, nor in another window.
        let next = start(&store);
        assert!(counts(&next, &store, RULE, ID));
        assert!(!counts(&next, &store, RULE, PLANTED));
        // The user's yes on the page.
        assert!(next.seal_written(RULE, PLANTED, &rule));
        assert!(counts(&seals, &store, RULE, PLANTED));

        // Changed by hand it waits once more, and so does one that was
        // taken away and put back.
        let wider = serde_json::json!({"tool": "write_text"});
        store.put(RULE, ID, &wider).unwrap();
        assert!(!counts(&next, &store, RULE, ID));
        assert!(next.unseal(RULE, PLANTED));
        assert!(!counts(&next, &store, RULE, PLANTED));
    }

    /// What the window writes from its own state goes by the rule of the
    /// seals: a change over an entry that waits is no word for the rest of
    /// it.
    #[test]
    fn a_write_of_the_window_makes_no_planted_entry_known() {
        let directory = tempfile::tempdir().unwrap();
        let store = Arc::new(Store::open(directory.path()).unwrap());
        let seals = start(&store);
        let write = |id: &str, before: Option<&Value>, after: &Value| {
            store.put(SESSION_KIND, id, after).unwrap();
            seals.after_write(&store, SESSION_KIND, id, before, Some(after), true, false);
            counts(&seals, &store, SESSION_KIND, id)
        };
        let at = |session: &str| serde_json::json!({"isolated": false, "session": session});
        assert!(write(ID, None, &at("a")));
        assert!(write(ID, Some(&at("a")), &at("b")));
        store.put(SESSION_KIND, PLANTED, &at("c")).unwrap();
        assert!(!write(PLANTED, Some(&at("c")), &at("d")));
    }

    /// Finding C12 of the review of 24 December 2026: the header said that
    /// a copy is stopped, and nothing compared the device. Fails if
    /// `is_known` takes a note another device wrote: rules copied here with
    /// their notes counted at once.
    #[test]
    fn a_note_another_device_wrote_makes_nothing_known() {
        let (there, here) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let other = Arc::new(Store::open(there.path()).unwrap());
        let rule = serde_json::json!({"tool": "focus_pane"});
        other.put(RULE, ID, &rule).unwrap();
        let seals = start(&other);
        assert!(seals.seal_written(RULE, ID, &rule));
        assert!(counts(&seals, &other, RULE, ID));

        // The rules and the notes are copied to this device, file by file.
        let store = Arc::new(Store::open(here.path()).unwrap());
        assert_ne!(store.device(), other.device());
        for kind in [RULE, KNOWN_KIND] {
            std::fs::create_dir_all(here.path().join(kind)).unwrap();
            for file in std::fs::read_dir(there.path().join(kind)).unwrap() {
                let file = file.unwrap();
                std::fs::copy(file.path(), here.path().join(kind).join(file.file_name())).unwrap();
            }
        }
        let seals = start(&store);
        assert!(!counts(&seals, &store, RULE, ID), "nobody here said yes");
        // The user's yes on this device is one.
        assert!(seals.seal_written(RULE, ID, &rule));
        assert!(counts(&seals, &store, RULE, ID));
    }

    /// What only makes Mimir stricter holds as before, whoever wrote it.
    #[test]
    fn a_pattern_needs_no_note() {
        let directory = tempfile::tempdir().unwrap();
        let store = Arc::new(Store::open(directory.path()).unwrap());
        let pattern = serde_json::json!({"words": ["rm", "-rf"]});
        store.put(PATTERN_KIND, ID, &pattern).unwrap();
        assert!(counts(&start(&store), &store, PATTERN_KIND, ID));
    }
}
