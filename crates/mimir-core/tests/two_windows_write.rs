//! Two windows of Mimir write to the same files (survey of the storage of 26
//! December 2026, S1; `docs/SPEC.md`, "Zeilen, die zwei Fenster schreiben").
//! The audit log could take it; the record of the agents, the index of the
//! seals and the list of the open sessions could lose something without a
//! word.

use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Barrier};

use mimir_core::open_sessions;
use mimir_core::record::{RecordError, RecordLimits, RecordStore};
use mimir_core::seal::{MemorySeals, Reading, Seals, MAX_SEALS, SESSION_KIND};
use mimir_core::sets::SET_KIND;
use mimir_core::store::Store;
use mimir_proto::{PaneId, RecordEntry, RecordScope};
use serde_json::json;

const NOW: u64 = 1_800_000_000_000;
const DAY: u64 = 24 * 60 * 60 * 1000;

/// Below the target directory: every line is brought to the disk.
fn outer() -> tempfile::TempDir {
    let base = Path::new(env!("CARGO_TARGET_TMPDIR"));
    std::fs::create_dir_all(base).unwrap();
    tempfile::tempdir_in(base).unwrap()
}

fn store(place: &Path, file_bytes: u64) -> RecordStore {
    let limits = RecordLimits {
        file_bytes,
        store_bytes: 256 << 20,
        age_ms: 30 * DAY,
    };
    RecordStore::with_limits(&place.join("record"), limits).expect("a store")
}

fn entry(subject: &str, time: u64) -> RecordEntry {
    RecordEntry {
        time,
        pane: 1,
        event: "PostToolUse".into(),
        tool_name: Some("Bash".into()),
        subject: Some(subject.into()),
        ..RecordEntry::default()
    }
}

fn read(store: &RecordStore) -> (Vec<String>, u32) {
    let scope = RecordScope::Pane { pane: PaneId(1) };
    let read = store.read(&scope, NOW, 5000).expect("it reads");
    let subjects = read.entries.into_iter().filter_map(|entry| entry.subject);
    (subjects.collect(), read.damaged)
}

fn file_of_pane(place: &Path) -> PathBuf {
    place.join("record").join("local").join("pane-1.jsonl")
}

/// Fails if `End::add` does not close a line a writer was cut off in: the
/// entry behind it was glued to it, and both were lost.
#[test]
fn a_line_that_was_cut_off_takes_no_other_with_it() {
    let place = outer();
    let record = store(place.path(), 1 << 20);
    record.append(&entry("before", NOW), NOW).unwrap();
    OpenOptions::new()
        .append(true)
        .open(file_of_pane(place.path()))
        .unwrap()
        .write_all(br#"{"time":1800000000000,"pane":1,"ev"#)
        .unwrap();
    record.append(&entry("after", NOW), NOW).unwrap();
    assert_eq!(read(&record), (vec!["before".into(), "after".into()], 1));
}

/// Two windows fill the files of one pane, which turn over many times.
/// Fails without the lock around `plain::append`: one moves a file over the
/// one the other has just made room with.
#[test]
fn two_windows_lose_no_line_while_the_files_turn_over() {
    const LINES: usize = 150;
    let place = outer();
    let windows = [store(place.path(), 4096), store(place.path(), 4096)];
    let begin = Barrier::new(windows.len());
    std::thread::scope(|scope| {
        for (window, record) in windows.iter().enumerate() {
            let begin = &begin;
            scope.spawn(move || {
                begin.wait();
                for line in 0..LINES {
                    // Each in an hour of its own: no budget stops it.
                    let at = NOW - DAY + (line as u64) * 1000;
                    let entry = RecordEntry {
                        pane: 1,
                        ..entry(&format!("{window}-{line:03}"), at)
                    };
                    record
                        .append(&entry, at + (line as u64) * 60 * 60 * 1000)
                        .unwrap();
                }
            });
        }
    });
    let (mut found, damaged) = read(&windows[0]);
    assert_eq!(damaged, 0);
    found.sort();
    let wanted: Vec<String> = (0..windows.len())
        .flat_map(|window| (0..LINES).map(move |line| format!("{window}-{line:03}")))
        .collect();
    assert_eq!(found, wanted);
}

/// Whoever rewrites or removes a file waits for the window that writes.
/// Fails if tidying, deleting or reading goes on without the lock.
#[test]
fn nothing_is_rewritten_or_removed_while_another_window_writes() {
    let place = outer();
    let record = store(place.path(), 1 << 20);
    let old = NOW - 40 * DAY;
    record.append(&entry("old", old), old).unwrap();
    record.append(&entry("new", NOW), old).unwrap();
    let file = file_of_pane(place.path());
    let before = std::fs::read(&file).unwrap();

    let other = std::fs::File::open(place.path().join("record")).unwrap();
    other.lock().unwrap();
    record.tidy(NOW);
    let all = RecordScope::All {};
    assert!(matches!(record.delete(&all), Err(RecordError::Io { .. })));
    assert!(record.append(&entry("lost", NOW), NOW).is_err());
    assert_eq!(std::fs::read(&file).unwrap(), before);
    other.unlock().unwrap();

    record.tidy(NOW);
    assert_eq!(read(&record).0, ["new"]);
    assert_eq!(record.delete(&all).unwrap(), 1);
}

fn sealed(place: &Arc<MemorySeals>, id: &str) -> bool {
    let seals = Seals::new(place.clone());
    let Reading::Open(opened) = seals.reading() else {
        panic!("the vault is open");
    };
    opened.holds(SET_KIND, id, &json!({"name": id}))
}

/// Fails if `Seals::change` writes the copy this window has of the index:
/// the seal the other window made in between is gone, and what the user gave
/// there gives nothing.
#[test]
fn a_window_takes_no_seal_of_another_one_away() {
    let place = MemorySeals::open();
    let (one, two) = (Seals::new(place.clone()), Seals::new(place.clone()));
    // Both have read the index by now.
    assert!(matches!(one.reading(), Reading::Open(_)));
    assert!(matches!(two.reading(), Reading::Open(_)));
    for (seals, id) in [(&one, "a"), (&two, "b"), (&one, "c")] {
        assert!(seals.seal_written(SET_KIND, id, &json!({"name": id})));
    }
    for id in ["a", "b", "c"] {
        assert!(sealed(&place, id), "{id}");
    }
    // A seal the other window made goes as well: the first one never read
    // it. Fails if `unseal` asks its own copy.
    assert!(two.seal_written(SET_KIND, "d", &json!({"name": "d"})));
    assert!(one.unseal(SET_KIND, "d"));
    assert!(!sealed(&place, "d") && sealed(&place, "b"));
}

/// Fails if the 301st seal is told as made, or if nothing says that there is
/// no room.
#[test]
fn a_full_index_refuses_and_says_so() {
    let place = MemorySeals::open();
    let seals = Seals::new(place.clone());
    for number in 0..MAX_SEALS {
        assert!(!seals.is_full(), "{number}");
        let id = format!("{number}");
        assert!(seals.seal_written(SET_KIND, &id, &json!({"name": id})));
    }
    assert!(seals.is_full());
    assert!(!seals.seal_written(SET_KIND, "more", &json!({"name": "more"})));
    assert!(!sealed(&place, "more"));
    // One that has its seal can change, and one that goes makes room.
    assert!(seals.seal_written(SET_KIND, "0", &json!({"name": "0"})));
    assert!(seals.unseal(SET_KIND, "1"));
    assert!(!seals.is_full());
}

/// Fails if the list leaves an entry out that does not read and says nothing.
#[test]
fn a_remembered_session_that_does_not_read_is_named() {
    let place = tempfile::tempdir().unwrap();
    let store = Store::open(place.path()).unwrap();
    let good = json!({
        "profile": null, "session": "mimir-1", "isolated": true
    });
    let kind = SESSION_KIND;
    for id in [
        "aa11aa11aa11aa11aa11aa11aa11aa11",
        "bb11bb11bb11bb11bb11bb11bb11bb11",
    ] {
        store.put(kind, id, &good).unwrap();
    }
    assert!(open_sessions::unreadable(&store).unwrap().is_empty());
    let named = open_sessions::of_this_device(&store).unwrap().len();
    assert_eq!(named, 2, "the entry has the form of one");

    let broken = place
        .path()
        .join(kind)
        .join("aa11aa11aa11aa11aa11aa11aa11aa11.json");
    std::fs::write(&broken, b"{ no entry").unwrap();
    // Not one of Mimir's: nobody is told of it.
    std::fs::write(place.path().join(kind).join("notes.json"), b"mine").unwrap();
    let id = "cc11cc11cc11cc11cc11cc11cc11cc11";
    let mut unsound = good.clone();
    unsound["session"] = json!("a\u{1b}b");
    store.put(kind, id, &unsound).unwrap();

    let mut files = open_sessions::unreadable(&store).unwrap();
    files.sort();
    assert_eq!(files.len(), 2, "{files:?}");
    assert_eq!(files[0], broken);
    assert!(files[1].ends_with(format!("{id}.json")));
    assert_eq!(open_sessions::of_this_device(&store).unwrap().len(), 1);
}
