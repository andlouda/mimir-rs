//! A record that lacks something never says that it is whole (`super`;
//! finding N2 of the review of 27 December 2026).
//!
//! A write is made to fail by a directory in the place of the file: the
//! same failure for the writer as a full disk, for this one entry.

use std::path::{Path, PathBuf};
use std::time::Duration;

use mimir_proto::IsolatedHow;

use crate::isolated_panes::pane_records::{horizon_of, HORIZON_ID, KIND};
use crate::isolated_panes::{IsolatedPanes, Place, Unknown};

fn opened(directory: &Path) -> IsolatedPanes {
    IsolatedPanes::of(Place::of_directory(Some(directory)))
}

/// Notes that a pane is isolated, in a session if one is named.
fn isolated(panes: &IsolatedPanes, pane: u64, session: Option<&str>, now_ms: u64) -> Vec<String> {
    let session = session.map(str::to_owned);
    let ids = panes.note(pane, session, None, Some(IsolatedHow::User), now_ms);
    assert_eq!(ids.len(), 1, "one entry to write");
    ids
}

/// Keeps an entry from being written until [`Blocked::free`].
struct Blocked {
    file: PathBuf,
    before: Option<Vec<u8>>,
}

impl Blocked {
    fn entry(place: &Path, id: &str) -> Self {
        let file = place.join(KIND).join(format!("{id}.json"));
        let before = std::fs::read(&file).ok();
        if before.is_some() {
            std::fs::remove_file(&file).unwrap();
        }
        std::fs::create_dir_all(file.join("in the way")).unwrap();
        Self { file, before }
    }

    /// The disk is as if the write had failed and nothing else happened.
    fn free(self) {
        std::fs::remove_dir_all(&self.file).unwrap();
        if let Some(before) = self.before {
            std::fs::write(&self.file, before).unwrap();
        }
    }
}

/// The start after a run that ended without a word and owed something: what
/// was before is not known, and that is said once.
fn begins_anew(place: &Path, before: u64) {
    let next = opened(place);
    assert!(next.begun_anew_to_say(), "told in this run too");
    next.said_begun_anew();
    assert!(!next.begun_anew_to_say(), "and once");
    let since = next.speaks_since().expect("whole from here on");
    assert!(since > before, "what was before is not known");
}

fn a_moment() {
    std::thread::sleep(Duration::from_millis(5));
}

/// The scenario of the finding, with the first isolation there ever was.
/// Fails if `write` leaves the record as it was where an entry was not
/// written, and if a start does not say so of a folder that is empty
/// (`Store::has_kind` taken out of `begin_the_record`).
#[test]
fn an_isolation_that_was_not_written_is_not_known_to_the_next_run() {
    let place = tempfile::tempdir().unwrap();
    let panes = opened(place.path());
    assert!(!panes.begun_anew_to_say(), "the first start of all");
    let before = panes.speaks_since().expect("whole");
    let ids = isolated(&panes, 3, Some("pane-3"), 1_000);
    let blocked = Blocked::entry(place.path(), &ids[0]);
    assert!(!panes.write(&ids), "whoever asked is told");
    blocked.free();
    // Nor does the run itself take the record for whole.
    assert_eq!(panes.records(), Err(Unknown::LetGo));
    drop(panes);

    a_moment();
    begins_anew(place.path(), before);
}

/// The same for an entry that is there and is to say something new: the
/// count of the files fits. Fails if only a new entry takes the word away
/// (`settle` left out of `write`).
#[test]
fn a_change_of_an_entry_that_was_not_written_is_not_known_either() {
    let place = tempfile::tempdir().unwrap();
    let panes = opened(place.path());
    let before = panes.speaks_since().expect("whole");
    let ids = isolated(&panes, 3, None, 1_000);
    assert!(panes.write(&ids));
    // The isolated pane has entered a session: without this entry the next
    // run would take its isolation for one that ended with the pane.
    let ids = isolated(&panes, 3, Some("pane-3"), 2_000);
    let blocked = Blocked::entry(place.path(), &ids[0]);
    assert!(!panes.write(&ids));
    blocked.free();
    drop(panes);

    a_moment();
    begins_anew(place.path(), before);
}

/// The run ends between the count and the entry. Fails if `count_first`
/// does not write the count, which is what makes it safe to be cut off
/// there.
#[test]
fn a_run_cut_off_behind_the_count_leaves_a_record_that_is_not_whole() {
    let place = tempfile::tempdir().unwrap();
    let panes = opened(place.path());
    let before = panes.speaks_since().expect("whole");
    let ids = isolated(&panes, 3, Some("pane-3"), 1_000);
    let Place::Open(store) = &panes.place else {
        panic!("the place is open");
    };
    assert!(panes.count_first(store, &ids));
    drop(panes);

    a_moment();
    begins_anew(place.path(), before);
}

/// What is owed is written with the next write, whoever asks for that, and
/// then the record is whole again. Fails if `write` tries its own entries
/// alone, if it blames a later one for an older failure, or if `settle`
/// does not give the word back.
#[test]
fn what_is_owed_is_written_later_and_the_record_is_whole_again() {
    let place = tempfile::tempdir().unwrap();
    let panes = opened(place.path());
    let since = panes.speaks_since().expect("whole");
    let first = isolated(&panes, 3, Some("pane-3"), 1_000);
    let blocked = Blocked::entry(place.path(), &first[0]);
    assert!(!panes.write(&first));
    // Another pane, while the first is still owed: its own entry stands.
    let second = isolated(&panes, 4, Some("pane-4"), 2_000);
    assert!(panes.write(&second), "told once, for the first");
    blocked.free();
    assert_eq!(panes.records(), Err(Unknown::LetGo));
    // As at the end of the core: nothing new, only what is owed.
    assert!(panes.write(&[]));
    assert_eq!(panes.records().expect("known").records.len(), 2);
    drop(panes);

    let next = opened(place.path());
    assert!(!next.begun_anew_to_say());
    assert_eq!(next.speaks_since(), Some(since));
    assert!(next.begins_isolated(None, "pane-3"));
    assert!(next.begins_isolated(None, "pane-4"));
}

/// Finding N4: the count is a number out of a file. Fails if one that has
/// no room left stops the task that writes a mark.
#[test]
fn a_count_without_room_left_does_not_stop_a_write() {
    let place = tempfile::tempdir().unwrap();
    let panes = opened(place.path());
    let Place::Open(store) = &panes.place else {
        panic!("the place is open");
    };
    let mut horizon = horizon_of(store).expect("whole");
    horizon.entries = u64::MAX;
    store.put(KIND, HORIZON_ID, &horizon).unwrap();
    let ids = isolated(&panes, 3, Some("pane-3"), 1_000);
    assert!(panes.write(&ids));
    assert_eq!(panes.records(), Err(Unknown::LetGo), "it does not fit");
}
