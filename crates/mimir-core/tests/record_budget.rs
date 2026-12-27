//! What is kept of the record never depends on how much is sent (finding
//! M5 of the audit of the hooks on hosts, "The recorded party can wash its
//! own record"; "Aufzeichnung der Agenten" in docs/SPEC.md): a budget of
//! bytes per pane and hour, room made by bytes and never for an entry of
//! the last day, and nothing pushed out by a size without a word in the
//! log of hooks first.
//!
//! No test here waits or looks at a clock: every time is passed in. The
//! stores have files of 4096 bytes, so the budget of an hour is 1024 bytes
//! and a pane keeps 40960; the arithmetic alone is tested in
//! `record/budget.rs`.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use mimir_core::audit::{AuditLog, ReadEntry, ReadOutcome, HOOK, HOOK_CLIENT};
use mimir_core::record::budget::{hour_bytes, kept_at_rotation, HOUR_MS};
use mimir_core::record::{
    read_record_line, AuditDrops, ChangeSecret, DropLog, Limited, RecordLimits, RecordLine,
    RecordSite, RecordStore, RecordVault, DROPPED_WORD, MAX_WAITING_BYTES,
};
use mimir_core::secrets::{Secret, SecretError};
use mimir_proto::{PaneId, RecordEntry, RecordLevel, RecordScope};
use serde_json::json;

const MARK: &str = "0123456789abcdef0123456789abcdef";
const DAY: u64 = 24 * HOUR_MS;
/// The start of an hour of the clock.
const NOW: u64 = 1_800_000_000_000;
const FILE: u64 = 4096;

/// A directory for one test, below the target directory: `/tmp` is an SD
/// card on the development machine, and the log brings every entry to the
/// disk.
fn outer() -> tempfile::TempDir {
    let base = Path::new(env!("CARGO_TARGET_TMPDIR"));
    std::fs::create_dir_all(base).unwrap();
    tempfile::tempdir_in(base).unwrap()
}

fn limits(store_bytes: u64) -> RecordLimits {
    RecordLimits {
        file_bytes: FILE,
        store_bytes,
        age_ms: 30 * DAY,
    }
}

fn plain_store(place: &Path, store_bytes: u64) -> RecordStore {
    RecordStore::with_limits(&place.join("record"), limits(store_bytes)).expect("a store")
}

fn entry(pane: u64, time: u64, subject: &str) -> RecordEntry {
    let line = serde_json::to_vec(&json!({"v": 1, "mark": MARK, "record": {
        "event": "PostToolUse",
        "tool_name": "Bash",
        "subject": subject,
    }}))
    .unwrap();
    let RecordLine::Record { record, .. } = read_record_line(&line) else {
        panic!("a record line");
    };
    record
        .entry(RecordLevel::Actions, pane, &RecordSite::Local, time)
        .expect("kept at the level of what was done")
}

fn subjects(store: &RecordStore, pane: u64, now: u64) -> Vec<String> {
    store
        .read(&RecordScope::Pane { pane: PaneId(pane) }, now, 5000)
        .unwrap()
        .entries
        .iter()
        .map(|entry| entry.subject.clone().unwrap_or_default())
        .collect()
}

fn note(store: &RecordStore, pane: Option<u64>) -> Option<Limited> {
    store
        .limited()
        .into_iter()
        .find(|limited| limited.pane == pane)
}

/// The bytes of every regular file below a directory.
fn bytes_below(path: &Path) -> u64 {
    let mut sum = 0;
    for item in std::fs::read_dir(path).into_iter().flatten().flatten() {
        let path = item.path();
        if path.is_dir() {
            sum += bytes_below(&path);
        } else {
            sum += std::fs::metadata(&path).map_or(0, |seen| seen.len());
        }
    }
    sum
}

/// The entries `record_dropped` of a log.
fn dropped_in(log: &AuditLog) -> Vec<ReadEntry> {
    log.recent(1000)
        .unwrap()
        .entries
        .into_iter()
        .filter(|entry| entry.tool == DROPPED_WORD)
        .collect()
}

/// A log that takes nothing.
struct Deaf;

impl DropLog for Deaf {
    fn dropped(&self, _pane: Option<u64>, _entries: u64, _now_ms: u64) -> bool {
        false
    }
}

/// A log that keeps what it was told, in memory.
#[derive(Default)]
struct Told(Mutex<Vec<(Option<u64>, u64, u64)>>);

impl DropLog for Told {
    fn dropped(&self, pane: Option<u64>, entries: u64, now_ms: u64) -> bool {
        self.0.lock().unwrap().push((pane, entries, now_ms));
        true
    }
}

/// How many lines a pane sends in each of its sixty hours.
const LINES: u64 = 40;

/// Sixty hours of a pane that sends [`LINES`] lines of one length in each:
/// more than the budget of every hour, and more in all than a pane keeps.
fn sixty_hours(store: &RecordStore, pane: u64) {
    for hour in 0..60u64 {
        for line in 0..LINES {
            let time = NOW + hour * HOUR_MS + line;
            store
                .append(&entry(pane, time, &format!("h{hour:02}-{line:02}")), time)
                .unwrap();
        }
    }
}

// Fails without the call of `self.charged(..)` in the plain branch of
// `RecordStore::append` (everything sent would be stored), and with one
// budget for all panes in `Budget::take` (pane 2 would get nothing).
#[test]
fn a_flood_within_an_hour_stores_the_budget_and_counts_the_rest_for_its_pane_alone() {
    let place = outer();
    let store = plain_store(place.path(), 256 << 20);
    for at in 0..300 {
        store
            .append(&entry(1, NOW + at, &format!("flood {at:03}")), NOW + at)
            .unwrap();
    }
    // What is on disk is the budget of one hour at most, whatever came.
    let kept = bytes_below(&place.path().join("record"));
    assert!(kept > 0 && kept <= hour_bytes(FILE), "{kept}");
    let stored = subjects(&store, 1, NOW + 300);
    assert_eq!(stored.first().map(String::as_str), Some("flood 000"));
    let counted = note(&store, Some(1)).expect("a note of pane 1").note;
    assert_eq!(counted.over_budget, 300 - stored.len() as u64);
    assert_eq!(counted.over_budget_at, Some(NOW + 299));
    assert_eq!(counted.pushed_out, 0);

    // Another pane, in the same moment, has its own hour.
    store
        .append(&entry(2, NOW + 300, "other pane"), NOW + 300)
        .unwrap();
    assert_eq!(subjects(&store, 2, NOW + 300), ["other pane"]);
    assert_eq!(note(&store, Some(2)), None);
    // And the flood of pane 2 takes nothing from pane 1.
    for at in 0..300 {
        store
            .append(&entry(2, NOW + 301 + at, "more"), NOW + 301 + at)
            .unwrap();
    }
    assert_eq!(subjects(&store, 1, NOW + 700), stored);

    // The next hour of the clock has a budget again.
    let next = NOW + HOUR_MS;
    store.append(&entry(1, next, "next hour"), next).unwrap();
    assert_eq!(
        subjects(&store, 1, next).last().map(String::as_str),
        Some("next hour")
    );
}

// Fails without the call of `self.charged(..)` in `RecordStore::append`:
// 1200 lines are 30 times what a pane keeps, and the first entry would go
// with the first files (as it did before finding M5, when the older half
// went with every full file).
#[test]
fn older_entries_of_a_pane_survive_a_flood_of_a_day() {
    let place = outer();
    let store = plain_store(place.path(), 256 << 20);
    store.append(&entry(4, NOW, "the deed"), NOW).unwrap();
    for hour in 1..=24u64 {
        for line in 0..50u64 {
            let time = NOW + hour * HOUR_MS + line;
            store.append(&entry(4, time, "noise"), time).unwrap();
        }
    }
    let end = NOW + 25 * HOUR_MS;
    let stored = subjects(&store, 4, end);
    assert_eq!(stored.first().map(String::as_str), Some("the deed"));
    // A day of flood is 24 budgets, and that is less than a pane keeps
    // before its oldest file goes.
    let kept = bytes_below(&place.path().join("record"));
    assert!(kept <= 25 * hour_bytes(FILE), "{kept}");
    assert!(25 * hour_bytes(FILE) <= kept_at_rotation(FILE));
    let counted = note(&store, Some(4)).expect("a note of pane 4").note;
    assert_eq!(counted.pushed_out, 0);
    assert_eq!(counted.over_budget, 1 + 24 * 50 - stored.len() as u64);
}

// Fails without `store.tell_drop(..)` in `plain::rotate` (nothing is told),
// with a count of files in the place of `budget::to_drop` there (an entry
// of the last day goes), and without `turn.notes.pushed_out(..)` in
// `RecordStore::tell_drop` (the page has nothing to say).
#[test]
fn a_pane_makes_room_by_bytes_tells_the_log_first_and_keeps_the_last_day() {
    let place = outer();
    let log = Arc::new(AuditLog::open(&place.path().join("audit")).expect("the log opens"));
    let store =
        plain_store(place.path(), 256 << 20).with_drop_log(AuditDrops::into_log(Some(log.clone())));
    sixty_hours(&store, 5);
    let end = NOW + 60 * HOUR_MS;
    let stored = subjects(&store, 5, end);
    // The same lines every hour: as many of each hour were stored as of
    // the last one.
    let per_hour = stored
        .iter()
        .filter(|line| line.starts_with("h59-"))
        .count();
    assert!(per_hour > 0 && per_hour < LINES as usize, "{per_hour}");

    // Room was made, and every time the log was told first: the pane, how
    // many, and nothing else.
    let told = dropped_in(&log);
    assert!(!told.is_empty());
    for entry in &told {
        assert_eq!(entry.role, HOOK);
        assert_eq!(entry.client, HOOK_CLIENT);
        assert_eq!(entry.pane, Some(5));
        assert_eq!(entry.profile, None);
        assert_eq!(entry.outcome, ReadOutcome::Done);
        assert!(entry.count.is_some_and(|count| count > 0));
        assert!(
            entry.time > NOW + 24 * HOUR_MS,
            "room before a day was full"
        );
    }
    let pushed_out: u64 = told.iter().filter_map(|entry| entry.count).sum();
    let noted = note(&store, Some(5)).expect("a note of pane 5").note;
    assert_eq!(noted.pushed_out, pushed_out);
    assert_eq!(noted.pushed_out_at, told.last().map(|entry| entry.time));
    // Nothing went untold: what is there and what was pushed out is what
    // was stored.
    assert_eq!(stored.len() as u64 + pushed_out, 60 * per_hour as u64);
    // The oldest went, and no entry of the last day: every stored line of
    // the last 24 hours is still there.
    assert!(!stored.iter().any(|line| line == "h00-00"));
    for hour in 36..60 {
        let of_hour = format!("h{hour:02}-");
        let there = stored.iter().filter(|line| line.starts_with(&of_hour));
        assert_eq!(there.count(), per_hour, "{of_hour}");
    }
    // The log holds nothing of what the entries said.
    let log_bytes = std::fs::read(place.path().join("audit").join("audit.log")).unwrap();
    assert!(!log_bytes.windows(3).any(|window| window == b"h00"));
}

// Fails without `if !told { return Ok(false); }` in `plain::rotate`, and
// without `.is_none_or(|log| log.dropped(..))` in `RecordStore::tell_drop`
// (the file would go although nobody was told).
#[test]
fn what_the_log_cannot_be_told_is_not_pushed_out_of_a_pane() {
    let place = outer();
    let store = plain_store(place.path(), 256 << 20).with_drop_log(Arc::new(Deaf));
    sixty_hours(&store, 6);
    let stored = subjects(&store, 6, NOW + 60 * HOUR_MS);
    // The first entries are all there; the lines that needed their room
    // were counted and not stored.
    assert_eq!(stored.first().map(String::as_str), Some("h00-00"));
    assert!(!stored.iter().any(|line| line.starts_with("h59-")));
    let noted = note(&store, Some(6)).expect("a note of pane 6").note;
    assert_eq!(noted.pushed_out, 0);
    assert_eq!(noted.over_budget, 60 * LINES - stored.len() as u64);
    assert!(bytes_below(&place.path().join("record")) <= 10 * FILE);

    // A run without a log of hooks is told nothing either.
    assert!(!AuditDrops::into_log(None).dropped(Some(6), 1, NOW));
}

// Fails without `self.tell_file(turn, &path, now_ms)` in
// `RecordStore::tidy_now` (entries of this very hour go without a word),
// and without `log.record_dropped(..)` in `AuditDrops::dropped`.
#[test]
fn entries_younger_than_a_day_that_the_size_of_the_record_pushes_out_are_in_the_log() {
    let place = outer();
    let log = Arc::new(AuditLog::open(&place.path().join("audit")).expect("the log opens"));
    // Room for the budget of one pane and a half.
    let store =
        plain_store(place.path(), 1500).with_drop_log(AuditDrops::into_log(Some(log.clone())));
    let mut before = Vec::new();
    for pane in 1..=3u64 {
        for at in 0..10u64 {
            let time = NOW + pane * 100 + at;
            store.append(&entry(pane, time, "young"), time).unwrap();
        }
        before.push(subjects(&store, pane, NOW + 1000).len() as u64);
    }
    assert!(dropped_in(&log).is_empty());
    let record = place.path().join("record");
    assert!(bytes_below(&record) > 1500);

    store.tidy(NOW + 1000);
    assert!(bytes_below(&record) <= 1500);
    let told = dropped_in(&log);
    assert!(!told.is_empty());
    for entry in &told {
        let pane = entry.pane.expect("a plain file says its pane");
        // All the entries of that pane, each of them minutes old.
        assert_eq!(entry.count, Some(before[pane as usize - 1]));
        assert_eq!(entry.time, NOW + 1000);
        assert_eq!(entry.outcome, ReadOutcome::Done);
        assert!(subjects(&store, pane, NOW + 1000).is_empty());
        let noted = note(&store, Some(pane)).expect("a note of the pane").note;
        assert_eq!(noted.pushed_out, before[pane as usize - 1]);
        assert_eq!(noted.pushed_out_at, Some(NOW + 1000));
    }

    // With a log that takes nothing, nothing goes.
    let deaf_place = outer();
    let deaf = plain_store(deaf_place.path(), 1500).with_drop_log(Arc::new(Deaf));
    for pane in 1..=3u64 {
        for at in 0..10u64 {
            let time = NOW + pane * 100 + at;
            deaf.append(&entry(pane, time, "young"), time).unwrap();
        }
    }
    let deaf_record = deaf_place.path().join("record");
    let there = bytes_below(&deaf_record);
    deaf.tidy(NOW + 1000);
    assert_eq!(bytes_below(&deaf_record), there);
    assert!(deaf
        .limited()
        .iter()
        .all(|limited| limited.note.pushed_out == 0));
}

// Fails if `decode` in `audit.rs` did not take `count` beside
// `record_dropped` (the entry would be a damaged line of the log), and if
// `encode_dropped` wrote an entry for no entries.
#[test]
fn the_word_of_the_log_has_the_pane_and_the_number_and_reads_back() {
    let place = outer();
    let log = AuditLog::open(&place.path().join("audit")).expect("the log opens");
    log.record_dropped(NOW, Some(9), 17).unwrap();
    log.record_dropped(NOW + 1, None, 2).unwrap();
    assert!(log.record_dropped(NOW + 2, Some(9), 0).is_err());
    let recent = log.recent(10).unwrap();
    assert_eq!(recent.damaged, 0);
    let read: Vec<(u64, Option<u64>, Option<u64>)> = recent
        .entries
        .iter()
        .map(|entry| (entry.time, entry.pane, entry.count))
        .collect();
    assert_eq!(read, [(NOW, Some(9), Some(17)), (NOW + 1, None, Some(2))]);
    assert!(recent
        .entries
        .iter()
        .all(|entry| entry.tool == DROPPED_WORD && entry.outcome == ReadOutcome::Done));
}

// The sealed record: a vault for the tests, with the one key of the record.

struct Keys {
    open: AtomicBool,
    key: Mutex<Option<Vec<u8>>>,
    marks: Mutex<Option<Vec<u8>>>,
}

impl Keys {
    fn new(open: bool) -> Arc<Self> {
        Arc::new(Self {
            open: AtomicBool::new(open),
            key: Mutex::new(None),
            marks: Mutex::new(None),
        })
    }

    fn opened(&self) -> Result<(), SecretError> {
        if self.open.load(Ordering::SeqCst) {
            Ok(())
        } else {
            Err(SecretError::Locked)
        }
    }
}

impl RecordVault for Keys {
    fn is_set_up(&self) -> bool {
        true
    }

    fn record_key(&self) -> Result<Option<Secret>, SecretError> {
        self.opened()?;
        Ok(self.key.lock().unwrap().clone().map(Secret::new))
    }

    fn change_record_key(&self, change: &mut ChangeSecret<'_>) -> Result<bool, SecretError> {
        self.opened()?;
        let mut there = self.key.lock().unwrap();
        let after = change(there.clone().map(Secret::new).as_ref());
        let changed = after.is_some();
        if let Some(after) = after {
            *there = Some(after.expose().to_vec());
        }
        Ok(changed)
    }

    fn isolation_marks(&self) -> Result<Option<Secret>, SecretError> {
        self.opened()?;
        Ok(self.marks.lock().unwrap().clone().map(Secret::new))
    }

    fn change_isolation_marks(&self, change: &mut ChangeSecret<'_>) -> Result<bool, SecretError> {
        self.opened()?;
        let mut there = self.marks.lock().unwrap();
        let after = change(there.clone().map(Secret::new).as_ref());
        let changed = after.is_some();
        if let Some(after) = after {
            *there = Some(after.expose().to_vec());
        }
        Ok(changed)
    }
}

fn sealed_store(place: &Path, keys: &Arc<Keys>, limits: RecordLimits) -> RecordStore {
    let vault: Arc<dyn RecordVault> = keys.clone();
    RecordStore::with_vault(&place.join("record"), limits, Some(vault)).expect("a store")
}

fn sealed_files(place: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(place.join("record").join("sealed"))
        .map(|listing| listing.flatten().map(|entry| entry.path()).collect())
        .unwrap_or_default()
}

// Fails without the call of `self.make_room(..)` in
// `RecordStore::write_sealed` (the sealed files of a pane would grow
// without end), with `earlier.len() > 1` in its place as before finding M5
// (entries of the last day would go, untold), and without
// `self.tell_file(..)` in `RecordStore::make_room`.
#[test]
fn a_sealed_pane_makes_room_by_bytes_tells_first_and_keeps_the_last_day() {
    let place = outer();
    let keys = Keys::new(true);
    let told = Arc::new(Told::default());
    let store = sealed_store(place.path(), &keys, limits(256 << 20)).with_drop_log(told.clone());
    store.unlocked().unwrap();
    sixty_hours(&store, 7);
    let end = NOW + 60 * HOUR_MS;
    let stored = subjects(&store, 7, end);
    let per_hour = stored
        .iter()
        .filter(|line| line.starts_with("h59-"))
        .count();
    assert!(per_hour > 0 && per_hour < LINES as usize, "{per_hour}");

    let told = told.0.lock().unwrap().clone();
    assert!(!told.is_empty());
    for (pane, entries, time) in &told {
        assert_eq!(*pane, Some(7));
        assert!(*entries > 0);
        assert!(*time > NOW + 24 * HOUR_MS, "room before a day was full");
    }
    let pushed_out: u64 = told.iter().map(|(_, entries, _)| entries).sum();
    assert_eq!(stored.len() as u64 + pushed_out, 60 * per_hour as u64);
    assert_eq!(
        note(&store, Some(7))
            .expect("a note of pane 7")
            .note
            .pushed_out,
        pushed_out
    );
    assert!(!stored.iter().any(|line| line == "h00-00"));
    for hour in 36..60 {
        let of_hour = format!("h{hour:02}-");
        let there = stored.iter().filter(|line| line.starts_with(&of_hour));
        assert_eq!(there.count(), per_hour, "{of_hour}");
    }
    // What a pane keeps of one run, on disk.
    let on_disk: u64 = sealed_files(place.path())
        .iter()
        .map(|path| std::fs::metadata(path).unwrap().len())
        .sum();
    assert!(on_disk <= 10 * FILE, "{on_disk}");

    // With a log that takes nothing, the first entries stay for good.
    let deaf_place = outer();
    let deaf = sealed_store(deaf_place.path(), &Keys::new(true), limits(256 << 20))
        .with_drop_log(Arc::new(Deaf));
    deaf.unlocked().unwrap();
    sixty_hours(&deaf, 7);
    let stored = subjects(&deaf, 7, end);
    assert_eq!(stored.first().map(String::as_str), Some("h00-00"));
    let noted = note(&deaf, Some(7)).expect("a note of pane 7").note;
    assert_eq!(noted.pushed_out, 0);
    assert_eq!(noted.over_budget, 60 * LINES - stored.len() as u64);
}

// Fails with the loop that let the oldest waiting entries go in
// `Turn::wait` (as before finding M5): the first line would be the first
// one lost. About 5 MiB are sent; 4 MiB wait in memory.
#[test]
fn a_flood_while_the_vault_is_locked_pushes_no_waiting_line_out() {
    let place = outer();
    let keys = Keys::new(false);
    let store = sealed_store(place.path(), &keys, RecordLimits::default());
    store.append(&entry(8, NOW, "the deed"), NOW).unwrap();
    // Lines of 4 KiB, in every hour as many as its budget takes, until
    // more was sent than waits in memory.
    let subject = "n".repeat(4000);
    let mut sent = 0;
    'hours: for hour in 1..=24u64 {
        for line in 0..200u64 {
            let time = NOW + hour * HOUR_MS + line;
            store.append(&entry(8, time, &subject), time).unwrap();
            sent += 1;
            if store.seal_state().lost > 0 {
                break 'hours;
            }
        }
    }
    let state = store.seal_state();
    assert!(state.lost > 0, "the room in memory was never full");
    let waiting = u64::from(state.waiting);
    assert!(waiting * 4000 <= MAX_WAITING_BYTES as u64);
    let counted = note(&store, Some(8)).map_or(0, |limited| limited.note.over_budget);
    // Every line is waiting, was counted as beyond its hour, or was lost.
    assert_eq!(waiting + counted + state.lost, sent + 1);

    // Opened: the first line is the first one there.
    keys.open.store(true, Ordering::SeqCst);
    store.unlocked().unwrap();
    let stored = subjects(&store, 8, NOW + 25 * HOUR_MS);
    assert_eq!(stored.first().map(String::as_str), Some("the deed"));
    assert_eq!(stored.len() as u64, waiting);
}

/// An entry of Mimir's own making: the verdict of its checking hook.
fn verdict(pane: u64, time: u64, rule: &str) -> RecordEntry {
    RecordEntry {
        time,
        pane,
        event: mimir_core::record::CHECK_EVENT.to_owned(),
        verdict: Some("deny".to_owned()),
        rule: Some(rule.to_owned()),
        ..RecordEntry::default()
    }
}

// Review finding AS-9: flood first, act second. Fails without the budget
// of its own for Mimir's entries (`own` in `RecordStore::charged`): the
// forged lines spent the hour, and the verdict on what the agent did next
// was counted and not stored. And fails without `with_kept_notes` and
// `keep_notes`: after a restart nothing said that the hour has a gap.
#[test]
fn a_flood_does_not_keep_mimirs_own_verdicts_out_and_a_restart_does_not_forget_the_gap() {
    let place = outer();
    let record = place.path().join("record");
    let store = plain_store(place.path(), 256 << 20).with_kept_notes();
    // The agent spends the hour of its pane in one second.
    for at in 0..300 {
        store
            .append(&entry(1, NOW + at, &format!("flood {at:03}")), NOW + at)
            .unwrap();
    }
    let over = note(&store, Some(1))
        .expect("a note of pane 1")
        .note
        .over_budget;
    assert!(over > 0);
    // Then it does what it would rather not have on record, and Mimir
    // denies it: that verdict is in the record.
    store
        .append(&verdict(1, NOW + 400, "rm"), NOW + 400)
        .unwrap();
    let kept = store
        .read(&RecordScope::Pane { pane: PaneId(1) }, NOW + 500, 5000)
        .unwrap()
        .entries;
    assert!(
        kept.iter()
            .any(|entry| entry.verdict.as_deref() == Some("deny") && entry.time == NOW + 400),
        "the verdict was not stored"
    );
    // Mimir's own entries are bounded as well, by their own budget, and
    // take nothing from the pane's.
    for at in 0..300 {
        store
            .append(&verdict(1, NOW + 500 + at, "rm"), NOW + 500 + at)
            .unwrap();
    }
    assert!(bytes_below(&record) <= hour_bytes(FILE) + hour_bytes(FILE) / 4);

    // A restart: a new store on the same directory knows that lines of
    // pane 1 were counted and not stored, and when.
    drop(store);
    let again = RecordStore::with_limits(&record, limits(256 << 20))
        .expect("a store")
        .with_kept_notes();
    let kept = again.earlier();
    assert!(kept.over_budget >= 1);
    assert_eq!(
        kept.over_budget_at.map(|at| at / HOUR_MS),
        Some(NOW / HOUR_MS)
    );
    // It is told as of earlier runs, not of the pane that has the number 1
    // in this run (review finding AS2-5: pane numbers start anew). Fails
    // if the kept notes are taken up by pane again.
    assert_eq!(note(&again, Some(1)), None);
    assert!(again.notes_file().is_some_and(|file| file.is_file()));
    // What this run counts comes on top in the file, for the next run.
    for at in 0..300 {
        again
            .append(&entry(1, NOW + HOUR_MS + at, "more"), NOW + HOUR_MS + at)
            .unwrap();
    }
    drop(again);
    let third = RecordStore::with_limits(&record, limits(256 << 20))
        .expect("a store")
        .with_kept_notes();
    assert!(third.earlier().over_budget >= 2);
    // Without the notes of the earlier runs there is none, and such a
    // store keeps no file.
    let forgetful = RecordStore::with_limits(&record, limits(256 << 20)).expect("a store");
    assert_eq!(forgetful.earlier(), Default::default());
    assert_eq!(forgetful.notes_file(), None);
}

/// Survey of 26 December 2026, S1 6. Mimir ends before the vault was opened:
/// what waited to be sealed is never written plain and goes. Fails if the next
/// run does not say how many lines that were.
#[test]
fn lines_that_waited_for_the_vault_until_the_end_are_counted() {
    let place = outer();
    let keys = Keys::new(false);
    let store = sealed_store(place.path(), &keys, limits(256 << 20)).with_kept_notes();
    for at in 0..3 {
        // Each in an hour of its own, so that no budget counts it.
        let at = NOW + at * HOUR_MS;
        store.append(&entry(1, at, "waits"), at).unwrap();
    }
    assert_eq!(store.seal_state().waiting, 3);
    store.ends(NOW + 3 * HOUR_MS);
    store.ends(NOW + 4 * HOUR_MS);
    drop(store);
    let next = sealed_store(place.path(), &keys, limits(256 << 20)).with_kept_notes();
    assert_eq!(next.earlier().over_budget, 3);
    assert_eq!(next.earlier().over_budget_at, Some(NOW + 3 * HOUR_MS));
    let written = std::fs::read_dir(place.path()).unwrap().flatten();
    for file in written.filter(|file| file.path().is_file()) {
        let text = std::fs::read_to_string(file.path()).unwrap();
        assert!(!text.contains("waits"), "{text}");
    }
}

/// The same survey, S1 7: a sealed file whose last lines were cut off reads
/// as a whole one. Fails if the vault does not keep how many lines it had, or
/// nobody asks.
#[test]
fn a_sealed_file_that_lost_its_last_lines_is_named() {
    use mimir_core::log_ends::{keep, missing, RECORD_CUT};

    let place = outer();
    let store = sealed_store(place.path(), &Keys::new(true), limits(256 << 20));
    store.unlocked().unwrap();
    for at in 0..3 {
        let at = NOW + at * HOUR_MS;
        store.append(&entry(1, at, "x"), at).unwrap();
    }
    let vault = mimir_core::seal::MemorySeals::open();
    keep(vault.as_ref(), &[], Some(&store), &mut |_| {
        panic!("nothing is gone")
    });
    let later = NOW + 4 * HOUR_MS;
    store.append(&entry(1, later, "x"), later).unwrap();
    assert!(missing(vault.as_ref(), &[], Some(&store)).is_empty());
    let file = sealed_files(place.path()).remove(0);
    let text = std::fs::read_to_string(&file).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    std::fs::write(&file, format!("{}\n", lines[..3].join("\n"))).unwrap();
    assert_eq!(missing(vault.as_ref(), &[], Some(&store)), [RECORD_CUT]);
    // One that is gone altogether may have gone for its age.
    std::fs::remove_file(&file).unwrap();
    assert!(missing(vault.as_ref(), &[], Some(&store)).is_empty());
}

/// Review of 27 December 2026, L5. Fails if the lines there was no room for in
/// memory while the vault was locked are missing from what the next run says.
#[test]
fn lines_there_was_no_room_for_in_memory_are_counted_at_the_end_too() {
    let place = outer();
    let keys = Keys::new(false);
    let store = sealed_store(place.path(), &keys, RecordLimits::default()).with_kept_notes();
    let long = "x".repeat(1500);
    let mut line = 0;
    while store.seal_state().lost < 2 {
        // One line a pane and hour: no budget counts it, and none is old.
        let at = NOW + line / 200 * HOUR_MS;
        store.append(&entry(line % 200, at, &long), at).unwrap();
        line += 1;
        assert!(line < 20_000, "memory never fills");
    }
    let limited: u64 = store.limited().iter().map(|l| l.note.over_budget).sum();
    assert_eq!(limited, 0);
    store.ends(NOW + line / 200 * HOUR_MS);
    let next = sealed_store(place.path(), &keys, RecordLimits::default()).with_kept_notes();
    assert_eq!(next.earlier().over_budget, line);
}

/// The same, L4. The lines of 256 files are kept at most. Fails if the file
/// this run writes to gives way to one of an earlier run.
#[test]
fn a_file_of_this_run_never_gives_way_among_the_files_whose_lines_are_kept() {
    use mimir_core::log_ends::{keep, ENDS_NAME};

    let place = outer();
    let store = sealed_store(place.path(), &Keys::new(true), limits(256 << 20));
    store.unlocked().unwrap();
    store.append(&entry(1, NOW, "x"), NOW).unwrap();
    let own = sealed_files(place.path()).remove(0);
    let own = own.file_name().unwrap().to_str().unwrap();
    let mut files = serde_json::Map::new();
    for number in 0..300 {
        let name = format!("zz{number}.sealed");
        std::fs::write(place.path().join("record/sealed").join(&name), "a\n").unwrap();
        files.insert(name, 1.into());
    }
    let vault = mimir_core::seal::MemorySeals::open();
    let kept = serde_json::json!({"v": 1, "logs": {}, "record": files});
    vault.put_raw(ENDS_NAME, kept.to_string().as_bytes());
    keep(vault.as_ref(), &[], Some(&store), &mut |word| {
        panic!("{word}")
    });
    let kept: serde_json::Value =
        serde_json::from_slice(&vault.get_raw(ENDS_NAME).unwrap()).unwrap();
    let kept = kept["record"].as_object().unwrap();
    assert_eq!(kept.len(), 256);
    assert_eq!(kept[own], 2, "the first line says whose it is");
}

/// Opens or closes a directory for writing. A directory nobody can write to
/// stands for a full disk.
fn writable(directory: &Path, yes: bool) {
    use std::os::unix::fs::PermissionsExt;
    let mode = if yes { 0o700 } else { 0o500 };
    std::fs::set_permissions(directory, std::fs::Permissions::from_mode(mode)).unwrap();
}

/// Review of `aff75f1c`, M2. Fails if the number of entries that could not be
/// written goes to the file only at the first of them: 400 were lost, and the
/// next run said 1.
#[test]
fn every_entry_that_could_not_be_written_is_known_to_the_next_run() {
    let place = outer();
    // The budget of an hour of the real store: every one of them would fit.
    let store = RecordStore::open(&place.path().join("record"))
        .unwrap()
        .with_kept_notes();
    let record = place.path().join("record");
    writable(&record, false);
    for at in 0..400 {
        store
            .append(&entry(1, NOW + at, "x"), NOW + at)
            .unwrap_err();
    }
    writable(&record, true);
    store.ends(NOW + 500);
    let next = plain_store(place.path(), 256 << 20).with_kept_notes();
    assert_eq!(next.earlier().unwritten, 400);
    assert_eq!(next.earlier().unwritten_at, Some(NOW + 399));
}

/// The same review: on a full disk the file with the numbers cannot be
/// written either. Fails if that is tried once an hour only, or not again at
/// the end.
#[test]
fn numbers_that_could_not_be_kept_are_tried_again() {
    let place = outer();
    let store = plain_store(place.path(), 256 << 20).with_kept_notes();
    let record = place.path().join("record");
    let kept = || {
        let next = plain_store(place.path(), 256 << 20).with_kept_notes();
        next.earlier().unwritten
    };
    writable(&record, false);
    writable(place.path(), false);
    for at in 0..5 {
        store
            .append(&entry(1, NOW + at, "x"), NOW + at)
            .unwrap_err();
    }
    writable(place.path(), true);
    // Not with every entry: a moment lies between two tries.
    std::thread::sleep(std::time::Duration::from_millis(1100));
    store.append(&entry(1, NOW + 9, "x"), NOW + 9).unwrap_err();
    writable(&record, true);
    assert_eq!(kept(), 6, "with the next entry");

    writable(&record, false);
    writable(place.path(), false);
    store
        .append(&entry(1, NOW + HOUR_MS, "x"), NOW + HOUR_MS)
        .unwrap_err();
    writable(place.path(), true);
    writable(&record, true);
    assert_eq!(kept(), 6);
    store.ends(NOW + HOUR_MS + 1);
    assert_eq!(kept(), 7, "at the end");
}

/// The same for lines beyond the budget of an hour.
#[test]
fn every_line_beyond_the_budget_is_known_to_the_next_run() {
    let place = outer();
    let store = plain_store(place.path(), 256 << 20).with_kept_notes();
    for at in 0..300 {
        store
            .append(&entry(1, NOW + at, "flood"), NOW + at)
            .unwrap();
    }
    let over = note(&store, Some(1)).unwrap().note.over_budget;
    assert!(over > 1);
    store.ends(NOW + 400);
    let next = plain_store(place.path(), 256 << 20).with_kept_notes();
    assert_eq!(next.earlier().over_budget, over);
}
