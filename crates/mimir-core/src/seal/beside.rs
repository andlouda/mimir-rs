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
//!   it, until there is a vault again. What is written for that is a draft in
//!   a file of its own ([`Beside::of_the_end`]).
//!
//! # A file and its note are one
//!
//! Nothing vouches for a file: whoever can write the user's files can write
//! this one. So a note in another directory says that there has to be one,
//! which write of it was the last, and the digest of what it says. Both are
//! written, and read where they do not fit, under one lock of all windows
//! ([`Beside::alone`]): a look in the middle of a write is no loss (finding
//! M3 of the review of `0ff8ebee..cbf46a5f`).
//!
//! What does not fit under that lock either is a loss: every session is at
//! the lowest level and has no set until the user lifts it
//! ([`Limits::after_a_loss`]). Whoever changes both files to fit each other, or
//! takes both away with no Mimir running that remembers them, is not seen;
//! nothing that is written without the key of the vault could change that.
//!
//! **What this run wrote last it remembers**, and that holds, on the disk or
//! not, until another window writes. [`Beside::repair`] puts it back where
//! somebody changed it, and writes a loss down as what holds from now on, with
//! the word the log still has to hear of it: so it is said once, whoever finds
//! it.
//!
//! What was taken from AI clients lies in a file and a note of its own, under
//! the same rule ([`clients`]).

use std::collections::BTreeSet;
use std::fs::File;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use serde_json::Value;
use sha2::{Digest, Sha256};

use super::{lock, HeldNote, HELD_KIND};
use crate::audit::is_profile_id;
use crate::limits::register::{sessions_as_written, sessions_read, NotKept, Revisions, Word};
use crate::limits::{Limits, Place, Take};
use crate::line_file;
use crate::patience::Deadline;
use crate::store::{Store, StoreError};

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
/// The id of the note of [`Beside::witness`].
const WITNESS: &str = "11a1750be51de07e11a1750be51de082";
/// What the notes are about, in the place of the kind of an entry.
const MARK_ABOUT: &str = "limits";
const WITNESS_ABOUT: &str = "limits_count";
/// What a note says in the place of a digest where there has to be no file.
const NONE: &str = "-";
/// The words of a note after the digest.
const UNSAID: &str = "unsaid";
const OF: &str = "of=";

/// Whether a note among those of [`HELD_KIND`] is one of these, about no
/// entry.
pub(super) fn is_mark(about: &str) -> bool {
    [MARK_ABOUT, WITNESS_ABOUT].contains(&about)
}

/// What a register beside the vault says, and what is known of it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(super) struct Said {
    /// `None` where nothing is restricted.
    pub(super) limits: Option<Limits>,
    /// It is all that the register of a vault that ended restricted, up to
    /// this write of it, and every word since; `None` for one that only holds
    /// what waits for a vault.
    pub(super) of: Option<u64>,
    /// Something was lost and the log has not heard it.
    pub(super) unsaid: bool,
}

/// What it says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Now {
    Is(Said),
    /// There has to be one, and what is there is not it.
    Lost,
    /// The files cannot be opened right now: nobody knows, and nothing may be
    /// written over them.
    Unread,
}

impl Now {
    /// `None` where nothing is restricted. One that is lost restricts
    /// everything.
    pub(super) fn limits(self) -> Option<Limits> {
        match self {
            Now::Is(said) => said.limits,
            Now::Lost | Now::Unread => Some(Limits::after_a_loss()),
        }
    }

    /// The same as what is to be written from here on: a loss is written down
    /// as one. `None` where nothing may be written.
    fn written_down(self) -> Option<Said> {
        match self {
            Now::Is(said) => Some(said),
            Now::Lost => Some(Said {
                limits: Some(Limits::after_a_loss()),
                of: None,
                unsaid: true,
            }),
            Now::Unread => None,
        }
    }
}

/// What this run wrote last, and which write that was.
#[derive(Debug, Clone)]
struct Wrote {
    write: u64,
    said: Said,
    on_disk: bool,
}

/// What a file and its note say together.
#[derive(Debug, Clone, PartialEq, Eq)]
struct OnDisk {
    /// The number the note gives; 0 where it gives none.
    write: u64,
    /// The digest of the file, if it could be read as one.
    digest: Option<String>,
    now: Now,
}

impl OnDisk {
    const UNREAD: Self = Self {
        write: 0,
        digest: None,
        now: Now::Unread,
    };
}

fn digest_of(content: Option<&[u8]>) -> String {
    content.map_or_else(
        || NONE.to_owned(),
        |content| super::hex(Sha256::digest(content).as_slice()),
    )
}

/// The note as it is written.
fn note_of(write: u64, digest: &str, said: &Said) -> String {
    let mut note = format!("{write} {digest}");
    if said.unsaid {
        note.push(' ');
        note.push_str(UNSAID);
    }
    if let Some(of) = said.of {
        note.push_str(&format!(" {OF}{of}"));
    }
    note
}

/// The write, the digest, and what else is known; `None` for a note Mimir
/// did not write.
fn read_note(text: &str) -> Option<(u64, &str, Said)> {
    let mut words = text.split(' ');
    let write = words.next()?.parse().ok()?;
    let digest = words.next()?;
    let mut said = Said::default();
    for word in words {
        if word == UNSAID {
            said.unsaid = true;
        } else {
            said.of = Some(word.strip_prefix(OF)?.parse().ok()?);
        }
    }
    Some((write, digest, said))
}

/// A register beside the vault, and what this run knows of it.
pub(super) struct Beside {
    ids: Ids,
    store: Mutex<Option<Arc<Store>>>,
    memory: Mutex<Option<Wrote>>,
    /// The highest number a note had when this run looked. Whoever takes the
    /// note away does not make an older memory the latest by it.
    seen: AtomicU64,
    /// It was said that the files cannot be opened, and they still cannot.
    unread_said: AtomicBool,
    /// When this last waited for the lock of the windows for nothing.
    gave_up: Mutex<Option<Instant>>,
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
        Self {
            ids,
            store: Mutex::default(),
            memory: Mutex::default(),
            seen: AtomicU64::new(0),
            unread_said: AtomicBool::new(false),
            gave_up: Mutex::default(),
        }
    }

    pub(super) fn use_store(&self, store: &Arc<Store>) {
        *lock(&self.store) = Some(Arc::clone(store));
    }

    fn store(&self) -> Option<Arc<Store>> {
        lock(&self.store).clone()
    }

    /// The turn of all windows at the files beside the vault. Never taken
    /// twice by one thread. One that does not get it in time goes on without
    /// (`false`): a "no" is never dropped for a program that stands still.
    pub(super) fn alone<T>(&self, step: impl FnOnce(bool) -> T) -> T {
        let directory = self
            .store()
            .and_then(|store| File::open(store.directory()).ok());
        let deadline = Deadline::after(crate::audit::RECORD_PATIENCE);
        let mut gave_up = *lock(&self.gave_up);
        let alone = directory
            .as_ref()
            .and_then(|directory| line_file::alone(directory, deadline, &mut gave_up).ok());
        *lock(&self.gave_up) = gave_up;
        step(alone.is_some())
    }

    fn on_disk(&self) -> OnDisk {
        let nothing = OnDisk {
            write: 0,
            digest: Some(NONE.to_owned()),
            now: Now::Is(Said::default()),
        };
        let Some(store) = self.store() else {
            return nothing;
        };
        let content = match store.get::<Value>(BESIDE_KIND, self.ids.0) {
            Ok(entry) => Some(
                entry
                    .and_then(|entry| entry.value)
                    .map(|value| value.to_string().into_bytes()),
            ),
            Err(StoreError::Damaged { .. }) => None,
            Err(_) => return OnDisk::UNREAD,
        };
        let note = match store.get::<HeldNote>(HELD_KIND, self.ids.1) {
            Ok(entry) => entry.and_then(|entry| entry.value).map(|note| note.entry),
            Err(StoreError::Damaged { .. }) => Some(String::new()),
            Err(_) => return OnDisk::UNREAD,
        };
        let digest = content
            .as_ref()
            .map(|content| digest_of(content.as_deref()));
        let Some(note) = note else {
            // Without a note there has to be no file.
            return match content {
                Some(None) => nothing,
                _ => OnDisk {
                    write: 0,
                    digest,
                    now: Now::Lost,
                },
            };
        };
        let Some((write, noted, mut said)) = read_note(&note) else {
            return OnDisk {
                write: 0,
                digest,
                now: Now::Lost,
            };
        };
        self.seen.fetch_max(write, Ordering::SeqCst);
        let fits = digest.as_deref() == Some(noted);
        let now = match content.flatten() {
            None if fits => Now::Is(said),
            Some(content) if fits => match sessions_read(&content).filter(is_sound) {
                Some(limits) => {
                    said.limits = Some(limits);
                    Now::Is(said)
                }
                None => Now::Lost,
            },
            _ => Now::Lost,
        };
        OnDisk { write, digest, now }
    }

    /// What it says, with the files as they were read just now: what this run
    /// wrote is the last word, on the disk or not.
    fn with(&self, disk: &OnDisk) -> Now {
        match lock(&self.memory).as_ref() {
            Some(wrote) if self.is_last(wrote, disk) => Now::Is(wrote.said.clone()),
            _ => disk.now.clone(),
        }
    }

    /// Whether nobody is known to have written since this run did.
    fn is_last(&self, wrote: &Wrote, disk: &OnDisk) -> bool {
        wrote.write >= disk.write.max(self.seen.load(Ordering::SeqCst))
    }

    pub(super) fn now(&self) -> Now {
        match self.with(&self.on_disk()) {
            // Perhaps in the middle of a write of another window.
            Now::Lost => self.alone(|_| self.with(&self.on_disk())),
            now => now,
        }
    }

    /// Writes this, with a number above every one before: the numbers go on
    /// for good, and the note stays also where there is no file any more, so
    /// that no older copy is ever the latest. Called with the turn. `false` if
    /// it is only in memory.
    fn write(&self, said: Said) -> bool {
        let disk = self.on_disk();
        let write = {
            let mut memory = lock(&self.memory);
            let last = memory.as_ref().map_or(0, |wrote| wrote.write);
            let seen = self.seen.load(Ordering::SeqCst);
            let write = last.max(disk.write).max(seen) + 1;
            *memory = Some(Wrote {
                write,
                said: said.clone(),
                on_disk: false,
            });
            write
        };
        let written = self.write_files(&disk, write, &said);
        if let Some(wrote) = lock(&self.memory).as_mut() {
            wrote.on_disk = written;
        }
        written
    }

    /// The note first: a run that breaks off between the two leaves a loss,
    /// and never the state before a "no".
    fn write_files(&self, disk: &OnDisk, write: u64, said: &Said) -> bool {
        let Some(store) = self.store() else {
            // Without a place there is nothing to take away.
            return said.limits.is_none();
        };
        let content = match &said.limits {
            Some(limits) => {
                let value = sessions_as_written(limits)
                    .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok());
                let Some(value) = value else {
                    return false;
                };
                Some(value)
            }
            None => None,
        };
        // In the form the store gives it back in, whose digest is noted.
        let bytes = content.as_ref().map(|value| value.to_string().into_bytes());
        let digest = digest_of(bytes.as_deref());
        let note = HeldNote {
            kind: MARK_ABOUT.to_owned(),
            entry: note_of(write, &digest, said),
        };
        if store.put(HELD_KIND, self.ids.1, &note).is_err() {
            return false;
        }
        if disk.digest.as_deref() == Some(&digest) {
            return true;
        }
        match content {
            Some(content) => store.put(BESIDE_KIND, self.ids.0, &content).is_ok(),
            None => store.delete(BESIDE_KIND, self.ids.0).is_ok(),
        }
    }

    /// Says these words to it, and makes it where there is none. What
    /// restricts holds for this run also where it could not be written
    /// (`Err`); what lifts does not.
    pub(super) fn say(&self, words: &[Word]) -> Result<(), NotKept> {
        self.alone(|_| {
            let now = self.with(&self.on_disk());
            let lost = now == Now::Lost;
            let Some(before) = now.written_down() else {
                return Err(NotKept::Vault);
            };
            let apply = |only: fn(&Word) -> bool| {
                let mut limits = before.limits.clone().unwrap_or_default();
                let mut answer = Ok(());
                for word in words.iter().filter(|word| only(word)) {
                    answer = answer.and(word.apply(&mut limits).map_err(NotKept::Refused));
                }
                let said = Said {
                    limits: limits.restricts_sessions().then_some(limits),
                    ..before.clone()
                };
                (said, answer)
            };
            let (said, answer) = apply(|_| true);
            if said == before && !lost {
                return answer;
            }
            if self.write(said) {
                return answer;
            }
            // A lift that is not written down is none. Tried once more: the
            // note may be there already without its file.
            let (taken, _) = apply(|word| matches!(word, Word::Take(_)));
            if words.iter().any(|word| matches!(word, Word::Give(_))) {
                let _ = self.write(taken);
            }
            Err(NotKept::Vault)
        })
    }

    /// The vault is gone, and this is what it restricted: it holds from now
    /// on, with what is here already. `false` if it is only in memory.
    pub(super) fn take_over(&self, mut of_vault: Said) -> bool {
        self.alone(|_| {
            let now = self.with(&self.on_disk());
            let Some(before) = now.written_down() else {
                return false;
            };
            if let Some(limits) = before.limits {
                let both = of_vault.limits.get_or_insert_default();
                if both.take(&Take::AsWell(Box::new(limits))).is_err() {
                    *both = Limits::after_a_loss();
                    of_vault.unsaid = true;
                }
            }
            of_vault.unsaid |= before.unsaid;
            self.write(of_vault)
        })
    }

    /// Writes it whole; `false` if it is only in memory.
    pub(super) fn replace(&self, said: Said) -> bool {
        self.alone(|_| self.write(said))
    }

    /// What was `seen` here is in the vault now, but for the `rest`. Nothing
    /// if another window said a word since: the next opening asks again.
    pub(super) fn only_rest(&self, seen: &Said, rest: Option<Limits>) {
        self.alone(|_| {
            if self.with(&self.on_disk()) == Now::Is(seen.clone()) {
                let _ = self.write(Said {
                    limits: rest,
                    of: None,
                    unsaid: seen.unsaid,
                });
            }
        });
    }

    /// Nothing is restricted here any more.
    pub(super) fn clear(&self) -> bool {
        self.alone(|_| {
            let disk = self.on_disk();
            let nothing = Now::Is(Said::default());
            if self.with(&disk) == nothing && disk.now == nothing {
                return true;
            }
            self.write(Said::default())
        })
    }

    /// Makes the files say what holds: what this run could not write is tried
    /// again, what somebody changed since is put back from memory, and where
    /// nobody remembers it the loss is written down. `true` if it is on the
    /// disk as it holds. `last`: the last write of the register of the vault
    /// anybody knows of. A loss stands for all of it ([`Said::of`]): nothing it
    /// said was stricter.
    pub(super) fn repair(&self, last: u64) -> bool {
        let as_it_holds = |disk: &OnDisk| {
            let written = lock(&self.memory)
                .as_ref()
                .is_none_or(|wrote| wrote.on_disk || !self.is_last(wrote, disk));
            written && disk.now == self.with(disk) && matches!(disk.now, Now::Is(_))
        };
        if as_it_holds(&self.on_disk()) {
            return true;
        }
        self.alone(|_| {
            let disk = self.on_disk();
            if as_it_holds(&disk) {
                return true;
            }
            if disk.now == Now::Unread {
                return false;
            }
            let changed = lock(&self.memory)
                .as_ref()
                .is_some_and(|wrote| wrote.on_disk && self.is_last(wrote, &disk));
            let now = self.with(&disk);
            let lost = now == Now::Lost;
            let Some(mut said) = now.written_down() else {
                return false;
            };
            said.unsaid |= changed;
            if lost {
                said.of = Some(last);
            }
            self.write(said)
        })
    }

    /// Whether there is a loss the log has not heard of: from now on it
    /// counts as said, in every window. [`Beside::give_back_found`] if it was
    /// not.
    pub(super) fn take_found(&self, last: u64) -> bool {
        let _ = self.repair(last);
        let unsaid = |now: &Now| matches!(now, Now::Is(said) if said.unsaid);
        match self.now() {
            Now::Unread => return !self.unread_said.swap(true, Ordering::SeqCst),
            now => {
                self.unread_said.store(false, Ordering::SeqCst);
                if !unsaid(&now) {
                    return false;
                }
            }
        }
        self.alone(|_| {
            let now = self.with(&self.on_disk());
            let found = unsaid(&now);
            if let (true, Now::Is(said)) = (found, now) {
                let _ = self.write(Said {
                    unsaid: false,
                    ..said
                });
            }
            found
        })
    }

    pub(super) fn give_back_found(&self) {
        self.unread_said.store(false, Ordering::SeqCst);
        self.alone(|_| {
            if let Now::Is(said) = self.with(&self.on_disk()) {
                let _ = self.write(Said {
                    unsaid: true,
                    ..said
                });
            }
        });
    }

    /// Which writes of the register of the vault were the last, as the note
    /// beside it says. An error if it does not read.
    pub(super) fn witness(&self) -> Result<Revisions, ()> {
        let Some(store) = self.store() else {
            return Ok(Revisions::default());
        };
        let entry = store.get::<HeldNote>(HELD_KIND, WITNESS).map_err(|_| ())?;
        let Some(note) = entry.and_then(|entry| entry.value) else {
            return Ok(Revisions::default());
        };
        let (sessions, bars) = note.entry.split_once(' ').ok_or(())?;
        Ok(Revisions {
            sessions: sessions.parse().map_err(|_| ())?,
            bars: bars.parse().map_err(|_| ())?,
        })
    }

    /// Notes that these writes are the last. Called with the turn; without it
    /// (`alone` is `false`) the numbers are only raised.
    pub(super) fn bear_witness(&self, last: Revisions, alone: bool) {
        let noted = self.witness();
        let last = match noted {
            Ok(noted) if !alone => last.or_later(noted),
            _ => last,
        };
        if noted == Ok(last) {
            return;
        }
        if let Some(store) = self.store() {
            let note = HeldNote {
                kind: WITNESS_ABOUT.to_owned(),
                entry: format!("{} {}", last.sessions, last.bars),
            };
            let _ = store.put(HELD_KIND, WITNESS, &note);
        }
    }
}

/// Whether Mimir could have written these sessions.
fn is_sound(limits: &Limits) -> bool {
    limits.places().all(|place| {
        place.profile.as_deref().is_none_or(is_profile_id)
            && crate::tmux::check_session(&place.session).is_ok()
    })
}

/// The sessions of `limits` that `known` names, and all others.
pub(super) fn split(limits: &Limits, known: &BTreeSet<Place>) -> (Limits, Limits) {
    (
        limits.only(|place| known.contains(place)),
        limits.only(|place| !known.contains(place)),
    )
}
