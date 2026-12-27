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
//! this one. So a second one, in another directory ([`MARK_ID`]), says that
//! there has to be one, and which write of it was the last. A register that is
//! missing, does not read or is older than that is a loss: every session is
//! at the lowest level and has no set until the user lifts it
//! ([`Limits::after_a_loss`]). Whoever takes both files away, with no Mimir
//! running that remembers them, is not seen; nothing that is written without
//! the key of the vault could change that.

use std::fs::File;
use std::sync::{Arc, Mutex, Weak};

use serde_json::Value;
use zeroize::Zeroizing;

use super::{lock, Changing, HeldNote, SealVault, VaultUnreadable, HELD_KIND};
use crate::limits::register::{Kept, Moment, NotKept, Register, Word};
use crate::limits::Limits;
use crate::line_file;
use crate::patience::Deadline;
use crate::secrets::{HeldCopy, VaultState};
use crate::store::Store;

/// The kind of the register beside the vault, one entry.
pub const BESIDE_KIND: &str = "limits_beside_vault";
/// The ids of that entry and of the note that there has to be one, which lies
/// among those of [`HELD_KIND`]. Fixed, so that there is never a second one.
const BESIDE_ID: &str = "11a1750be51de07e11a1750be51de07e";
const MARK_ID: &str = "11a1750be51de07e11a1750be51de07f";
/// What the note is about, in the place of the kind of an entry.
pub(super) const MARK_ABOUT: &str = "limits";

/// The file as the place of a [`Register`].
#[derive(Default)]
struct Plain {
    store: Mutex<Option<Arc<Store>>>,
    /// What this run wrote last: it holds, whatever becomes of the file.
    memory: Mutex<Option<Vec<u8>>>,
}

fn revision(bytes: &[u8]) -> u64 {
    serde_json::from_slice::<Value>(bytes)
        .ok()
        .and_then(|value| value.get("revision")?.as_u64())
        .unwrap_or(0)
}

impl Plain {
    fn store(&self) -> Option<Arc<Store>> {
        lock(&self.store).clone()
    }

    /// The register and the mark as they are on the disk. An error for what
    /// is there and does not read.
    fn on_disk(&self) -> Result<(Option<Vec<u8>>, Option<u64>), ()> {
        let Some(store) = self.store() else {
            return Ok((None, None));
        };
        let register = store.get::<Value>(BESIDE_KIND, BESIDE_ID).map_err(|_| ())?;
        let mark = store.get::<HeldNote>(HELD_KIND, MARK_ID).map_err(|_| ())?;
        let register = register.and_then(|entry| entry.value);
        let mark = match mark.and_then(|entry| entry.value) {
            Some(note) => Some(note.entry.parse().map_err(|_| ())?),
            None => None,
        };
        Ok((register.map(|value| value.to_string().into_bytes()), mark))
    }

    /// Takes both files away, the mark first: a register alone still holds.
    fn clear(&self) -> bool {
        let gone = self.store().is_none_or(|store| {
            store.delete(HELD_KIND, MARK_ID).is_ok() && store.delete(BESIDE_KIND, BESIDE_ID).is_ok()
        });
        if gone {
            *lock(&self.memory) = None;
        }
        gone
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

    /// The later of what is on the disk and what this run wrote.
    fn get(&self, _name: &str) -> Result<Option<Zeroizing<Vec<u8>>>, VaultUnreadable> {
        let memory = lock(&self.memory).clone();
        let (register, mark) = match self.on_disk() {
            Ok(there) => there,
            Err(()) if memory.is_some() => (None, None),
            Err(()) => return Err(VaultUnreadable),
        };
        let latest = memory
            .into_iter()
            .chain(register)
            .max_by_key(|bytes| revision(bytes));
        match latest {
            Some(bytes) if mark.is_none_or(|mark| revision(&bytes) >= mark) => {
                Ok(Some(Zeroizing::new(bytes)))
            }
            None if mark.is_none() => Ok(None),
            _ => Err(VaultUnreadable),
        }
    }

    fn put(&self, _name: &str, value: &[u8]) -> Result<(), VaultUnreadable> {
        *lock(&self.memory) = Some(value.to_vec());
        let store = self.store().ok_or(VaultUnreadable)?;
        let content: Value = serde_json::from_slice(value).map_err(|_| VaultUnreadable)?;
        let mark = HeldNote {
            kind: MARK_ABOUT.to_owned(),
            entry: revision(value).to_string(),
        };
        // The register first: a run that breaks off between the two leaves a
        // mark that is older, and that is no loss.
        store
            .put(BESIDE_KIND, BESIDE_ID, &content)
            .and_then(|_| store.put(HELD_KIND, MARK_ID, &mark))
            .map(|_| ())
            .map_err(|_| VaultUnreadable)
    }

    fn change(&self, name: &str, change: &mut Changing<'_>) -> Result<bool, VaultUnreadable> {
        // The turn of all windows. One that does not get it in time goes on
        // without: a "no" is never dropped for a program that stands still.
        let directory = self
            .store()
            .and_then(|store| File::open(store.directory()).ok());
        let deadline = Deadline::after(crate::audit::RECORD_PATIENCE);
        let _alone = directory
            .as_ref()
            .and_then(|directory| line_file::alone(directory, deadline, &mut None).ok());
        let before = self.get(name)?;
        match change(before.as_ref().map(|value| value.as_slice())) {
            Some(after) => self.put(name, &after).map(|()| true),
            None => Ok(false),
        }
    }

    fn tell_on_lock(&self, _listener: Weak<dyn HeldCopy>) {}
}

/// The register beside the vault, and what this run knows of it.
pub(super) struct Beside {
    plain: Arc<Plain>,
    register: Register,
    /// What it said before the end of a vault was written into it.
    before_end: Mutex<Option<Option<Limits>>>,
}

impl Beside {
    pub(super) fn new() -> Self {
        let plain = Arc::new(Plain::default());
        Self {
            register: Register::new(plain.clone()),
            plain,
            before_end: Mutex::default(),
        }
    }

    pub(super) fn use_store(&self, store: &Arc<Store>) {
        *lock(&self.plain.store) = Some(Arc::clone(store));
    }

    /// What it restricts; `None` where there is none. One that is lost
    /// restricts everything.
    pub(super) fn now(&self) -> Option<Limits> {
        match self.register.sessions() {
            Kept::Never => None,
            Kept::Is(limits) => Some(limits),
            Kept::Unreadable => Some(Limits::after_a_loss()),
        }
    }

    /// Says these words to it, and makes it where there is none. What
    /// restricts holds for this run also where it could not be written
    /// (`Err`).
    pub(super) fn say(&self, words: &[Word]) -> Result<(), NotKept> {
        match self.register.sessions() {
            Kept::Is(_) => {}
            Kept::Never => {
                let _ = self.register.put_sessions(&Limits::default());
            }
            Kept::Unreadable => {
                let _ = self.register.put_sessions(&Limits::after_a_loss());
            }
        }
        // Read in this very call: there is no older look a "no" of another
        // window could have overtaken.
        let moment: Moment = self.register.moment();
        self.register.say(words, moment)
    }

    /// Writes it whole; `false` if it is only in memory.
    pub(super) fn replace(&self, limits: &Limits) -> bool {
        // Counted on from the one that is there.
        let _ = self.register.sessions();
        self.register.put_sessions(limits)
    }

    pub(super) fn clear(&self) -> bool {
        let gone = self.plain.clear();
        if gone {
            self.register.forget();
        }
        gone
    }

    /// Before the end of a vault is written into it.
    pub(super) fn remember_before(&self) {
        *lock(&self.before_end) = Some(self.now());
    }

    /// There was no end: what it said before.
    pub(super) fn as_before(&self) {
        match lock(&self.before_end).take() {
            Some(Some(limits)) => {
                let _ = self.replace(&limits);
            }
            Some(None) => {
                let _ = self.clear();
            }
            None => {}
        }
    }
}
