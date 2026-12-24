//! Without a vault, a clock that is set back before an isolation is lifted
//! opens nothing of the isolated time (`docs/SPEC.md`, "Isolation: was über
//! ein Terminal hinaus gilt", finding I3 of the audit of the isolation).
//!
//! Fails if the mark of a lifted isolation is the time of now alone again
//! (in `RecordStore::seal_plainly`, `through.max(newest)` back to
//! `through`): the entries of the isolated time are then later than the
//! mark, and a client reads them.

use std::path::Path;

use mimir_core::record::{read_record_line, AgentRecord, RecordLine, RecordSite, RecordStore};
use mimir_proto::{RecordEntry, RecordLevel};
use serde_json::json;

const MARK: &str = "0123456789abcdef0123456789abcdef";
const NOW: u64 = 1_800_000_000_000;
const MINUTE: u64 = 60 * 1000;

fn tool_use(command: &str) -> AgentRecord {
    let line = serde_json::to_vec(&json!({"v": 1, "mark": MARK, "record": {
        "event": "PostToolUse",
        "tool_name": "Bash",
        "subject": command,
        "tool_use_id": "toolu_01",
        "session_id": "0b7d1c9e-5a43-4f0e-9d2a-6c1e8f3b2a10",
        "duration_ms": 120,
    }}))
    .unwrap();
    match read_record_line(&line) {
        RecordLine::Record { record, .. } => *record,
        _ => panic!("a record line"),
    }
}

fn entry(pane: u64, time: u64, subject: &str) -> RecordEntry {
    tool_use(subject)
        .entry(RecordLevel::Actions, pane, &RecordSite::Local, time)
        .expect("kept at the level of what was done")
}

fn store(directory: &Path) -> RecordStore {
    RecordStore::open(&directory.join("record")).expect("a store")
}

fn subjects(store: &RecordStore, pane: u64, now: u64) -> Vec<String> {
    let told = store.read_for_client(pane, now, 50).unwrap();
    told.entries
        .iter()
        .map(|entry| entry.subject.clone().unwrap())
        .collect()
}

#[test]
fn a_clock_set_back_before_the_lifting_opens_nothing_of_the_isolated_time() {
    let place = tempfile::tempdir().unwrap();
    let store = store(place.path());
    // Isolated, and the agent works for half an hour.
    store.seal(4, true, NOW).unwrap();
    for minute in [1, 15, 30] {
        let at = NOW + minute * MINUTE;
        store.append(&entry(4, at, "during"), at).unwrap();
    }
    // The clock is set back by a day; then the user lifts the isolation.
    let set_back = NOW - 24 * 60 * MINUTE;
    store.seal(4, false, set_back).unwrap();

    assert_eq!(subjects(&store, 4, set_back + 1), [""; 0]);
    // Also for another run that reads the same files.
    let again = RecordStore::open(&place.path().join("record")).unwrap();
    assert_eq!(subjects(&again, 4, set_back + 1), [""; 0]);

    // What the agent does while the clock is still behind stays closed
    // (it cannot be told from the isolated time); what comes after the
    // newest entry of the isolated time is open.
    let behind = set_back + MINUTE;
    store.append(&entry(4, behind, "behind"), behind).unwrap();
    let after = NOW + 31 * MINUTE;
    store.append(&entry(4, after, "after"), after).unwrap();
    assert_eq!(subjects(&store, 4, after + 1), ["after"]);
}

/// The plain mark is never earlier than one that stands, as before.
#[test]
fn a_lifting_with_a_sound_clock_closes_up_to_now() {
    let place = tempfile::tempdir().unwrap();
    let store = store(place.path());
    store.append(&entry(5, NOW, "before"), NOW).unwrap();
    store.seal(5, true, NOW + 10).unwrap();
    store.seal(5, false, NOW + 40).unwrap();
    store.append(&entry(5, NOW + 40, "at"), NOW + 40).unwrap();
    store
        .append(&entry(5, NOW + 41, "after"), NOW + 41)
        .unwrap();

    assert_eq!(subjects(&store, 5, NOW + 50), ["after"]);
}
