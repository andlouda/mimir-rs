//! The store that keeps Mimir's data as single entries on disk.
//!
//! SSH profiles, settings, approval rules, notes and the list of open
//! sessions are kept as one small file per entry, not as one large file that
//! is overwritten as a whole. Every entry has a stable, random id, the time
//! of its last change and the id of the device that changed it last.
//! Deleting leaves a mark with a time instead of removing the entry without
//! a trace. This is only the local shape that a later sync between devices
//! can build on: there is no network code here, no encryption and no
//! account.
//!
//! **Secrets never go into entries.** The store cannot tell a secret from
//! any other text, so this is the duty of the caller: passwords, passphrases
//! and keys go through the interface for secrets, and an entry names at most
//! where a secret is kept.
//!
//! On disk:
//!
//! ```text
//! <directory>/device              the id of this device and a line break
//! <directory>/<kind>/<id>.json    one entry
//! ```
//!
//! ```text
//! {
//!   "id": "5f0c2a9e7b3d41c8a6e2f90b1d47c3aa",
//!   "modified": 1797681234567,
//!   "device": "c41d8e0f6a2b4937b5d1e8f20a6c9b34",
//!   "deleted": null,
//!   "value": {
//!     "host": "pi.example",
//!     "name": "pi",
//!     "port": 22
//!   }
//! }
//! ```
//!
//! The value is a JSON object; in which order its fields are written is up
//! to the JSON library. A deleted entry has the time in `deleted` and `null`
//! as its value. A file with any other field, without one of the five, with
//! another id inside than in its name or with more than 1 MiB is damaged: it
//! is reported and not used.
//!
//! The store keeps nothing in memory but its directory and the id of the
//! device: every call reads the disk, so that what another window, or later
//! a sync, writes into the same directory is seen. It takes no lock either.
//! A write goes into a file beside the target first and then over it, so a
//! file is always one whole entry; of two writers at the same time the one
//! that renames last wins. What must not win over a later word of the user's
//! goes in two steps instead (`prepared`).
//!
//! Kinds and ids become names of directories and files. Nothing but the
//! check in this module stands between such a string and the file system,
//! so it is made before any path is built.

use std::fmt;
use std::fs::{DirBuilder, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::de::DeserializeOwned;
use serde::Serialize;
use serde_json::Value;

mod prepared;

pub(crate) use prepared::Prepared;

/// The largest file that is read as an entry, and the largest that is
/// written.
const MAX_ENTRY_BYTES: u64 = 1 << 20;
/// The most files with the ending of an entry that one listing looks at.
const MAX_LISTED_FILES: usize = 1_000_000;
/// The most bytes that one listing reads in all.
const MAX_LISTED_BYTES: u64 = 256 << 20;
/// How long a deletion mark is kept at least ([`Store::purge_marks`]): half
/// a year, in milliseconds. A device that was away for longer than that will
/// have to be set up anew by a later sync, not merged.
pub const MARK_AGE_MS: u64 = 182 * 24 * 60 * 60 * 1000;
/// The file with the id of this device; for that reason no name of a kind.
const DEVICE_FILE: &str = "device";
/// An id and a line break.
const DEVICE_BYTES: u64 = 33;
/// The ending of the file of an entry.
const ENTRY_ENDING: &str = ".json";
/// Characters of an id: 128 bits as hex.
const ID_LENGTH: usize = 32;
const MAX_KIND_LENGTH: usize = 32;

/// One entry as it is on disk and in memory.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry<T> {
    /// 32 lowercase hex characters; the same for the whole life of the
    /// entry.
    pub id: String,
    /// Milliseconds since the Unix epoch, when it was last changed.
    pub modified: u64,
    /// The id of the device that changed it last.
    pub device: String,
    /// When it was deleted; then `value` is `None`.
    pub deleted: Option<u64>,
    /// What the entry holds; `None` exactly if it is deleted.
    pub value: Option<T>,
}

/// Every entry of a kind, and the files that are no entries though they
/// should be.
#[derive(Debug, Clone, PartialEq)]
pub struct Listing<T> {
    /// In the order of their ids, deleted ones included.
    pub entries: Vec<Entry<T>>,
    /// In the order of their names.
    pub damaged: Vec<Damaged>,
}

/// A file that could not be read as an entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Damaged {
    pub file: PathBuf,
    /// Why; never anything that is in the file.
    pub reason: String,
}

impl<T> Listing<T> {
    /// The entries that are not deleted.
    pub fn live(&self) -> impl Iterator<Item = &Entry<T>> {
        self.entries.iter().filter(|entry| entry.deleted.is_none())
    }
}

/// Why the store did not do what it was asked. The messages name the path,
/// never what is in a file.
#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error(
        "a kind is a lowercase letter and up to 31 more of a-z, 0-9 and _, and it is not `device`"
    )]
    InvalidKind,
    #[error("an id is 32 characters of 0-9 and a-f")]
    InvalidId,
    #[error("{path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
    #[error("{path} is damaged: {reason}")]
    Damaged { path: PathBuf, reason: String },
    /// The value given to `put` cannot be an entry.
    #[error("{path}: the value cannot be kept: {reason}")]
    InvalidValue { path: PathBuf, reason: String },
    #[error("the system gave no random bytes")]
    Random,
}

/// A kind whose entries give no right and hide nothing: the only ones
/// another crate reads as they stand on the disk (finding P13 of the fifth
/// review). There is no way to make one but the constants here, and a test
/// below holds them apart from every kind that carries a seal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlainKind(&'static str);

impl PlainKind {
    /// The names of panes (`mimir_ui::pane_names`).
    pub const PANE_NAME: Self = Self("pane_name");
    /// The folders of the sidebar (`mimir_ui::pane_folders`).
    pub const FOLDER: Self = Self("folder");
    /// Which pane is in which folder.
    pub const PANE_FOLDER: Self = Self("pane_folder");

    /// The name of the kind, as the directory of its entries has it.
    pub const fn name(self) -> &'static str {
        self.0
    }
}

/// The raw look at a store for the tests under `crates/*/tests`, which are
/// crates of their own. No production code names it: a test in this file
/// reads the sources.
pub mod testing {
    use super::{DeserializeOwned, Entry, Listing, Store, StoreError};

    /// Every entry of any kind as it stands on the disk, with no look at a
    /// seal.
    pub trait RawStore {
        fn raw_get<T: DeserializeOwned>(
            &self,
            kind: &str,
            id: &str,
        ) -> Result<Option<Entry<T>>, StoreError>;

        fn raw_list<T: DeserializeOwned>(&self, kind: &str) -> Result<Listing<T>, StoreError>;
    }

    impl RawStore for Store {
        fn raw_get<T: DeserializeOwned>(
            &self,
            kind: &str,
            id: &str,
        ) -> Result<Option<Entry<T>>, StoreError> {
            self.get(kind, id)
        }

        fn raw_list<T: DeserializeOwned>(&self, kind: &str) -> Result<Listing<T>, StoreError> {
            self.list(kind)
        }
    }
}

/// The entries in one directory. Cheap to open; several may be open on the
/// same directory, in this program or in others.
pub struct Store {
    /// Absolute, so that the store stays where it is when the program
    /// changes its working directory.
    directory: PathBuf,
    device: String,
    clock: Box<dyn Fn() -> u64 + Send + Sync>,
}

impl fmt::Debug for Store {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Store")
            .field("directory", &self.directory)
            .field("device", &self.device)
            .finish_non_exhaustive()
    }
}

impl Store {
    /// Opens the store in `directory`, creating it (mode 0700) if needed.
    /// The first time it also makes the id of this device and keeps it in
    /// the directory.
    ///
    /// The directory is for its owner alone: one that is there already and
    /// open to others is closed to them, one that belongs to another user is
    /// refused. A device file that does not hold an id is an error and is
    /// left as it is.
    pub fn open(directory: &Path) -> Result<Self, StoreError> {
        Self::open_with_clock(directory, system_clock)
    }

    /// The same with a clock of the caller's, for tests. The clock gives
    /// milliseconds since the Unix epoch.
    pub fn open_with_clock(
        directory: &Path,
        clock: impl Fn() -> u64 + Send + Sync + 'static,
    ) -> Result<Self, StoreError> {
        let directory = std::path::absolute(directory).map_err(|source| StoreError::Io {
            path: directory.to_owned(),
            source,
        })?;
        own_directory(&directory, false).map_err(|source| StoreError::Io {
            path: directory.clone(),
            source,
        })?;
        let device = device_id(&directory)?;
        Ok(Self {
            directory,
            device,
            clock: Box::new(clock),
        })
    }

    /// The id of this device, as read when the store was opened.
    pub fn device(&self) -> &str {
        &self.device
    }

    /// The directory of the store, absolute.
    pub fn directory(&self) -> &Path {
        &self.directory
    }

    /// The file that holds the id of the device in a store's directory:
    /// for the words about one that does not open (`crate::data_place`).
    pub fn device_file(directory: &Path) -> PathBuf {
        directory.join(DEVICE_FILE)
    }

    /// A new random id: 128 bits from the system's random source, as hex.
    ///
    /// Fails if the system gives none; nothing predictable takes its place.
    pub fn new_id() -> Result<String, StoreError> {
        let mut bytes = [0u8; ID_LENGTH / 2];
        File::open("/dev/urandom")
            .and_then(|mut source| source.read_exact(&mut bytes))
            .map_err(|_| StoreError::Random)?;
        let mut id = String::with_capacity(ID_LENGTH);
        for byte in bytes {
            id.push(hex_digit(byte >> 4));
            id.push(hex_digit(byte & 0x0f));
        }
        Ok(id)
    }

    /// Writes an entry: creates it or replaces its value. Returns it as
    /// written.
    ///
    /// The entry gets the time of now and the id of this device. An entry
    /// that was deleted is live again. The value has to be a JSON object
    /// when written, and the whole entry at most 1 MiB; anything else is
    /// refused and nothing is written.
    pub fn put<T: Serialize + Clone>(
        &self,
        kind: &str,
        id: &str,
        value: &T,
    ) -> Result<Entry<T>, StoreError> {
        let (directory, file) = self.place(kind, id)?;
        let refused = |reason: &str| StoreError::InvalidValue {
            path: file.clone(),
            reason: reason.to_owned(),
        };
        let json =
            serde_json::to_value(value).map_err(|_| refused("it cannot be written as JSON"))?;
        // Also keeps out a value that is written as `null`, which on disk
        // is the sign of a deleted entry.
        if !json.is_object() {
            return Err(refused("it is not a JSON object"));
        }
        let modified = (self.clock)();
        let bytes = encode(&OnDisk {
            id,
            modified,
            device: &self.device,
            deleted: None,
            value: Some(&json),
        })
        .map_err(refused)?;
        replace(&directory, &file, &bytes)?;
        Ok(Entry {
            id: id.to_owned(),
            modified,
            device: self.device.clone(),
            deleted: None,
            value: Some(value.clone()),
        })
    }

    /// Marks an entry as deleted and drops its value.
    ///
    /// Returns `true` if this call wrote the mark: the entry was there and
    /// not deleted. The mark has the time of now, as `deleted` and as
    /// `modified`, and the id of this device. A damaged file with the name
    /// of the entry counts as an entry here: the mark takes its place.
    ///
    /// Returns `false` and writes nothing if the entry was deleted already
    /// (the first mark stays, with its time and its device) or was never
    /// there (no mark is made for it).
    pub fn delete(&self, kind: &str, id: &str) -> Result<bool, StoreError> {
        let (directory, file) = self.place(kind, id)?;
        match read_bytes(&file, MAX_ENTRY_BYTES) {
            Ok(None) => return Ok(false),
            Ok(Some(bytes)) => {
                if decode(&bytes, id).is_ok_and(|entry| entry.deleted.is_some()) {
                    return Ok(false);
                }
            }
            Err(Unreadable::Damaged(_)) => {}
            Err(cause @ Unreadable::Io(_)) => return Err(cause.at(&file)),
        }
        self.mark_deleted(&directory, &file, id)?;
        Ok(true)
    }

    /// Marks an entry as deleted whose file cannot be read: the user saw
    /// that on the page "AI" and wants it gone ([`Store::delete`] refuses
    /// then, for it cannot say what it would delete). The mark takes the
    /// place of the file, and of an empty directory with its name. One with
    /// something in it stays, and the error says so.
    pub(crate) fn delete_unread(&self, kind: &str, id: &str) -> Result<(), StoreError> {
        let (directory, file) = self.place(kind, id)?;
        if std::fs::symlink_metadata(&file).is_ok_and(|what| what.is_dir()) {
            std::fs::remove_dir(&file).map_err(|source| StoreError::Io {
                path: file.clone(),
                source,
            })?;
        }
        self.mark_deleted(&directory, &file, id)
    }

    /// Takes the file of an entry away and leaves no mark: what it said does
    /// not hold any more, and saying so must work on a disk that is full,
    /// where neither a new value nor a mark can be written. For an entry
    /// that is about other entries of its kind, never for data of the
    /// user's. One that is not there is gone already.
    pub(crate) fn withdraw(&self, kind: &str, id: &str) -> Result<(), StoreError> {
        let (directory, file) = self.place(kind, id)?;
        match std::fs::remove_file(&file) {
            Ok(()) => {
                sync_directory(&directory);
                Ok(())
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(source) => Err(StoreError::Io { path: file, source }),
        }
    }

    /// Whether anything of this kind was ever begun here: its directory is
    /// there, with or without an entry in it. `true` where that cannot be
    /// told.
    pub(crate) fn has_kind(&self, kind: &str) -> bool {
        let looked = self.kind_directory(kind).map(std::fs::symlink_metadata);
        !matches!(looked, Ok(Err(error)) if error.kind() == io::ErrorKind::NotFound)
    }

    /// Writes the mark of a deletion in the place of this file.
    fn mark_deleted(&self, directory: &Path, file: &Path, id: &str) -> Result<(), StoreError> {
        let now = (self.clock)();
        let bytes = encode(&OnDisk {
            id,
            modified: now,
            device: &self.device,
            deleted: Some(now),
            value: None,
        })
        .map_err(|reason| StoreError::InvalidValue {
            path: file.to_owned(),
            reason: reason.to_owned(),
        })?;
        replace(directory, file, &bytes)
    }

    /// Reads one entry. `None` if there is none with this id; a deleted one
    /// is returned with its mark and without a value. A file that is no
    /// entry, or whose value is not a `T`, is `StoreError::Damaged`.
    ///
    /// Only for this crate: a kind that gives a right is read with its seal
    /// ([`crate::seal::Reading`]). Another crate reads through
    /// [`Store::get_plain`] or a reader of the kind.
    pub(crate) fn get<T: DeserializeOwned>(
        &self,
        kind: &str,
        id: &str,
    ) -> Result<Option<Entry<T>>, StoreError> {
        let (_, file) = self.place(kind, id)?;
        let Some(bytes) = read_bytes(&file, MAX_ENTRY_BYTES).map_err(|cause| cause.at(&file))?
        else {
            return Ok(None);
        };
        match decode(&bytes, id).and_then(|raw| typed(id, raw)) {
            Ok(entry) => Ok(Some(entry)),
            Err(reason) => Err(StoreError::Damaged { path: file, reason }),
        }
    }

    /// Every entry of a kind, deleted ones included, in a stable order (by
    /// id), and the files that could not be read as entries, each with why.
    /// One damaged file does not hide the others.
    ///
    /// Files that do not end in `.json` are not looked at; that includes
    /// what an interrupted write left behind. A kind nobody wrote yet is an
    /// empty listing. A directory with more files or more bytes than a
    /// listing may take is an error, not a part of the truth.
    ///
    /// Only for this crate, as [`Store::get`].
    pub(crate) fn list<T: DeserializeOwned>(&self, kind: &str) -> Result<Listing<T>, StoreError> {
        listing_of(self.kind_directory(kind)?)
    }

    /// [`Store::get`] for a kind that gives no right.
    pub fn get_plain<T: DeserializeOwned>(
        &self,
        kind: PlainKind,
        id: &str,
    ) -> Result<Option<Entry<T>>, StoreError> {
        self.get(kind.name(), id)
    }

    /// [`Store::list`] for a kind that gives no right.
    pub fn list_plain<T: DeserializeOwned>(
        &self,
        kind: PlainKind,
    ) -> Result<Listing<T>, StoreError> {
        self.list(kind.name())
    }

    /// Removes the deletion marks of a kind that this device made more than
    /// `age` milliseconds ago, and returns how many.
    ///
    /// A mark is there for a later sync: a device that still has the entry
    /// has to hear that it was deleted. So a mark stays long
    /// ([`MARK_AGE_MS`]), and one another device made is that device's to
    /// remove. One whose time is ahead of the clock stays as well. Nothing
    /// else is touched: no live entry and no file that is no entry.
    ///
    /// Only for kinds whose entries come and go all the time. For a kind
    /// that grants a right the mark is also the trace of what the user took
    /// away, and those are few.
    ///
    /// Unlike a listing this has no limit: it is the way back for a kind
    /// that has grown past one.
    pub fn purge_marks(&self, kind: &str, age: u64) -> Result<usize, StoreError> {
        let directory = self.kind_directory(kind)?;
        let failed = |source| StoreError::Io {
            path: directory.clone(),
            source,
        };
        let found = match std::fs::read_dir(&directory) {
            Ok(found) => found,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(0),
            Err(source) => return Err(failed(source)),
        };
        let before = (self.clock)().saturating_sub(age);
        let is_old_mark = |file: &Path, id: &str| {
            matches!(
                read_bytes(file, MAX_ENTRY_BYTES)
                    .ok()
                    .flatten()
                    .and_then(|bytes| decode(&bytes, id).ok()),
                Some(raw) if raw.device == self.device
                    && raw.deleted.is_some_and(|deleted| deleted < before)
            )
        };
        let mut removed = 0;
        for item in found {
            let name = item.map_err(failed)?.file_name();
            let Some(id) = name
                .to_str()
                .and_then(|name| name.strip_suffix(ENTRY_ENDING))
                .filter(|id| is_id(id))
            else {
                continue;
            };
            let file = directory.join(&name);
            if !is_old_mark(&file, id) {
                continue;
            }
            match std::fs::remove_file(&file) {
                Ok(()) => removed += 1,
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(source) => return Err(failed(source)),
            }
        }
        if removed > 0 {
            sync_directory(&directory);
        }
        Ok(removed)
    }

    /// The directory of a kind. The only way from the name of a kind to a
    /// path.
    fn kind_directory(&self, kind: &str) -> Result<PathBuf, StoreError> {
        if !is_kind(kind) {
            return Err(StoreError::InvalidKind);
        }
        Ok(self.directory.join(kind))
    }

    /// The directory and the file of an entry. The only way from an id to a
    /// path.
    fn place(&self, kind: &str, id: &str) -> Result<(PathBuf, PathBuf), StoreError> {
        let directory = self.kind_directory(kind)?;
        if !is_id(id) {
            return Err(StoreError::InvalidId);
        }
        let file = directory.join(format!("{id}{ENTRY_ENDING}"));
        Ok((directory, file))
    }
}

/// The entries of a kind in the store of another instance of Mimir, for the
/// user's wish to copy them ([`crate::instance`]). Nothing there is
/// written, made or changed, not even the mode of a directory: a directory
/// that is a link, another user's or open to others is refused.
pub(crate) fn list_elsewhere<T: DeserializeOwned>(
    directory: &Path,
    kind: &str,
) -> Result<Listing<T>, StoreError> {
    use std::os::unix::fs::MetadataExt;

    if !is_kind(kind) {
        return Err(StoreError::InvalidKind);
    }
    let failed = |source| StoreError::Io {
        path: directory.to_owned(),
        source,
    };
    let of_kind = directory.join(kind);
    for place in [directory, &of_kind] {
        let found = match std::fs::symlink_metadata(place) {
            Ok(found) => found,
            Err(error) if error.kind() == io::ErrorKind::NotFound && place != directory => {
                return listing_of(of_kind.clone());
            }
            Err(source) => return Err(failed(source)),
        };
        let own = found.is_dir()
            && found.uid() == rustix::process::getuid().as_raw()
            && found.mode() & 0o022 == 0;
        if !own {
            return Err(failed(io::ErrorKind::PermissionDenied.into()));
        }
    }
    listing_of(of_kind)
}

/// Everything in the directory of a kind ([`Store::list`]).
fn listing_of<T: DeserializeOwned>(directory: PathBuf) -> Result<Listing<T>, StoreError> {
    let failed = |source| StoreError::Io {
        path: directory.clone(),
        source,
    };
    let too_much = |reason: String| StoreError::Damaged {
        path: directory.clone(),
        reason,
    };
    let mut listing = Listing {
        entries: Vec::new(),
        damaged: Vec::new(),
    };
    let found = match std::fs::read_dir(&directory) {
        Ok(found) => found,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(listing),
        Err(source) => return Err(failed(source)),
    };
    let mut names = Vec::new();
    for item in found {
        let name = item.map_err(failed)?.file_name();
        if !name.as_encoded_bytes().ends_with(ENTRY_ENDING.as_bytes()) {
            continue;
        }
        if names.len() >= MAX_LISTED_FILES {
            return Err(too_much(format!(
                "it holds more than {MAX_LISTED_FILES} entries"
            )));
        }
        names.push(name);
    }
    // The name of an entry is its id, so this is the order of the ids.
    names.sort();

    let mut read: u64 = 0;
    for name in names {
        let file = directory.join(&name);
        let id = name
            .as_encoded_bytes()
            .strip_suffix(ENTRY_ENDING.as_bytes())
            .and_then(|stem| std::str::from_utf8(stem).ok())
            .filter(|stem| is_id(stem));
        let Some(id) = id else {
            listing.damaged.push(Damaged {
                file,
                reason: "the name of the file is not an id".to_owned(),
            });
            continue;
        };
        let bytes = match read_bytes(&file, MAX_ENTRY_BYTES) {
            Ok(Some(bytes)) => bytes,
            // Gone since the directory was read.
            Ok(None) => continue,
            Err(Unreadable::Io(error)) => {
                listing.damaged.push(Damaged {
                    file,
                    reason: format!("it cannot be read: {error}"),
                });
                continue;
            }
            Err(Unreadable::Damaged(reason)) => {
                listing.damaged.push(Damaged { file, reason });
                continue;
            }
        };
        read = read.saturating_add(length(&bytes));
        if read > MAX_LISTED_BYTES {
            return Err(too_much(format!(
                "its entries have more than {MAX_LISTED_BYTES} bytes"
            )));
        }
        match decode(&bytes, id).and_then(|raw| typed(id, raw)) {
            Ok(entry) => listing.entries.push(entry),
            Err(reason) => listing.damaged.push(Damaged { file, reason }),
        }
    }
    Ok(listing)
}

/// Makes `directory` if it is not there (mode 0700, with what is missing
/// above it) and checks it: it belongs to the user who runs this program,
/// or it is refused; one that is open to others is closed to them (0700),
/// so that nobody else reads or plants a file in it, whatever the modes
/// further down are, unless others could write in it and something is in
/// it already: that one is refused. With `refuse_link` a link in the place
/// of the directory itself is refused instead of followed.
///
/// The one check for the directories Mimir keeps its own data in: the
/// store's and the vault's.
pub(crate) fn own_directory(directory: &Path, refuse_link: bool) -> io::Result<()> {
    // The one check of a private directory is `ssh_keys::own_directory`,
    // which never follows a link; the store's directory may be reached
    // through one the user made, so it is checked where the link leads.
    let checked = if refuse_link {
        directory.to_owned()
    } else {
        DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(directory)?;
        std::fs::canonicalize(directory)?
    };
    crate::ssh_keys::own_directory(&checked).map_err(|refused| match refused {
        crate::ssh_keys::DirectoryRefused::Io(error) => error,
        crate::ssh_keys::DirectoryRefused::NotPrivate => io::Error::new(
            io::ErrorKind::PermissionDenied,
            "the directory is a link, not a directory, or another user's",
        ),
        crate::ssh_keys::DirectoryRefused::OpenWithContents => io::Error::new(
            io::ErrorKind::PermissionDenied,
            "others could write in the directory and it is not empty",
        ),
    })
}

/// `[a-z][a-z0-9_]{0,31}`, and not the name of the device file.
fn is_kind(kind: &str) -> bool {
    let bytes = kind.as_bytes();
    bytes.len() <= MAX_KIND_LENGTH
        && bytes.first().is_some_and(u8::is_ascii_lowercase)
        && bytes
            .iter()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || *byte == b'_')
        && kind != DEVICE_FILE
}

/// Exactly 32 characters of `[0-9a-f]`.
fn is_id(id: &str) -> bool {
    id.len() == ID_LENGTH
        && id
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

/// The lower four bits as a hex character.
fn hex_digit(nibble: u8) -> char {
    char::from(b"0123456789abcdef"[usize::from(nibble & 0x0f)])
}

/// Milliseconds since the Unix epoch; zero if the clock of the system
/// stands before it.
fn system_clock() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| {
            u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
        })
}

fn length(bytes: &[u8]) -> u64 {
    u64::try_from(bytes.len()).unwrap_or(u64::MAX)
}

/// Reads the id of this device, or makes it if there is none yet.
fn device_id(directory: &Path) -> Result<String, StoreError> {
    let file = directory.join(DEVICE_FILE);
    if let Some(id) = read_device(&file)? {
        return Ok(id);
    }
    let failed = |source| StoreError::Io {
        path: file.clone(),
        source,
    };
    let id = Store::new_id()?;
    let beside = file_beside(&file)?;
    crate::writing::file(|| write_new(&beside, format!("{id}\n").as_bytes())).map_err(failed)?;
    // A link and not a rename: it fails if another window made the file in
    // the meantime, instead of replacing an id that is in use. Either way
    // the file is whole from the moment it has its name.
    let linked = std::fs::hard_link(&beside, &file);
    let _ = std::fs::remove_file(&beside);
    match linked {
        Ok(()) => {
            sync_directory(directory);
            Ok(id)
        }
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
            read_device(&file)?.ok_or_else(|| failed(error))
        }
        Err(source) => Err(failed(source)),
    }
}

/// The id in the device file; `None` if there is no such file.
fn read_device(file: &Path) -> Result<Option<String>, StoreError> {
    let Some(bytes) = read_bytes(file, DEVICE_BYTES).map_err(|cause| cause.at(file))? else {
        return Ok(None);
    };
    let id = std::str::from_utf8(&bytes)
        .ok()
        .and_then(|text| text.strip_suffix('\n'))
        .filter(|id| is_id(id));
    match id {
        Some(id) => Ok(Some(id.to_owned())),
        None => Err(StoreError::Damaged {
            path: file.to_owned(),
            reason: "it does not hold the id of a device".to_owned(),
        }),
    }
}

/// Why a file gave no bytes or no entry.
enum Unreadable {
    Io(io::Error),
    /// The reason; never anything that is in the file.
    Damaged(String),
}

impl Unreadable {
    fn at(self, path: &Path) -> StoreError {
        match self {
            Self::Io(source) => StoreError::Io {
                path: path.to_owned(),
                source,
            },
            Self::Damaged(reason) => StoreError::Damaged {
                path: path.to_owned(),
                reason,
            },
        }
    }
}

/// Reads a file of at most `limit` bytes. `None` if there is no such file.
/// Only a regular file is opened: not a directory, not a link, and nothing
/// that could keep the reader waiting. What is measured is the open file,
/// never the name before it is opened (`crate::plain_file`; finding SF-6 of
/// the audit of 25 December 2026: a pipe put in the place of an entry
/// between the look and the open kept the reader waiting for good).
fn read_bytes(file: &Path, limit: u64) -> Result<Option<Vec<u8>>, Unreadable> {
    use crate::plain_file::Unread;

    match crate::plain_file::read(file, limit, false) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(Unread::Io(error)) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(Unread::Io(error)) if crate::plain_file::is_not_regular(&error) => {
            Err(Unreadable::Damaged("it is not a regular file".to_owned()))
        }
        Err(Unread::Io(error)) => Err(Unreadable::Io(error)),
        Err(Unread::TooLarge(size)) => Err(Unreadable::Damaged(format!(
            "{size} bytes are too many, {limit} is the most"
        ))),
        Err(Unread::Grew) => Err(Unreadable::Damaged(format!(
            "it has more than {limit} bytes"
        ))),
    }
}

/// An entry as it is written.
#[derive(Serialize)]
struct OnDisk<'a> {
    id: &'a str,
    modified: u64,
    device: &'a str,
    deleted: Option<u64>,
    value: Option<&'a Value>,
}

/// The bytes of the file of an entry, or why there are none.
fn encode(entry: &OnDisk<'_>) -> Result<Vec<u8>, &'static str> {
    let mut bytes = serde_json::to_vec_pretty(entry).map_err(|_| "it cannot be written as JSON")?;
    bytes.push(b'\n');
    if length(&bytes) > MAX_ENTRY_BYTES {
        return Err("it makes the entry larger than an entry may be");
    }
    Ok(bytes)
}

/// An entry as it was read, its value not yet in the form the caller asks
/// for.
struct Raw {
    modified: u64,
    device: String,
    deleted: Option<u64>,
    value: Option<Value>,
}

/// Reads the bytes of a file as the entry `id`, or says why they are none.
/// The reasons are fixed texts: the messages of the JSON reader quote what
/// they read, so they are not passed on.
///
/// A field that is written twice counts once, with what was written last.
fn decode(bytes: &[u8], id: &str) -> Result<Raw, String> {
    let json: Value = serde_json::from_slice(bytes).map_err(|error| {
        format!(
            "it is not JSON (line {}, column {})",
            error.line(),
            error.column()
        )
    })?;
    let Value::Object(mut fields) = json else {
        return Err("it is not a JSON object".to_owned());
    };
    let mut field = |name: &str| {
        fields
            .remove(name)
            .ok_or_else(|| format!("the field `{name}` is missing"))
    };
    let inner_id = field("id")?;
    let modified = field("modified")?;
    let device = field("device")?;
    let deleted = field("deleted")?;
    let value = field("value")?;
    if !fields.is_empty() {
        return Err("it has a field that an entry does not have".to_owned());
    }

    if inner_id.as_str() != Some(id) {
        return Err("the id inside is not the one in the name of the file".to_owned());
    }
    let Some(modified) = modified.as_u64() else {
        return Err("the field `modified` is not a time".to_owned());
    };
    let device = match device {
        Value::String(device) if is_id(&device) => device,
        _ => return Err("the field `device` is not the id of a device".to_owned()),
    };
    let deleted = if deleted.is_null() {
        None
    } else {
        let Some(time) = deleted.as_u64() else {
            return Err("the field `deleted` is neither null nor a time".to_owned());
        };
        Some(time)
    };
    let value = match value {
        Value::Null => None,
        value @ Value::Object(_) => Some(value),
        _ => return Err("the field `value` is neither null nor a JSON object".to_owned()),
    };
    match (deleted.is_some(), value.is_some()) {
        (true, true) => Err("it is deleted and still has a value".to_owned()),
        (false, false) => Err("it is not deleted and has no value".to_owned()),
        _ => Ok(Raw {
            modified,
            device,
            deleted,
            value,
        }),
    }
}

/// The entry with its value in the form the caller asks for.
fn typed<T: DeserializeOwned>(id: &str, raw: Raw) -> Result<Entry<T>, String> {
    let value = match raw.value {
        Some(value) => match serde_json::from_value::<T>(value) {
            Ok(value) => Some(value),
            Err(_) => return Err("the value does not have the form that was asked for".to_owned()),
        },
        None => None,
    };
    Ok(Entry {
        id: id.to_owned(),
        modified: raw.modified,
        device: raw.device,
        deleted: raw.deleted,
        value,
    })
}

/// A name beside `file` that no other write has: for the file that is
/// written first and then renamed ([`crate::whole_file::beside`]).
fn file_beside(file: &Path) -> Result<PathBuf, StoreError> {
    crate::whole_file::beside(file).map_err(|_| StoreError::Random)
}

/// Writes a new file for its owner alone and brings it to the disk. Fails
/// if there is a file of this name already. Leaves nothing behind if it
/// fails.
fn write_new(file: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut handle = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(file)?;
    let mut written = handle.write_all(bytes);
    if written.is_ok() {
        written = handle.sync_all();
    }
    if written.is_err() {
        drop(handle);
        let _ = std::fs::remove_file(file);
    }
    written
}

/// Puts `bytes` in the place of `file` so that the file is the old one or
/// the new one and never half of either: into a file beside it first, then
/// over it.
fn replace(directory: &Path, file: &Path, bytes: &[u8]) -> Result<(), StoreError> {
    crate::writing::file(|| replace_uncounted(directory, file, bytes))
}

/// Makes the directory of a kind if it is not there.
fn make_directory(directory: &Path) -> Result<(), StoreError> {
    match DirBuilder::new().mode(0o700).create(directory) {
        Ok(()) => {
            if let Some(above) = directory.parent() {
                sync_directory(above);
            }
            Ok(())
        }
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists && directory.is_dir() => Ok(()),
        Err(source) => Err(StoreError::Io {
            path: directory.to_owned(),
            source,
        }),
    }
}

fn replace_uncounted(directory: &Path, file: &Path, bytes: &[u8]) -> Result<(), StoreError> {
    make_directory(directory)?;
    let failed = |source| StoreError::Io {
        path: file.to_owned(),
        source,
    };
    crate::whole_file::write(file, bytes).map_err(failed)
}

/// Brings the names in a directory to the disk, so that a new file or a
/// deletion mark is still there after a power cut. A file system that
/// cannot do this is no reason to fail a write that has happened.
fn sync_directory(directory: &Path) {
    if let Ok(handle) = File::open(directory) {
        let _ = handle.sync_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Finding P13: a kind that gives a right, or whose seal keeps
    /// something strict, is none the window reads as it stands.
    #[test]
    fn no_plain_kind_is_one_that_carries_a_seal() {
        let plain = [
            PlainKind::PANE_NAME,
            PlainKind::FOLDER,
            PlainKind::PANE_FOLDER,
        ];
        let sealed = [
            crate::seal::PATTERN_KIND,
            crate::seal::LEVEL_KIND,
            crate::seal::KNOWN_HOSTS_KIND,
            crate::seal::HELD_KIND,
            crate::seal::BESIDE_KIND,
            crate::ssh_keys::KIND,
            crate::vault_lock::SETTING_KIND,
        ];
        for kind in plain {
            assert!(!crate::seal::GRANTING_KINDS.contains(&kind.name()));
            assert!(!sealed.contains(&kind.name()), "{}", kind.name());
        }
    }

    /// The raw look at the store is for tests alone, and what the window
    /// may see of an unsealed entry comes through the core. Read from the
    /// sources, as everything here is reachable for the window.
    ///
    /// Before `Store::list` was closed the window read its sessions with
    /// it, and any new code could have read a profile the same way.
    ///
    /// Every crate of the programs is read at any depth, without what only
    /// a test build has; who may name what is told by the module (its file
    /// and the directory of its name), so a module that is split stays
    /// what it was (finding TQ-5: the list of sessions was let through as
    /// any file called `session_list.rs`). To see it fail: write
    /// `use mimir_core::store::testing::RawStore;` into a file of
    /// `mimir-ui/src`, or `of_this_device(store)` into `mimir-ui/src/sidebar.rs`.
    #[test]
    fn no_production_code_reads_entries_around_their_readers() {
        use mimir_testkit::sources::{production_sources, program_crates, AtLeast};
        let crates = program_crates();
        let crates: Vec<&str> = crates.iter().map(String::as_str).collect();
        let sources = production_sources(
            &crates,
            AtLeast {
                files: 190,
                bytes: 2_300_000,
            },
        );
        let in_module = |name: &str, module: &str| {
            name == format!("{module}.rs") || name.starts_with(&format!("{module}/"))
        };
        let mut seen = 0;
        for source in &sources {
            if in_module(&source.name, "mimir-core/src/store") {
                continue;
            }
            seen += 1;
            let mut barred = vec!["RawStore", "store::testing", "raw_list", "raw_get"];
            if !source.name.starts_with("mimir-core/") {
                barred.extend(["shown_only", "shown_as"]);
                if !in_module(&source.name, "mimir-ui/src/session_list") {
                    barred.push("of_this_device");
                }
            }
            for (number, line) in source.lines() {
                for name in &barred {
                    assert!(
                        !line.contains(name),
                        "{}:{number} names {name}",
                        source.name
                    );
                }
            }
        }
        assert!(seen > 150, "the sources were read: {seen}");
    }
}
