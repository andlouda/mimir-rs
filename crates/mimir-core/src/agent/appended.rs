//! Only what was appended to a session file is read again (audit finding
//! A5).
//!
//! While the agent panel shows a working agent, its session file changes
//! with every block the agent writes, and the panel asks every second or
//! two. Read anew each time, the last four to five MiB of the file cross
//! the connection of an SSH host again and again, on the same connection
//! the terminal uses.
//!
//! So the end of the file that was read for a pane is kept, for a few
//! panes ([`KEPT_SESSIONS`]) and in memory only, and the next reading asks
//! the host for little more than what the file has grown by: the growth
//! the listing shows, a margin for what was written since the listing
//! ([`MARGIN_BYTES`]), and the last [`OVERLAP_BYTES`] of what is kept. The
//! new bytes are joined to the kept ones where those last bytes are found
//! in them, exactly once ([`joined`]). If they are not found (the file
//! grew by more than the margin, was written anew, or is another file),
//! the end is read whole as before. A wrong join would need a host that
//! lies about the content of the file, and such a host can say anything
//! about it anyway: what is read is data, shown as data.
//!
//! What is kept is what the panel of that pane shows at the same time: the
//! text of a session. It is never written anywhere, printed or handed to a
//! client, it goes with the pane, and a pane whose panel is not asked for
//! loses its place to one that is.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use mimir_proto::PaneId;

use crate::host::{HomePath, Host, HostError};

/// Of how many panes the end of the session is kept.
pub(crate) const KEPT_SESSIONS: usize = 4;
/// How many bytes at the end of what is kept must be found again in what
/// is read, for the two to be joined.
pub(crate) const OVERLAP_BYTES: usize = 1024;
/// How much more than the growth the listing shows is asked for: what the
/// agent wrote between the listing and the reading.
pub(crate) const MARGIN_BYTES: u64 = 64 << 10;

/// The end of one session file as it was read last.
struct Kept {
    file: HomePath,
    /// The size the listing showed when it was read.
    listed: u64,
    bytes: Vec<u8>,
    /// The bytes do not start where the file starts.
    inside: bool,
    /// When it was used last, by [`SessionEnds::uses`].
    used: u64,
}

/// What is kept is wiped when it goes (review finding AS-11): with its
/// pane, when another pane takes its place, when the pane is isolated,
/// and when a newer end replaces it. (The copy a reading hands out is the
/// text the panel shows at that moment and is not wiped here.)
impl Drop for Kept {
    fn drop(&mut self) {
        zeroize::Zeroize::zeroize(&mut self.bytes);
    }
}

/// The ends of the session files that are kept, by pane.
#[derive(Default)]
pub(crate) struct SessionEnds {
    kept: HashMap<PaneId, Kept>,
    uses: u64,
}

impl std::fmt::Debug for SessionEnds {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Never what is kept: the number of panes alone.
        formatter
            .debug_struct("SessionEnds")
            .field("panes", &self.kept.len())
            .finish()
    }
}

impl SessionEnds {
    /// Nothing of this pane is kept any more.
    pub(crate) fn forget(&mut self, pane: PaneId) {
        self.kept.remove(&pane);
    }

    fn take(&mut self, pane: PaneId, file: &HomePath) -> Option<Kept> {
        let kept = self.kept.remove(&pane)?;
        (kept.file == *file).then_some(kept)
    }

    fn put(&mut self, pane: PaneId, mut kept: Kept) {
        self.uses += 1;
        kept.used = self.uses;
        self.kept.insert(pane, kept);
        while self.kept.len() > KEPT_SESSIONS {
            // The one that was not asked for the longest goes.
            let Some(oldest) = self
                .kept
                .iter()
                .min_by_key(|(_, kept)| kept.used)
                .map(|(pane, _)| *pane)
            else {
                break;
            };
            self.kept.remove(&oldest);
        }
    }
}

/// The kept ends, shared with the questions about one pane, which run
/// away from the core.
pub(crate) type Ends = Arc<Mutex<SessionEnds>>;

/// How many bytes of the end of a file are asked for to continue what is
/// kept: `None` if the whole end (`whole` bytes) has to be read, because
/// the file is shorter than it was or asking for the rest would save
/// nothing.
pub(crate) fn wanted(kept_listed: u64, now_listed: u64, whole: u64) -> Option<u64> {
    let grown = now_listed.checked_sub(kept_listed)?;
    let want = grown
        .saturating_add(MARGIN_BYTES)
        .saturating_add(OVERLAP_BYTES as u64);
    (want < whole).then_some(want)
}

/// The kept end with what was appended since, from the bytes at the end of
/// the file as it is now. `None` if the last [`OVERLAP_BYTES`] of `kept`
/// are not found in `end` exactly once, or `kept` is shorter than that:
/// then nothing says where the two meet.
pub(crate) fn joined(kept: &[u8], end: &[u8]) -> Option<Vec<u8>> {
    if kept.len() < OVERLAP_BYTES || end.len() < OVERLAP_BYTES {
        return None;
    }
    let key = &kept[kept.len() - OVERLAP_BYTES..];
    let mut places = end
        .windows(OVERLAP_BYTES)
        .enumerate()
        .filter(|(_, window)| **window == *key)
        .map(|(at, _)| at);
    let at = places.next()?;
    if places.next().is_some() {
        return None;
    }
    let mut all = Vec::with_capacity(kept.len() + end.len() - at - OVERLAP_BYTES);
    all.extend_from_slice(kept);
    all.extend_from_slice(&end[at + OVERLAP_BYTES..]);
    Some(all)
}

/// Whether a join added at least what the listings say the file grew by.
pub(crate) fn grew_as_listed(kept_listed: u64, now_listed: u64, added: u64) -> bool {
    added >= now_listed.saturating_sub(kept_listed)
}

/// Lets go of the start of what is kept once it is longer than `most` by
/// more than `step`: in whole steps, so that the first turn that is shown
/// stays the first for a long while. True if something went.
pub(crate) fn shortened(bytes: &mut Vec<u8>, most: usize, step: usize) -> bool {
    if step == 0 || bytes.len() <= most.saturating_add(step) {
        return false;
    }
    let gone = (bytes.len() - most) / step * step;
    bytes.drain(..gone);
    true
}

/// The end of a session file for the panel of a pane, and whether it
/// starts inside the file: joined from what is kept and what was appended
/// where that can be done, read whole (`whole` bytes at most) otherwise.
/// `None` if the file is not there any more. `listed` is the size the
/// listing showed; `most` and `step` bound what is kept ([`shortened`]).
pub(super) async fn read(
    host: &dyn Host,
    ends: &Ends,
    pane: PaneId,
    file: &HomePath,
    listed: u64,
    (whole, most, step): (u64, usize, usize),
) -> Result<Option<(Vec<u8>, bool)>, HostError> {
    // A lock nobody can take any more keeps nothing; the file is read
    // whole then.
    let before = ends
        .lock()
        .ok()
        .and_then(|mut ends| ends.take(pane, file))
        // Too short to be found again: asking for the growth first would only
        // be one reading more.
        .filter(|kept| kept.bytes.len() >= OVERLAP_BYTES);
    let mut read = None;
    if let Some(before) = before {
        if let Some(want) = wanted(before.listed, listed, whole) {
            let Some(end) = host.read_file_end(file, want).await? else {
                return Ok(None);
            };
            if let Some(mut bytes) = joined(&before.bytes, &end) {
                // What was joined on must be at least what the file grew
                // by (review finding AS-10): fewer bytes mean that the
                // end of what is kept was found at a later place where
                // the same bytes stand again, and entries between are
                // missing. Then the end is read whole.
                let added = (bytes.len() - before.bytes.len()) as u64;
                if grew_as_listed(before.listed, listed, added) {
                    let cut = shortened(&mut bytes, most, step);
                    read = Some((bytes, before.inside || cut));
                }
            }
        }
    }
    let (bytes, inside) = match read {
        Some(read) => read,
        None => {
            let Some(bytes) = host.read_file_end(file, whole).await? else {
                return Ok(None);
            };
            // As many bytes as were asked for: there may be more before
            // them.
            let inside = u64::try_from(bytes.len()).unwrap_or(u64::MAX) >= whole;
            (bytes, inside)
        }
    };
    if let Ok(mut ends) = ends.lock() {
        ends.put(
            pane,
            Kept {
                file: file.clone(),
                listed,
                bytes: bytes.clone(),
                inside,
                used: 0,
            },
        );
    }
    Ok(Some((bytes, inside)))
}

#[cfg(test)]
#[path = "appended_tests.rs"]
mod tests;
