//! The fingerprints of the sessions that ran isolated, in the vault, in
//! pieces of a fixed size (`docs/SPEC.md`, "Vermerk: lief isoliert", "Wo
//! die Fingerabdrücke liegen"; finding R3-H2 of the review of the third
//! round).
//!
//! One secret of the vault takes 64 KiB. So the marks are no single secret
//! that grows: a head says how many pieces there are, and a piece holds at
//! most [`CHUNK_MARKS`] marks. There are at most [`MAX_CHUNKS`] pieces;
//! beyond that nothing is pushed out and nothing more is taken
//! ([`MarksUnknown::Full`]).
//!
//! A piece is written before the head that counts it, so a write that was
//! cut off leaves a piece the head does not name, which the next write
//! takes over. The head carries a number that rises with every write; a
//! head with a smaller number than this run has seen is an older copy put
//! back, and counts as damaged (finding R3-L7).

use std::collections::BTreeSet;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use mimir_proto::MarksUnknown;
use serde::{Deserialize, Serialize};

use super::RecordsVault;
use crate::secrets::{random, Secret, SecretId};

/// The name of the key of the fingerprints in the vault.
pub const KEY_NAME: &str = "sessions/isolated-key";
/// The name of the head of the marks in the vault.
pub const HEAD_NAME: &str = "sessions/isolated-marks";
/// The most pieces.
pub const MAX_CHUNKS: usize = 64;
/// The most marks of one piece. One mark is two words of 32 characters
/// with their names, 79 bytes as JSON with its comma: a full piece has
/// about 48 KiB, below what the vault gives one secret.
pub const CHUNK_MARKS: usize = 600;
/// The most marks in all.
pub const MAX_MARKS: usize = MAX_CHUNKS * CHUNK_MARKS;
/// The version of head and pieces as they are written. Another is not
/// read.
const VERSION: u32 = 1;
const KEY_LENGTH: usize = 32;

/// The name of a piece in the vault: the head's name, a slash and two
/// digits.
pub fn chunk_name(number: usize) -> String {
    format!("{HEAD_NAME}/{number:02}")
}

/// Whether a name of the vault is one of a piece of the marks: the one
/// rule by which `crate::secrets::is_own` takes every piece for one of
/// Mimir's own secrets, whether it is written yet or not.
pub fn is_chunk_name(name: &str) -> bool {
    name.strip_prefix(HEAD_NAME)
        .and_then(|rest| rest.strip_prefix('/'))
        .is_some_and(|digits| {
            digits.len() == 2
                && digits.bytes().all(|byte| byte.is_ascii_digit())
                && digits.parse::<usize>().is_ok_and(|number| number < MAX_CHUNKS)
        })
}

/// One mark: the fingerprint of a session, and the id of the entry of the
/// pane it came from (empty where none was written).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Mark {
    /// The fingerprint, 32 characters of 0-9 and a-f.
    pub f: String,
    /// The id of the entry of the pane.
    pub r: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Head {
    version: u32,
    /// Rises with every write of the head.
    write: u64,
    /// How many pieces count.
    chunks: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Chunk {
    version: u32,
    marks: Vec<Mark>,
}

/// The marks as they were read: every piece, and the head they hang on.
pub(super) struct Read {
    pub(super) key: Secret,
    head: Option<Head>,
    chunks: Vec<Vec<Mark>>,
}

impl Read {
    /// Every fingerprint that is marked.
    pub(super) fn fingerprints(&self) -> BTreeSet<String> {
        let marks = self.chunks.iter().flatten();
        marks.map(|mark| mark.f.clone()).collect()
    }

    pub(super) fn count(&self) -> usize {
        self.chunks.iter().map(Vec::len).sum()
    }
}

/// What a run remembers of the marks it has seen, so that a later look
/// that finds less is not believed.
#[derive(Default)]
pub(super) struct Seen {
    /// The head was read or written once in this run.
    head: AtomicBool,
    /// The highest number of a write this run has seen.
    write: AtomicU64,
}

fn id(name: &str) -> Result<SecretId, MarksUnknown> {
    SecretId::new(name).ok_or(MarksUnknown::Damaged)
}

fn damaged<T>(_: T) -> MarksUnknown {
    MarksUnknown::Damaged
}

/// Reads the key, the head and every piece the head counts. With `make` a
/// key that was never made is made and kept; without it a vault that has
/// neither key nor head knows of no mark. Anything that does not read is
/// [`MarksUnknown::Damaged`], and nothing is written over it. The vault
/// has to be one that can be asked ([`RecordsVault::why_not`]).
pub(super) fn read(
    vault: &dyn RecordsVault,
    seen: &Seen,
    make: bool,
) -> Result<Read, MarksUnknown> {
    if let Some(why) = vault.why_not() {
        return Err(why);
    }
    let key_id = id(KEY_NAME)?;
    let key = vault.get(&key_id).map_err(damaged)?;
    let head = match vault.get(&id(HEAD_NAME)?).map_err(damaged)? {
        Some(bytes) => {
            let head: Head = serde_json::from_slice(bytes.expose()).map_err(damaged)?;
            let fits = head.version == VERSION && head.chunks as usize <= MAX_CHUNKS;
            // An older copy put back says less than this run has seen.
            if !fits || head.write < seen.write.load(Ordering::SeqCst) {
                return Err(MarksUnknown::Damaged);
            }
            Some(head)
        }
        // A head this run has seen once does not become "none yet".
        None if seen.head.load(Ordering::SeqCst) => return Err(MarksUnknown::Damaged),
        None => None,
    };
    let mut chunks = Vec::new();
    for number in 0..head.map_or(0, |head| head.chunks as usize) {
        // A piece the head counts and the vault does not have is gone.
        let bytes = vault
            .get(&id(&chunk_name(number))?)
            .map_err(damaged)?
            .ok_or(MarksUnknown::Damaged)?;
        let chunk: Chunk = serde_json::from_slice(bytes.expose()).map_err(damaged)?;
        if chunk.version != VERSION || chunk.marks.len() > CHUNK_MARKS {
            return Err(MarksUnknown::Damaged);
        }
        chunks.push(chunk.marks);
    }
    let key = match key {
        Some(key) if key.expose().len() == KEY_LENGTH => key,
        // A key of another length is no key of Mimir's.
        Some(_) => return Err(MarksUnknown::Damaged),
        // Marks without their key: what they say cannot be checked.
        None if head.is_some() => return Err(MarksUnknown::Damaged),
        None => {
            let made = Secret::new(random::<KEY_LENGTH>().map_err(damaged)?.to_vec());
            if make {
                vault.put(&key_id, &made).map_err(damaged)?;
            }
            made
        }
    };
    if let Some(head) = head {
        seen.head.store(true, Ordering::SeqCst);
        seen.write.fetch_max(head.write, Ordering::SeqCst);
    }
    Ok(Read { key, head, chunks })
}

/// Writes the pieces with these numbers and then the head, with the next
/// number of a write.
fn write(
    vault: &dyn RecordsVault,
    seen: &Seen,
    read: &mut Read,
    changed: &BTreeSet<usize>,
) -> Result<(), MarksUnknown> {
    for number in changed {
        let chunk = Chunk {
            version: VERSION,
            marks: read.chunks[*number].clone(),
        };
        let bytes = serde_json::to_vec(&chunk).map_err(damaged)?;
        vault
            .put(&id(&chunk_name(*number))?, &Secret::new(bytes))
            .map_err(damaged)?;
    }
    let head = Head {
        version: VERSION,
        write: read.head.map_or(0, |head| head.write) + 1,
        chunks: u32::try_from(read.chunks.len()).map_err(damaged)?,
    };
    let bytes = serde_json::to_vec(&head).map_err(damaged)?;
    vault
        .put(&id(HEAD_NAME)?, &Secret::new(bytes))
        .map_err(damaged)?;
    read.head = Some(head);
    seen.head.store(true, Ordering::SeqCst);
    seen.write.fetch_max(head.write, Ordering::SeqCst);
    Ok(())
}

/// Adds the marks that are not there yet, all of them or none:
/// [`MarksUnknown::Full`] where they do not all fit, and then nothing is
/// written.
pub(super) fn add(
    vault: &dyn RecordsVault,
    seen: &Seen,
    read: &mut Read,
    marks: &BTreeSet<Mark>,
) -> Result<(), MarksUnknown> {
    let mut there = read.fingerprints();
    let mut new: Vec<&Mark> = Vec::new();
    for mark in marks {
        // One mark for a fingerprint is enough, whichever pane it was.
        if there.insert(mark.f.clone()) {
            new.push(mark);
        }
    }
    if new.is_empty() {
        return Ok(());
    }
    if read.count() + new.len() > MAX_MARKS {
        return Err(MarksUnknown::Full);
    }
    let mut changed = BTreeSet::new();
    for mark in new {
        // The first piece with room: what a lifted mark left is used again.
        let room = read.chunks.iter().position(|chunk| chunk.len() < CHUNK_MARKS);
        let at = match room {
            Some(at) => at,
            None => {
                read.chunks.push(Vec::new());
                read.chunks.len() - 1
            }
        };
        read.chunks[at].push(mark.clone());
        changed.insert(at);
    }
    write(vault, seen, read, &changed)
}

/// Takes a fingerprint out of every piece that has it, and says from the
/// entries of which panes it came. `None`, with nothing written, if no
/// piece had it.
pub(super) fn remove(
    vault: &dyn RecordsVault,
    seen: &Seen,
    read: &mut Read,
    fingerprint: &str,
) -> Result<Option<Vec<String>>, MarksUnknown> {
    let mut changed = BTreeSet::new();
    let mut from = Vec::new();
    for (number, chunk) in read.chunks.iter_mut().enumerate() {
        let before = chunk.len();
        chunk.retain(|mark| {
            let it = mark.f == fingerprint;
            if it && !mark.r.is_empty() {
                from.push(mark.r.clone());
            }
            !it
        });
        if chunk.len() != before {
            changed.insert(number);
        }
    }
    if changed.is_empty() {
        return Ok(None);
    }
    write(vault, seen, read, &changed)?;
    Ok(Some(from))
}
