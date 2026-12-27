//! Two windows of Mimir write to the same files (survey of the storage of 26
//! December 2026, S1; `docs/SPEC.md`, "Zeilen, die zwei Fenster schreiben").
//! The audit log could take it; the record of the agents, the index of the
//! seals and the list of the open sessions could lose something without a
//! word.

use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Barrier, Mutex, Weak};

use mimir_core::open_sessions;
use mimir_core::record::{
    AnewStep, ChangeSecret, RecordError, RecordLimits, RecordStore, RecordVault,
};
use mimir_core::seal::{
    Changing, MemorySeals, Reading, SealVault, Seals, VaultUnreadable, MAX_SEALS, PATTERN_KIND,
    SESSION_KIND, STRICT_NAME,
};
use mimir_core::secrets::{HeldCopy, Secret, SecretError, VaultState};
use mimir_core::sets::SET_KIND;
use mimir_core::store::Store;
use mimir_proto::{PaneId, RecordEntry, RecordScope};
use serde_json::json;
use zeroize::Zeroizing;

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
        tool: Some("Bash".into()),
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

/// What another window does right after this one has read.
type Meanwhile = Mutex<Option<Box<dyn FnOnce() + Send>>>;

fn meanwhile(what: &Meanwhile) {
    let other = what.lock().unwrap().take();
    if let Some(other) = other {
        other();
    }
}

/// The part of an open vault that the record uses, for two windows.
#[derive(Default)]
struct Shared {
    key: Mutex<Option<Vec<u8>>>,
    marks: Mutex<Option<Vec<u8>>>,
    /// What a new key of the vault made of the keys before.
    retired: Mutex<Vec<Vec<u8>>>,
    after_key: Meanwhile,
    after_marks: Meanwhile,
}

fn changed(there: &Mutex<Option<Vec<u8>>>, change: &mut ChangeSecret<'_>) -> bool {
    let mut there = there.lock().unwrap();
    let after = change(there.clone().map(Secret::new).as_ref());
    let is_new = after.is_some();
    if let Some(after) = after {
        *there = Some(after.expose().to_vec());
    }
    is_new
}

impl RecordVault for Shared {
    fn is_set_up(&self) -> bool {
        true
    }
    fn record_key(&self) -> Result<Option<Secret>, SecretError> {
        let key = self.key.lock().unwrap().clone();
        meanwhile(&self.after_key);
        Ok(key.map(Secret::new))
    }
    fn change_record_key(&self, change: &mut ChangeSecret<'_>) -> Result<bool, SecretError> {
        Ok(changed(&self.key, change))
    }
    fn retired_record_keys(&self) -> Result<Vec<(u64, Secret)>, SecretError> {
        let retired = self.retired.lock().unwrap().clone();
        Ok((1..).zip(retired.into_iter().map(Secret::new)).collect())
    }
    fn isolation_marks(&self) -> Result<Option<Secret>, SecretError> {
        let marks = self.marks.lock().unwrap().clone();
        meanwhile(&self.after_marks);
        Ok(marks.map(Secret::new))
    }
    fn change_isolation_marks(&self, change: &mut ChangeSecret<'_>) -> Result<bool, SecretError> {
        Ok(changed(&self.marks, change))
    }
}

fn sealed_window(place: &Path, vault: &Arc<Shared>) -> Arc<RecordStore> {
    let vault: Arc<dyn RecordVault> = vault.clone();
    let place = place.join("record");
    Arc::new(RecordStore::with_vault(&place, RecordLimits::default(), Some(vault)).unwrap())
}

/// Review of 27 December 2026, L1. Two windows open a vault that has no key
/// for the record yet. Fails if each keeps the one it made: what the loser
/// sealed never opens again.
#[test]
fn two_windows_make_one_key_for_the_record() {
    let place = outer();
    let vault = Arc::new(Shared::default());
    let windows = [0, 1].map(|_| sealed_window(place.path(), &vault));
    let other = windows[1].clone();
    *vault.after_key.lock().unwrap() = Some(Box::new(move || {
        other.unlocked().unwrap();
        other.append(&entry("other", NOW), NOW).unwrap();
    }));
    windows[0].unlocked().unwrap();
    windows[0].append(&entry("own", NOW), NOW).unwrap();
    let scope = RecordScope::Pane { pane: PaneId(1) };
    let read = windows[0].read(&scope, NOW, 10).unwrap();
    assert_eq!((read.entries.len(), read.unopened, read.damaged), (2, 0, 0));
}

/// The same for the marks of isolation: fails if the mark of the other window
/// is written over in the vault.
#[test]
fn the_marks_of_two_windows_are_both_kept_in_the_vault() {
    let place = outer();
    let vault = Arc::new(Shared::default());
    let windows = [0, 1].map(|_| sealed_window(place.path(), &vault));
    for window in &windows {
        window.unlocked().unwrap();
    }
    let other = windows[1].clone();
    *vault.after_marks.lock().unwrap() = Some(Box::new(move || {
        other.seal(2, true, NOW).unwrap();
    }));
    windows[0].seal(1, true, NOW).unwrap();
    let kept = vault.marks.lock().unwrap().clone().unwrap();
    let kept: serde_json::Value = serde_json::from_slice(&kept).unwrap();
    let panes: Vec<&String> = kept["panes"].as_object().unwrap().keys().collect();
    assert_eq!(panes, ["1", "2"]);
}

/// The seals of two windows, one of which seals something right after the
/// other has looked at the list beside the index.
struct Beside {
    place: Arc<MemorySeals>,
    after_strict: Meanwhile,
}

impl SealVault for Beside {
    fn state(&self) -> VaultState {
        self.place.state()
    }
    fn is_open(&self) -> bool {
        self.place.is_open()
    }
    fn rollback_checked(&self) -> bool {
        self.place.rollback_checked()
    }
    fn get(&self, name: &str) -> Result<Option<Zeroizing<Vec<u8>>>, VaultUnreadable> {
        let value = self.place.get(name);
        if name == STRICT_NAME {
            meanwhile(&self.after_strict);
        }
        value
    }
    fn put(&self, name: &str, value: &[u8]) -> Result<(), VaultUnreadable> {
        self.place.put(name, value)
    }
    fn change(&self, name: &str, change: &mut Changing<'_>) -> Result<bool, VaultUnreadable> {
        self.place.change(name, change)
    }
    fn tell_on_lock(&self, listener: Weak<dyn HeldCopy>) {
        self.place.tell_on_lock(listener);
    }
}

/// The same for the list of what restricts, which the seals begin anew from.
/// Fails if an older list written last stays.
#[test]
fn the_list_beside_the_index_ends_as_the_index_does() {
    let place = MemorySeals::open();
    let beside = Arc::new(Beside {
        place: place.clone(),
        after_strict: Mutex::new(None),
    });
    let one = Seals::new(beside.clone());
    let two = Arc::new(Seals::new(place.clone()));
    let pattern = |name: &str| json!({"pattern": name});
    assert!(one.seal_written(PATTERN_KIND, "first", &pattern("first")));
    let other = two.clone();
    let of_other = pattern("other");
    *beside.after_strict.lock().unwrap() = Some(Box::new(move || {
        assert!(other.seal_written(PATTERN_KIND, "other", &of_other));
    }));
    assert!(one.seal_written(PATTERN_KIND, "own", &pattern("own")));
    let list = String::from_utf8(place.get_raw(STRICT_NAME).unwrap()).unwrap();
    for id in ["first", "own", "other"] {
        assert!(list.contains(&format!("\"{id}\"")), "{id}: {list}");
    }
}

/// The same for the numbers beside the record: each window wrote what it had
/// read at its start and its own. And what is counted is counted once.
#[test]
fn the_notes_of_two_windows_add_up() {
    let place = outer();
    let window = || store(place.path(), 1 << 20).with_kept_notes();
    let windows = [window(), window()];
    let record = std::fs::File::open(place.path().join("record")).unwrap();
    record.lock().unwrap();
    for (count, window) in windows.iter().enumerate() {
        for line in 0..=count as u64 {
            // Each in an hour of its own: written beside the record at once.
            let at = NOW + line * DAY;
            assert!(window.append(&entry("held", at), at).is_err());
        }
    }
    drop(record);
    // M3 of the review: an entry that was not written is counted and said.
    let told = windows[1].limited();
    assert_eq!(told.len(), 1);
    assert_eq!((told[0].pane, told[0].note.unwritten), (Some(1), 2));
    assert_eq!(told[0].note.unwritten_at, Some(NOW + DAY));
    assert_eq!(told[0].note.over_budget, 0, "another reason");
    let next = window().earlier();
    assert_eq!((next.unwritten, next.unwritten_at), (3, Some(NOW + DAY)));
}

/// One window is locked while another gives the vault a new key, twice. The
/// key it sealed to before is one the vault retired, and not the newest.
///
/// Fails if `RecordStore::key_kept` takes the key of this run for a swapped
/// one unless it is the newest retired key: the log would say that somebody
/// changed `record.pub`.
#[test]
fn a_window_that_missed_two_new_keys_of_the_vault_reads_no_swap() {
    let place = outer();
    let vault = Arc::new(Shared::default());
    let windows = [0, 1].map(|_| sealed_window(place.path(), &vault));
    windows[0].unlocked().unwrap();
    windows[1].unlocked().unwrap();
    windows[1].append(&entry("own", NOW), NOW).unwrap();
    for _ in 0..2 {
        let old = vault.key.lock().unwrap().take().expect("a key to retire");
        vault.retired.lock().unwrap().push(old);
        windows[0].unlocked().unwrap();
    }
    windows[1].unlocked().unwrap();
    assert_eq!(windows[1].take_key_finding(), None);
    let scope = RecordScope::Pane { pane: PaneId(1) };
    let read = windows[1].read(&scope, NOW, 10).unwrap();
    assert_eq!((read.entries.len(), read.unopened, read.damaged), (1, 0, 0));
}

/// Two windows make the key of an orphaned record anew at the same moment.
///
/// Fails if `RecordStore::make_key_anew` writes over a key that another
/// window made since this one looked: what was sealed to it would never open
/// again.
#[test]
fn a_key_another_window_made_anew_is_not_written_over() {
    let place = outer();
    let vault = Arc::new(Shared::default());
    sealed_window(place.path(), &vault).unlocked().unwrap();
    *vault.key.lock().unwrap() = None;
    let windows = [0, 1].map(|_| sealed_window(place.path(), &vault));
    let other = windows[1].clone();
    *vault.after_key.lock().unwrap() = Some(Box::new(move || {
        other.make_key_anew(NOW).unwrap();
    }));
    let refused = windows[0].make_key_anew(NOW);
    assert!(matches!(refused, Err((AnewStep::NotNeeded, _))));
    let made = vault.key.lock().unwrap().clone();
    windows[0].unlocked().unwrap();
    assert_eq!(*vault.key.lock().unwrap(), made);
}
