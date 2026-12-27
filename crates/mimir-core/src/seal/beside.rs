//! The register of what the user restricted where the vault cannot keep it
//! (`docs/SPEC.md`, "Das Register neben dem Tresor"): a file in the store,
//! in the form the vault keeps it in.
//!
//! It is written in two cases:
//!
//! - **The vault does not take a "no"**: it is locked, or refuses the write.
//!   The next opening takes the file into the register of the vault, and it
//!   goes.
//! - **The vault ends.** Its register goes with it, and what it said is
//!   written here first. From then on this is where the user's clicks change
//!   it, until there is a vault again.
//!
//! Nothing vouches for a file: whoever can write the user's files can write
//! this one. So a note in another directory says that there has to be one,
//! which write of it was the last, and the digest of what it says. A register
//! that is missing, altered, older, or there without its note is a loss: every
//! session is at the lowest level and has no set until the user lifts it
//! ([`Limits::after_a_loss`]). Whoever changes both files to fit each other, or
//! takes both away with no Mimir running that remembers them, is not seen;
//! nothing that is written without the key of the vault could change that.
//!
//! What is written for the end of a vault is a draft in a file of its own
//! ([`Beside::of_the_end`]), which counts only where there is no vault. What
//! was taken from AI clients is kept the same way ([`clients`]).

use std::collections::BTreeSet;
use std::fs::File;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, Weak};

use serde_json::Value;
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

use super::{lock, Changing, HeldNote, SealVault, VaultUnreadable, HELD_KIND};
use crate::audit::is_profile_id;
use crate::limits::register::{Kept, Moment, NotKept, Register, Word};
use crate::limits::{Limits, Place};
use crate::line_file;
use crate::patience::Deadline;
use crate::secrets::{HeldCopy, VaultState};
use crate::store::Store;

pub(crate) mod clients;

/// The kind of the register beside the vault, one entry.
pub const BESIDE_KIND: &str = "limits_beside_vault";
/// The ids of an entry and of the note that there has to be one, which lies
/// among those of [`HELD_KIND`]. Fixed, so that there is never a second one.
type Ids = (&'static str, &'static str);
const KEPT: Ids = (
    "11a1750be51de07e11a1750be51de07e",
    "11a1750be51de07e11a1750be51de07f",
);
const DRAFT: Ids = (
    "11a1750be51de07e11a1750be51de080",
    "11a1750be51de07e11a1750be51de081",
);
/// What the note is about, in the place of the kind of an entry.
pub(super) const MARK_ABOUT: &str = "limits";
/// What a note says in the place of a digest where there has to be no file.
const NONE: &str = "-";

/// What the note says: which write was the last, and the digest of what the
/// file says since. It is written before the file: a run that breaks off
/// between the two leaves a loss, and never the state before a "no".
#[derive(Debug, Clone, PartialEq, Eq)]
struct Mark {
    write: u64,
    digest: String,
}

impl Mark {
    fn read(text: &str) -> Option<Self> {
        let (write, digest) = text.split_once(' ')?;
        Some(Self {
            write: write.parse().ok()?,
            digest: digest.to_owned(),
        })
    }

    fn note(&self) -> HeldNote {
        HeldNote {
            kind: MARK_ABOUT.to_owned(),
            entry: format!("{} {}", self.write, self.digest),
        }
    }
}

/// What this run wrote last, and which write that was.
#[derive(Debug, Clone)]
struct Wrote {
    write: u64,
    content: Option<Vec<u8>>,
}

/// The file as the place of a [`Register`].
struct Plain {
    ids: Ids,
    store: Mutex<Option<Arc<Store>>>,
    /// It holds, whatever becomes of the file, until another window writes.
    memory: Mutex<Option<Wrote>>,
    /// A file was found that is not what its note says, since the last
    /// [`Beside::take_found`].
    found: AtomicBool,
    /// The same is not found again and again.
    known: AtomicBool,
}

/// What a file and its note say together.
struct OnDisk {
    /// The digest of what is there, [`NONE`] for no file; `None` for one that
    /// does not read.
    digest: Option<String>,
    content: Option<Vec<u8>>,
    /// An error for a note that does not read.
    mark: Result<Option<Mark>, ()>,
}

impl OnDisk {
    /// Whether the file is the one its note speaks of. Without a note there
    /// has to be none.
    fn fits(&self) -> bool {
        let Some(digest) = &self.digest else {
            return false;
        };
        match &self.mark {
            Ok(Some(mark)) => mark.digest == *digest,
            Ok(None) => digest == NONE,
            Err(()) => false,
        }
    }

    fn write(&self) -> u64 {
        match &self.mark {
            Ok(Some(mark)) => mark.write,
            _ => 0,
        }
    }
}

fn digest_of(content: Option<&[u8]>) -> String {
    content.map_or_else(
        || NONE.to_owned(),
        |content| super::hex(Sha256::digest(content).as_slice()),
    )
}

impl Plain {
    fn new(ids: Ids) -> Self {
        Self {
            ids,
            store: Mutex::default(),
            memory: Mutex::default(),
            found: AtomicBool::new(false),
            known: AtomicBool::new(false),
        }
    }

    fn store(&self) -> Option<Arc<Store>> {
        lock(&self.store).clone()
    }

    fn on_disk(&self) -> OnDisk {
        let Some(store) = self.store() else {
            return OnDisk {
                digest: Some(NONE.to_owned()),
                content: None,
                mark: Ok(None),
            };
        };
        let (digest, content) = match store.get::<Value>(BESIDE_KIND, self.ids.0) {
            Ok(entry) => {
                let value = entry.and_then(|entry| entry.value);
                let content = value.map(|value| value.to_string().into_bytes());
                (Some(digest_of(content.as_deref())), content)
            }
            Err(_) => (None, None),
        };
        let mark = match store.get::<HeldNote>(HELD_KIND, self.ids.1) {
            Ok(entry) => match entry.and_then(|entry| entry.value) {
                Some(note) => Mark::read(&note.entry).map(Some).ok_or(()),
                None => Ok(None),
            },
            Err(_) => Err(()),
        };
        OnDisk {
            digest,
            content,
            mark,
        }
    }

    /// What it says now: `Ok(None)` for nothing, an error for a loss.
    fn now(&self) -> Result<Option<Vec<u8>>, ()> {
        let disk = self.on_disk();
        let fits = disk.fits();
        if fits {
            self.known.store(false, Ordering::SeqCst);
        } else if !self.known.swap(true, Ordering::SeqCst) {
            self.found.store(true, Ordering::SeqCst);
        }
        let memory = lock(&self.memory).clone();
        match memory {
            // What this run wrote is the last word, on the disk or not.
            Some(wrote) if wrote.write >= disk.write() => Ok(wrote.content),
            _ if fits => Ok(disk.content),
            _ => Err(()),
        }
    }

    /// Writes this, or takes the file away. The numbers go on for good: the
    /// note stays also where there is no file any more, so that no older copy
    /// is ever the latest.
    fn write(&self, content: Option<&[u8]>) -> Result<(), VaultUnreadable> {
        let disk = self.on_disk();
        let mut memory = lock(&self.memory);
        let last = memory.as_ref().map_or(0, |wrote| wrote.write);
        if content.is_none() && last == 0 && disk.fits() && matches!(disk.mark, Ok(None)) {
            return Ok(());
        }
        let write = last.max(disk.write()) + 1;
        *memory = Some(Wrote {
            write,
            content: content.map(<[u8]>::to_vec),
        });
        drop(memory);
        let Some(store) = self.store() else {
            // Without a place there is nothing to take away.
            return content.map_or(Ok(()), |_| Err(VaultUnreadable));
        };
        self.note(&store, write, content)?;
        match content {
            Some(content) => {
                let content: Value =
                    serde_json::from_slice(content).map_err(|_| VaultUnreadable)?;
                store
                    .put(BESIDE_KIND, self.ids.0, &content)
                    .map(|_| ())
                    .map_err(|_| VaultUnreadable)
            }
            None => store
                .delete(BESIDE_KIND, self.ids.0)
                .map(|_| ())
                .map_err(|_| VaultUnreadable),
        }
    }

    fn note(
        &self,
        store: &Store,
        write: u64,
        content: Option<&[u8]>,
    ) -> Result<(), VaultUnreadable> {
        let mark = Mark {
            write,
            digest: digest_of(content),
        };
        store
            .put(HELD_KIND, self.ids.1, &mark.note())
            .map(|_| ())
            .map_err(|_| VaultUnreadable)
    }

    /// The last write did not reach the file, and it would have lifted
    /// something: what was there holds on, and the note says so again.
    fn undo(&self, before: Option<Vec<u8>>) {
        let mut memory = lock(&self.memory);
        let write = memory.as_ref().map_or(0, |wrote| wrote.write);
        if let Some(store) = self.store() {
            let _ = self.note(&store, write, before.as_deref());
        }
        *memory = Some(Wrote {
            write,
            content: before,
        });
    }

    /// The turn of all windows. One that does not get it in time goes on
    /// without: a "no" is never dropped for a program that stands still.
    fn alone<T>(&self, step: impl FnOnce() -> T) -> T {
        let directory = self
            .store()
            .and_then(|store| File::open(store.directory()).ok());
        let deadline = Deadline::after(crate::audit::RECORD_PATIENCE);
        let _alone = directory
            .as_ref()
            .and_then(|directory| line_file::alone(directory, deadline, &mut None).ok());
        step()
    }
}

impl SealVault for Plain {
    fn state(&self) -> VaultState {
        VaultState::Unlocked
    }

    fn is_open(&self) -> bool {
        true
    }

    fn rollback_checked(&self) -> bool {
        true
    }

    fn get(&self, _name: &str) -> Result<Option<Zeroizing<Vec<u8>>>, VaultUnreadable> {
        let now = self.now().map_err(|()| VaultUnreadable)?;
        Ok(now.map(Zeroizing::new))
    }

    fn put(&self, _name: &str, value: &[u8]) -> Result<(), VaultUnreadable> {
        // In the form the store gives it back in, whose digest is noted.
        let content: Value = serde_json::from_slice(value).map_err(|_| VaultUnreadable)?;
        self.write(Some(content.to_string().as_bytes()))
    }

    fn change(&self, name: &str, change: &mut Changing<'_>) -> Result<bool, VaultUnreadable> {
        self.alone(|| {
            let before = self.get(name)?;
            match change(before.as_ref().map(|value| value.as_slice())) {
                Some(after) => self.put(name, &after).map(|()| true),
                None => Ok(false),
            }
        })
    }

    fn tell_on_lock(&self, _listener: Weak<dyn HeldCopy>) {}
}

/// A register beside the vault, and what this run knows of it.
pub(super) struct Beside {
    plain: Arc<Plain>,
    register: Register,
}

/// What it says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Now {
    Nothing,
    Is(Limits),
    /// There has to be one, and what is there is not it.
    Lost,
}

impl Now {
    /// `None` where there is none. One that is lost restricts everything.
    pub(super) fn limits(self) -> Option<Limits> {
        match self {
            Now::Nothing => None,
            Now::Is(limits) => Some(limits),
            Now::Lost => Some(Limits::after_a_loss()),
        }
    }
}

impl Beside {
    pub(super) fn new() -> Self {
        Self::at(KEPT)
    }

    /// The draft of what a vault that is about to end restricts.
    pub(super) fn of_the_end() -> Self {
        Self::at(DRAFT)
    }

    fn at(ids: Ids) -> Self {
        let plain = Arc::new(Plain::new(ids));
        Self {
            register: Register::new(plain.clone()),
            plain,
        }
    }

    pub(super) fn use_store(&self, store: &Arc<Store>) {
        *lock(&self.plain.store) = Some(Arc::clone(store));
    }

    pub(super) fn now(&self) -> Now {
        // Which write is the latest is the place's to say.
        self.register.forget();
        match self.register.sessions() {
            Kept::Never => Now::Nothing,
            Kept::Is(limits) if limits.places().all(is_sound) => Now::Is(limits),
            Kept::Is(_) | Kept::Unreadable => Now::Lost,
        }
    }

    /// Says these words to it, and makes it where there is none. What
    /// restricts holds for this run also where it could not be written
    /// (`Err`); what lifts does not.
    pub(super) fn say(&self, words: &[Word]) -> Result<(), NotKept> {
        let first = match self.now() {
            Now::Is(_) => None,
            now => Some(now.limits().unwrap_or_default()),
        };
        if let Some(first) = first {
            let _ = self.register.put_sessions(&first);
        }
        let before = self.plain.now().ok().flatten();
        // Read in this very call: there is no older look a "no" of another
        // window could have overtaken.
        let moment: Moment = self.register.moment();
        let said = self.register.say(words, moment);
        let lifts = words.iter().any(|word| matches!(word, Word::Give(_)));
        if lifts && said == Err(NotKept::Vault) {
            self.plain.undo(before);
        }
        said
    }

    /// Writes it whole; `false` if it is only in memory.
    pub(super) fn replace(&self, limits: &Limits) -> bool {
        self.register.forget();
        self.plain.alone(|| self.register.put_sessions(limits))
    }

    pub(super) fn clear(&self) -> bool {
        self.plain.alone(|| self.plain.write(None)).is_ok()
    }

    /// Whether a file was found, since this was last asked, that is not what
    /// its note says.
    pub(super) fn take_found(&self) -> bool {
        let _ = self.now();
        self.plain.found.swap(false, Ordering::SeqCst)
    }

    pub(super) fn give_back_found(&self) {
        self.plain.found.store(true, Ordering::SeqCst);
    }
}

/// Whether Mimir could have written this session.
fn is_sound(place: &Place) -> bool {
    place.profile.as_deref().is_none_or(is_profile_id)
        && crate::tmux::check_session(&place.session).is_ok()
}

/// The sessions of `limits` that `known` names, and all others.
pub(super) fn split(limits: &Limits, known: &BTreeSet<Place>) -> (Limits, Limits) {
    (
        limits.only(|place| known.contains(place)),
        limits.only(|place| !known.contains(place)),
    )
}
