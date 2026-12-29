//! An entry that is written whole and holds nowhere yet: the draft of a yes
//! of the user's (`docs/SPEC.md`, "Ein Ja schreibt nie an Ort und Stelle").
//!
//! The store takes no lock, and of two writers the one that renames last
//! wins. For most entries that is right. A yes must not win over a "no" that
//! came while it was written, so it is written in two steps: [`Store::prepare`]
//! puts the whole entry into a file of its own, among the notes
//! ([`HELD_KIND`]), and [`Store::put_in_place`] renames it over the entry.
//! Every "no" removes all of these files ([`Store::withdraw_prepared`]) before
//! it reads the entry it takes away. The file system lets only one of the two
//! happen: either the draft is gone and the rename finds nothing, or it was
//! renamed first and the "no" reads the new entry. No lock and no time decides
//! it, and a run that ends in between leaves the old entry or the new one.
//!
//! The name of a draft says which entry it is for and what stood there when it
//! was made: `<kind>.<id>.<digest>.<random>.yes`. No reader of entries looks at
//! a file with that ending.

use std::fs::DirBuilder;
use std::io;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};

use serde_json::Value;
use sha2::{Digest, Sha256};

use super::{
    decode, encode, hex_digit, is_id, is_kind, make_directory, read_bytes, sync_directory,
    write_new, OnDisk, Store, StoreError, MAX_ENTRY_BYTES,
};
use crate::seal::HELD_KIND;

/// The ending of a draft.
const READY_ENDING: &str = ".yes";
/// Characters of the digest of what stood in the place of the entry.
const DIGEST_LENGTH: usize = 16;

/// The draft of an entry.
#[derive(Debug)]
pub(crate) struct Prepared {
    kind: String,
    id: String,
    file: PathBuf,
    /// Where it goes.
    target: PathBuf,
    /// The digest of what stood there when it was made.
    over: String,
    /// `None`: the entry is to be deleted.
    value: Option<Value>,
}

impl Prepared {
    pub(crate) fn kind(&self) -> &str {
        &self.kind
    }

    pub(crate) fn id(&self) -> &str {
        &self.id
    }

    pub(crate) fn value(&self) -> Option<&Value> {
        self.value.as_ref()
    }
}

/// The digest of what stands in a file; zeros where there is none.
fn standing_in(file: &Path) -> Result<String, StoreError> {
    let bytes = read_bytes(file, MAX_ENTRY_BYTES).map_err(|cause| cause.at(file))?;
    let Some(bytes) = bytes else {
        return Ok("0".repeat(DIGEST_LENGTH));
    };
    let mut digest = String::with_capacity(DIGEST_LENGTH);
    for byte in Sha256::digest(&bytes).iter().take(DIGEST_LENGTH / 2) {
        digest.push(hex_digit(byte >> 4));
        digest.push(hex_digit(byte & 0x0f));
    }
    Ok(digest)
}

impl Store {
    fn drafts(&self) -> PathBuf {
        self.directory.join(HELD_KIND)
    }

    /// Writes the draft of an entry with this value, or of its deletion mark
    /// (`None`). It has the time of now and holds nowhere until
    /// [`Store::put_in_place`].
    pub(crate) fn prepare(
        &self,
        kind: &str,
        id: &str,
        value: Option<&Value>,
    ) -> Result<Prepared, StoreError> {
        let (_, target) = self.place(kind, id)?;
        let refused = |reason: &str| StoreError::InvalidValue {
            path: target.clone(),
            reason: reason.to_owned(),
        };
        if value.is_some_and(|value| !value.is_object()) {
            return Err(refused("it is not a JSON object"));
        }
        let now = (self.clock)();
        let bytes = encode(&OnDisk {
            id,
            modified: now,
            device: &self.device,
            deleted: value.is_none().then_some(now),
            value,
        })
        .map_err(refused)?;
        let over = standing_in(&target)?;
        let directory = self.drafts();
        make_directory(&directory)?;
        let random = Self::new_id()?;
        let file = directory.join(format!("{kind}.{id}.{over}.{random}{READY_ENDING}"));
        crate::writing::file(|| write_new(&file, &bytes)).map_err(|source| StoreError::Io {
            path: file.clone(),
            source,
        })?;
        Ok(Prepared {
            kind: kind.to_owned(),
            id: id.to_owned(),
            file,
            target,
            over,
            value: value.cloned(),
        })
    }

    /// Puts a draft in the place of its entry, in one step. `false`, and
    /// nothing is changed, if a "no" took it away, or if something else stands
    /// there than when it was made. The draft is gone afterwards in any case,
    /// as far as the disk lets it.
    pub(crate) fn put_in_place(&self, ready: &Prepared) -> Result<bool, StoreError> {
        let done = self.rename_draft(ready);
        if !matches!(done, Ok(true)) {
            self.forget_prepared(ready);
        }
        done
    }

    fn rename_draft(&self, ready: &Prepared) -> Result<bool, StoreError> {
        if standing_in(&ready.target)? != ready.over {
            return Ok(false);
        }
        let directory = self.kind_directory(&ready.kind)?;
        make_directory(&directory)?;
        // A draft that is gone is no write that failed.
        let renamed = crate::writing::file(|| match std::fs::rename(&ready.file, &ready.target) {
            Ok(()) => Ok(true),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
            Err(source) => Err(source),
        })
        .map_err(|source| StoreError::Io {
            path: ready.target.clone(),
            source,
        })?;
        if renamed {
            sync_directory(&directory);
        }
        Ok(renamed)
    }

    /// Removes a draft that came to nothing.
    pub(crate) fn forget_prepared(&self, ready: &Prepared) {
        let _ = std::fs::remove_file(&ready.file);
    }

    /// Removes every draft there is, of every window: from here on none of
    /// them can be put in its place. `false` if one may be left.
    pub(crate) fn withdraw_prepared(&self) -> bool {
        let found = match std::fs::read_dir(self.drafts()) {
            Ok(found) => found,
            Err(error) => return error.kind() == io::ErrorKind::NotFound,
        };
        let mut all = true;
        for item in found {
            let Ok(item) = item else {
                all = false;
                continue;
            };
            let name = item.file_name();
            if !name.as_encoded_bytes().ends_with(READY_ENDING.as_bytes()) {
                continue;
            }
            match std::fs::remove_file(item.path()) {
                Ok(()) => {}
                // It was put in its place, or another "no" was faster.
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(_) => all = false,
            }
        }
        all
    }

    /// Every draft that reads as one. Asked in the turn of all windows: then
    /// nobody is writing one, and they are what broken off runs left.
    pub(crate) fn prepared(&self) -> Vec<Prepared> {
        let Ok(found) = std::fs::read_dir(self.drafts()) else {
            return Vec::new();
        };
        let mut ready: Vec<Prepared> = found
            .filter_map(|item| self.read_draft(&item.ok()?.path()))
            .collect();
        ready.sort_by(|a, b| a.file.cmp(&b.file));
        ready
    }

    fn read_draft(&self, file: &Path) -> Option<Prepared> {
        let name = file.file_name()?.to_str()?.strip_suffix(READY_ENDING)?;
        let mut parts = name.split('.');
        let (kind, id) = (parts.next()?, parts.next()?);
        let (over, random) = (parts.next()?, parts.next()?);
        let is_whole = parts.next().is_none()
            && is_kind(kind)
            && is_id(id)
            && is_id(random)
            && over.len() == DIGEST_LENGTH;
        if !is_whole {
            return None;
        }
        let bytes = read_bytes(file, MAX_ENTRY_BYTES).ok()??;
        let raw = decode(&bytes, id).ok()?;
        let (_, target) = self.place(kind, id).ok()?;
        Some(Prepared {
            kind: kind.to_owned(),
            id: id.to_owned(),
            file: file.to_owned(),
            target,
            over: over.to_owned(),
            value: raw.value,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const KIND: &str = "approval_rule";
    const ID: &str = "aa11aa11aa11aa11aa11aa11aa11aa11";

    fn store() -> (tempfile::TempDir, Store) {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(directory.path()).unwrap();
        (directory, store)
    }

    fn stands(store: &Store) -> Option<Value> {
        store.get::<Value>(KIND, ID).unwrap()?.value
    }

    /// Fails if a draft is an entry before it was put in its place, or if it is
    /// left behind afterwards.
    #[test]
    fn a_draft_holds_only_once_it_is_in_its_place() {
        let (_directory, store) = store();
        let ready = store
            .prepare(KIND, ID, Some(&json!({"tool": "a"})))
            .unwrap();
        assert_eq!(stands(&store), None);
        assert!(store.list::<Value>(HELD_KIND).unwrap().entries.is_empty());
        assert!(store.put_in_place(&ready).unwrap());
        assert_eq!(stands(&store), Some(json!({"tool": "a"})));
        assert!(store.prepared().is_empty());

        // And its end in the same way.
        let ready = store.prepare(KIND, ID, None).unwrap();
        assert!(stands(&store).is_some());
        assert!(store.put_in_place(&ready).unwrap());
        assert_eq!(stands(&store), None);
    }

    /// Fails if a draft that a "no" took away is put in its place all the same,
    /// or if taking it away touches anything else among the notes.
    #[test]
    fn a_draft_that_was_taken_away_is_put_nowhere() {
        let (_directory, store) = store();
        store.put(KIND, ID, &json!({"tool": "old"})).unwrap();
        let note = json!({"kind": "x", "entry": "y"});
        store.put(HELD_KIND, ID, &note).unwrap();
        let ready = store
            .prepare(KIND, ID, Some(&json!({"tool": "new"})))
            .unwrap();
        assert!(store.withdraw_prepared());
        assert!(!store.put_in_place(&ready).unwrap());
        assert_eq!(stands(&store), Some(json!({"tool": "old"})));
        assert_eq!(store.list::<Value>(HELD_KIND).unwrap().entries.len(), 1);
    }

    /// Fails if a draft goes over an entry that is another one by now.
    #[test]
    fn a_draft_goes_only_over_what_stood_there() {
        let (_directory, store) = store();
        store.put(KIND, ID, &json!({"tool": "old"})).unwrap();
        let ready = store
            .prepare(KIND, ID, Some(&json!({"tool": "new"})))
            .unwrap();
        store.put(KIND, ID, &json!({"tool": "less"})).unwrap();
        assert!(!store.put_in_place(&ready).unwrap());
        assert_eq!(stands(&store), Some(json!({"tool": "less"})));
        assert!(store.prepared().is_empty(), "nothing is left of it");
    }

    /// Fails if what a broken off run left does not read back as it was
    /// written.
    #[test]
    fn a_draft_reads_back_with_what_it_is_for() {
        let (directory, store) = store();
        let value = json!({"tool": "a"});
        drop(store.prepare(KIND, ID, Some(&value)).unwrap());
        std::fs::write(directory.path().join(HELD_KIND).join("odd.yes"), b"x").unwrap();
        let found = store.prepared();
        let [ready] = found.as_slice() else {
            panic!("{found:?}");
        };
        assert_eq!((ready.kind(), ready.id()), (KIND, ID));
        assert_eq!(ready.value(), Some(&value));
        assert!(store.put_in_place(ready).unwrap());
        assert_eq!(stands(&store), Some(value));
    }
}
