//! Entries of a pane that came too fast ([`super::MAX_PER_SECOND`]) are not
//! recorded, and the record says how many (`docs/SPEC.md`, "Zu viele auf
//! einmal").
//!
//! They are counted while they come. Once a second went by without one, or
//! once in [`SAID_EVERY`] where they do not stop, the pane gets an entry of
//! Mimir's own making ([`TOO_MANY_EVENT`]) with their number as its subject.
//! No host can send such an entry: the event is none a line may have
//! ([`super::RECORD_EVENTS`]).

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use mimir_proto::RecordEntry;

use super::RecordStore;

/// The event of the entry; its subject is the number.
pub const TOO_MANY_EVENT: &str = "TooMany";
/// How often it is said while they go on coming.
pub const SAID_EVERY: Duration = Duration::from_secs(60);
/// How long none may have come for them to be over.
const OVER_AFTER: Duration = Duration::from_secs(1);

/// Entries of one pane that were not recorded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Missed {
    pub pane: u64,
    profile: Option<String>,
    pub entries: u64,
}

impl Missed {
    /// Never `from_host`: Mimir counted them itself.
    fn entry(&self, time: u64) -> RecordEntry {
        RecordEntry {
            time,
            pane: self.pane,
            profile: self.profile.clone(),
            event: TOO_MANY_EVENT.to_owned(),
            subject: Some(self.entries.to_string()),
            ..RecordEntry::default()
        }
    }
}

#[derive(Debug)]
struct Coming {
    missed: Missed,
    first: Instant,
    last: Instant,
}

/// What came too fast and is not said yet, by pane.
#[derive(Debug, Default)]
pub struct TooMany {
    panes: BTreeMap<u64, Coming>,
}

impl TooMany {
    /// This entry was not taken.
    pub fn refused(&mut self, entry: &RecordEntry, now: Instant) {
        let coming = self.panes.entry(entry.pane).or_insert_with(|| Coming {
            missed: Missed {
                pane: entry.pane,
                profile: entry.profile.clone(),
                entries: 0,
            },
            first: now,
            last: now,
        });
        coming.missed.entries = coming.missed.entries.saturating_add(1);
        coming.last = now;
    }

    /// Those that are to be said now, each once.
    pub fn due(&mut self, now: Instant) -> Vec<Missed> {
        let is_due = |coming: &Coming| {
            now.duration_since(coming.last) >= OVER_AFTER
                || now.duration_since(coming.first) >= SAID_EVERY
        };
        let due: Vec<u64> = self
            .panes
            .iter()
            .filter(|(_, coming)| is_due(coming))
            .map(|(pane, _)| *pane)
            .collect();
        due.iter()
            .filter_map(|pane| self.panes.remove(pane))
            .map(|coming| coming.missed)
            .collect()
    }

    /// All of them: the run ends.
    pub fn rest(&mut self) -> Vec<Missed> {
        let panes = std::mem::take(&mut self.panes);
        panes.into_values().map(|coming| coming.missed).collect()
    }
}

impl RecordStore {
    /// Says in the record of a pane how many of its entries came too fast, and
    /// counts them with the others that were not stored
    /// ([`RecordStore::limited`]), also where the entry itself cannot be
    /// written.
    pub fn too_many(&self, missed: &Missed, now_ms: u64) {
        {
            let mut turn = self.turn();
            let first = turn
                .notes
                .counted_more(missed.pane, missed.entries, now_ms);
            self.keep_notes_soon(&mut turn, first);
        }
        // One that cannot be written is counted there.
        let _ = self.append(&missed.entry(now_ms), now_ms);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(pane: u64) -> RecordEntry {
        RecordEntry {
            pane,
            event: "PostToolUse".to_owned(),
            ..RecordEntry::default()
        }
    }

    /// Fails if what came too fast is forgotten, said twice, said while it
    /// still comes, or never said where it does not stop.
    #[test]
    fn what_came_too_fast_is_said_once_it_is_over_or_once_a_minute() {
        let mut too_many = TooMany::default();
        let start = Instant::now();
        let at = |ms: u64| start + Duration::from_millis(ms);
        assert_eq!(too_many.due(start), []);
        for ms in 0..30 {
            too_many.refused(&entry(1), at(ms));
        }
        too_many.refused(&entry(2), at(900));
        assert_eq!(too_many.due(at(1_000)), []);
        let said = |missed: Vec<Missed>| -> Vec<(u64, u64)> {
            missed.iter().map(|one| (one.pane, one.entries)).collect()
        };
        assert_eq!(said(too_many.due(at(1_100))), [(1, 30)]);
        assert_eq!(said(too_many.due(at(1_900))), [(2, 1)]);
        assert_eq!(too_many.due(at(9_000)), []);
        // Without a pause: every half second one, for more than a minute.
        let mut told = Vec::new();
        for half in 0..125 {
            too_many.refused(&entry(1), at(10_000 + half * 500));
            told.extend(said(too_many.due(at(10_000 + half * 500))));
        }
        assert_eq!(told, [(1, 121)]);
        // The end takes the rest.
        assert_eq!(said(too_many.rest()), [(1, 4)]);
        assert_eq!(too_many.rest(), []);
    }
}
