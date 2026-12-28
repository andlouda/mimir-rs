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
//! ([`Limits::after_a_loss`]). The numbers only grow and a note is never taken
//! away, so for a run that has seen a number a lower one is a loss as well, or
//! none at all (finding M2 of the review of `9ffe440b..b6881973`). Without the
//! lock nobody writes a loss down: it could be half a write of somebody who
//! has it.
//!
//! **Nothing here has a key, so nothing here may make a session wider** than a
//! run knows it, and no number that is read is counted on from before it is
//! held against a bound ([`write_read`], [`write_after`]). Whoever writes both
//! files anew to fit each other, with a higher number, is not seen: that is
//! what another window does. Nor is who takes both away with no Mimir running
//! that has read them.
//!
//! **What this run wrote last it remembers**, and that holds, on the disk or
//! not, until another window writes. [`Beside::repair`] puts it back where
//! somebody changed it, together with whatever an older pair in its place
//! restricts, and writes a loss down as what holds from now on, with the word
//! the log still has to hear of it: so it is said once, whoever finds it.
//!
//! What was taken from AI clients lies in a file and a note of its own, under
//! the same rule ([`clients`]).

pub(crate) mod clients;
mod note;

use std::collections::BTreeSet;
use std::fs::File;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use serde_json::Value;

use super::{lock, HeldNote, HELD_KIND};
use crate::audit::is_profile_id;
use crate::limits::register::{sessions_as_written, sessions_read, NotKept, Revisions, Word};
use crate::limits::writes::{count_begins, write_after, write_read, MOST_BELIEVED};
use crate::limits::{Limits, Place, Take};
use crate::line_file;
use crate::patience::Deadline;
use crate::store::{Store, StoreError};
use note::{digest_of, is_digest, note_of, read_note, NONE};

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

impl Said {
    /// Everything was lost: the strictest stands for all the register of the
    /// vault said up to this write (`of`), for nothing it said was stricter.
    fn lost(of: Option<u64>) -> Self {
        Self {
            limits: Some(Limits::after_a_loss()),
            of,
            unsaid: true,
        }
    }

    /// What this restricts holds as well.
    fn as_well(&mut self, limits: &Limits) {
        let both = self.limits.get_or_insert_default();
        if both.take(&Take::AsWell(Box::new(limits.clone()))).is_err() {
            *both = Limits::after_a_loss();
            self.unsaid = true;
        }
    }
}

/// Why the note of the last write says nothing ([`Beside::witness`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum NoWitness {
    /// What it says is nothing Mimir writes.
    Damaged,
    /// It cannot be opened right now.
    Unread,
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
            Now::Lost => Some(Said::lost(None)),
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
    /// What the two say where they fit, whatever this run has seen before.
    fits: Option<Said>,
    now: Now,
}

impl OnDisk {
    const UNREAD: Self = Self {
        write: 0,
        digest: None,
        fits: None,
        now: Now::Unread,
    };

    fn fitting(write: u64, digest: Option<String>, said: Said) -> Self {
        Self {
            write,
            digest,
            fits: Some(said.clone()),
            now: Now::Is(said),
        }
    }

    fn lost(write: u64, digest: Option<String>) -> Self {
        Self {
            write,
            digest,
            fits: None,
            now: Now::Lost,
        }
    }
}

/// A register beside the vault, and what this run knows of it.
pub(super) struct Beside {
    ids: Ids,
    store: Mutex<Option<Arc<Store>>>,
    memory: Mutex<Option<Wrote>>,
    /// The highest number a note had when this run looked. Whoever takes the
    /// note away does not make an older memory the latest by it, nor an older
    /// pair, nor none.
    seen: AtomicU64,
    /// The latest pair that fitted when this run looked, with its number: each
    /// is given once, so another one with the same number is none of Mimir's
    /// (finding L1 of the review of `0e331409..e6c2b5b2`).
    fitted: Mutex<Option<(u64, Said)>>,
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
            fitted: Mutex::default(),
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
    /// Nothing may be called a loss then.
    pub(super) fn alone<T>(&self, step: impl FnOnce(bool) -> T) -> T {
        crate::turns::taking("the turn at the files beside the vault");
        let Some(store) = self.store() else {
            // There are no files, and nobody to wait for.
            return step(true);
        };
        let directory = File::open(store.directory()).ok();
        let deadline = Deadline::after(crate::audit::RECORD_PATIENCE);
        let mut gave_up = *lock(&self.gave_up);
        let alone = directory
            .as_ref()
            .and_then(|directory| line_file::alone(directory, deadline, &mut gave_up).ok());
        *lock(&self.gave_up) = gave_up;
        step(alone.is_some())
    }

    /// The files as they are now. A pair with a lower number than this run has
    /// seen, or none where it has seen one, is a loss, whatever it says: the
    /// numbers never go down, and a note always stays. So is another pair with
    /// the number of the one it has seen.
    fn on_disk(&self) -> OnDisk {
        let mut disk = self.read_files();
        if disk.now != Now::Unread {
            // One out of all proportion in a note that does not fit is no number
            // the count goes on from ([`Beside::write`]).
            let seen = if disk.fits.is_some() || disk.write <= MOST_BELIEVED {
                self.seen.fetch_max(disk.write, Ordering::SeqCst)
            } else {
                self.seen.load(Ordering::SeqCst)
            };
            if disk.write < seen || self.is_another(&disk) {
                disk.now = Now::Lost;
            }
        }
        disk
    }

    /// Whether this pair has the number of one this run has seen, and says
    /// something else.
    fn is_another(&self, disk: &OnDisk) -> bool {
        let Some(said) = &disk.fits else {
            return false;
        };
        let mut fitted = lock(&self.fitted);
        match fitted.as_ref() {
            Some((write, known)) if *write == disk.write => known != said,
            Some((write, _)) if *write > disk.write => false,
            _ => {
                *fitted = Some((disk.write, said.clone()));
                false
            }
        }
    }

    fn read_files(&self) -> OnDisk {
        let nothing = OnDisk::fitting(0, Some(NONE.to_owned()), Said::default());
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
                _ => OnDisk::lost(0, digest),
            };
        };
        let Some((write, noted, mut said)) = read_note(&note) else {
            return OnDisk::lost(0, digest);
        };
        let fits = content.as_ref().is_some_and(|content| {
            let content = content.as_deref();
            is_digest(noted, write, &said, content)
        });
        if !fits {
            return OnDisk::lost(write, digest);
        }
        if let Some(content) = content.flatten() {
            let Some(limits) = sessions_read(&content).filter(is_sound) else {
                return OnDisk::lost(write, digest);
            };
            said.limits = Some(limits);
        }
        OnDisk::fitting(write, digest, said)
    }

    /// What it says, with the files as they were read just now: what this run
    /// wrote is the last word, on the disk or not. A pair that fits and stands
    /// in its place restricts as well: it is an older one somebody put back,
    /// or a "no" of a run that found a loss and had to count anew.
    fn with(&self, disk: &OnDisk) -> Now {
        match lock(&self.memory).as_ref() {
            Some(wrote) if self.is_last(wrote, disk) => {
                let mut said = wrote.said.clone();
                let there = disk.fits.as_ref().filter(|_| wrote.on_disk);
                if let Some(limits) = there.and_then(|there| there.limits.as_ref()) {
                    if said.limits.as_ref() != Some(limits) {
                        said.as_well(limits);
                    }
                }
                Now::Is(said)
            }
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
    ///
    /// Where somebody forged a pair that fits with the last number there is, the
    /// count begins anew. A window that has seen the high one finds a lower one
    /// then, which is a loss for it: the strictest, never more. A number in a
    /// note that does not fit is no such pair: the count begins above every one
    /// a window may have read before, or that loss would be found twice
    /// (finding L2 of the review of `0e331409..e6c2b5b2`).
    fn write(&self, mut said: Said) -> bool {
        // The sessions alone are kept here. What is remembered has to be what
        // is read back, or every look finds a change.
        said.limits = said.limits.map(|limits| limits.only(|_| true));
        let disk = self.on_disk();
        // The number that was there is lost. Another window may have seen it,
        // and this one must not come below it.
        let no_number = disk.write == 0 || disk.write > MOST_BELIEVED;
        let begins = if no_number && disk.fits.is_none() {
            count_begins().max(self.last_change())
        } else {
            disk.write
        };
        let write = {
            let mut memory = lock(&self.memory);
            let last = memory.as_ref().map_or(0, |wrote| wrote.write);
            let seen = self.seen.load(Ordering::SeqCst);
            let write = write_after(last.max(begins).max(seen))
                .or_else(|| write_after(disk.write))
                .or_else(|| write_after(count_begins()))
                .unwrap_or(1);
            if write < seen {
                self.seen.store(write, Ordering::SeqCst);
                *lock(&self.fitted) = None;
            }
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

    /// When one of the two files was last written, as the later of them says; 0
    /// where neither does. A count that began at the time is not above that,
    /// also where the clock was put back since.
    fn last_change(&self) -> u64 {
        let Some(store) = self.store() else {
            return 0;
        };
        [(BESIDE_KIND, self.ids.0), (HELD_KIND, self.ids.1)]
            .into_iter()
            .filter_map(|(kind, id)| store.get::<Value>(kind, id).ok().flatten())
            .map(|entry| entry.modified)
            .filter(|modified| *modified <= MOST_BELIEVED)
            .max()
            .unwrap_or(0)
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
            entry: note_of(write, said, bytes.as_deref()),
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
    /// (`Err`); what lifts does not. Over a loss that was found without the
    /// turn nothing is written: it could be half a write of somebody else's,
    /// and the note of the level keeps the word.
    pub(super) fn say(&self, words: &[Word]) -> Result<(), NotKept> {
        self.alone(|alone| {
            let now = self.with(&self.on_disk());
            let lost = now == Now::Lost;
            if lost && !alone {
                return Err(NotKept::Vault);
            }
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

    /// The vault is gone, and the draft is what it restricted: it holds from
    /// now on, with what is here already, and the draft goes. A draft that does
    /// not read, or after which the register was written again, is a loss. All
    /// in one turn: another window may be in the middle of such a write that
    /// the vault does not take any more, or take the same draft. `false` if the
    /// draft goes on counting as one.
    pub(super) fn take_draft(&self, draft: &Self) -> bool {
        let nothing = |now: &Now| *now == Now::Is(Said::default());
        if nothing(&draft.with(&draft.on_disk())) {
            return true;
        }
        self.alone(|alone| {
            let now = draft.with(&draft.on_disk());
            if nothing(&now) {
                return true;
            }
            let mut left = match now {
                Now::Is(said) if said.of.is_some_and(|of| self.was_the_end(of)) => said,
                Now::Unread => return false,
                Now::Is(_) | Now::Lost => {
                    if !alone || self.witness() == Err(NoWitness::Unread) {
                        return false;
                    }
                    Said::lost(Some(self.noted()))
                }
            };
            let now = self.with(&self.on_disk());
            if now == Now::Lost && !alone {
                return false;
            }
            let Some(before) = now.written_down() else {
                return false;
            };
            if let Some(limits) = &before.limits {
                left.as_well(limits);
            }
            left.unsaid |= before.unsaid;
            self.write(left) && draft.write(Said::default())
        })
    }

    /// Writes it whole; `false` if it is only in memory.
    pub(super) fn replace(&self, said: Said) -> bool {
        self.alone(|_| self.write(said))
    }

    /// What was `seen` here is in the vault now, but for the `rest`. Nothing
    /// if another window said a word since, or without the turn, where one could
    /// say it right now: the next opening asks again.
    pub(super) fn only_rest(&self, seen: &Said, rest: Option<Limits>) {
        self.alone(|alone| {
            if alone && self.with(&self.on_disk()) == Now::Is(seen.clone()) {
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
    /// disk as it holds. A loss stands for everything the register of the vault
    /// said up to the last write that is noted. Nothing without the turn.
    pub(super) fn repair(&self) -> bool {
        if self.store().is_none() {
            // There are no files that could say anything else.
            return lock(&self.memory)
                .as_ref()
                .is_none_or(|wrote| wrote.on_disk);
        }
        let as_it_holds = |disk: &OnDisk| match lock(&self.memory).as_ref() {
            Some(wrote) if self.is_last(wrote, disk) => {
                wrote.on_disk
                    && disk.write == wrote.write
                    && disk.now == Now::Is(wrote.said.clone())
            }
            _ => matches!(disk.now, Now::Is(_)),
        };
        if as_it_holds(&self.on_disk()) {
            return true;
        }
        self.alone(|alone| {
            if !alone {
                return false;
            }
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
                said.of = Some(self.noted());
            }
            self.write(said)
        })
    }

    /// Whether there is a loss the log has not heard of: from now on it
    /// counts as said, in every window. [`Beside::give_back_found`] if it was
    /// not. Without the turn it is found again at the next look: two windows
    /// would say it otherwise.
    pub(super) fn take_found(&self) -> bool {
        let _ = self.repair();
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
        self.alone(|alone| {
            if !alone {
                return false;
            }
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
    /// beside it says; none where there is no note.
    ///
    /// It has no key. So it may say that a copy is not the last word, and never
    /// that something is not restricted.
    pub(super) fn witness(&self) -> Result<Revisions, NoWitness> {
        let Some(store) = self.store() else {
            return Ok(Revisions::default());
        };
        let entry = match store.get::<HeldNote>(HELD_KIND, WITNESS) {
            Ok(entry) => entry,
            Err(StoreError::Damaged { .. }) => return Err(NoWitness::Damaged),
            Err(_) => return Err(NoWitness::Unread),
        };
        let Some(note) = entry.and_then(|entry| entry.value) else {
            return Ok(Revisions::default());
        };
        let (sessions, bars) = note.entry.split_once(' ').ok_or(NoWitness::Damaged)?;
        Ok(Revisions {
            sessions: write_read(sessions).ok_or(NoWitness::Damaged)?,
            bars: write_read(bars).ok_or(NoWitness::Damaged)?,
        })
    }

    /// The last write of the levels and sets it says; 0 where it says none.
    fn noted(&self) -> u64 {
        self.witness().map_or(0, |last| last.sessions)
    }

    /// Whether a vault that ended with this write left all there was. The very
    /// number: a higher one is none Mimir wrote, and would go on fitting
    /// whatever is written later.
    pub(super) fn was_the_end(&self, of: u64) -> bool {
        self.witness().is_ok_and(|last| last.sessions == of)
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
