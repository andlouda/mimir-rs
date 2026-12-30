//! What the record could not keep is counted and said ("Aufzeichnung der
//! Agenten" in docs/SPEC.md): entries that waited for the vault when a run
//! ended, however it ended, and entries that came too fast.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use mimir_core::audit::{AuditLog, CORE, RECORD_NEVER_KEPT};
use mimir_core::record::too_many::TooMany;
use mimir_core::record::waiting_note::DIRECTORY;
use mimir_core::record::{
    ChangeSecret, NeverKept, RecordLimits, RecordStore, RecordVault, TOO_MANY_EVENT,
};
use mimir_core::secrets::{Secret, SecretError};
use mimir_core::security_log::{SecurityLog, LOG_DIRECTORY};
use mimir_core::{Core, CoreOptions};
use mimir_proto::{PaneId, RecordEntry, RecordScope, Request, Response};

/// A vault with the one key of the record, open or not.
#[derive(Default)]
struct Keys {
    open: AtomicBool,
    key: Mutex<Option<Vec<u8>>>,
    marks: Mutex<Option<Vec<u8>>>,
}

impl Keys {
    fn get(&self, kept: &Mutex<Option<Vec<u8>>>) -> Result<Option<Secret>, SecretError> {
        if !self.open.load(Ordering::SeqCst) {
            return Err(SecretError::Locked);
        }
        Ok(kept.lock().unwrap().clone().map(Secret::new))
    }

    fn change(
        &self,
        kept: &Mutex<Option<Vec<u8>>>,
        change: &mut ChangeSecret<'_>,
    ) -> Result<bool, SecretError> {
        let before = self.get(kept)?;
        let after = change(before.as_ref()).map(|after| after.expose().to_vec());
        let changed = after.is_some();
        if changed {
            *kept.lock().unwrap() = after;
        }
        Ok(changed)
    }
}

impl RecordVault for Keys {
    fn is_set_up(&self) -> bool {
        true
    }

    fn record_key(&self) -> Result<Option<Secret>, SecretError> {
        self.get(&self.key)
    }

    fn change_record_key(&self, change: &mut ChangeSecret<'_>) -> Result<bool, SecretError> {
        self.change(&self.key, change)
    }

    fn isolation_marks(&self) -> Result<Option<Secret>, SecretError> {
        self.get(&self.marks)
    }

    fn change_isolation_marks(&self, change: &mut ChangeSecret<'_>) -> Result<bool, SecretError> {
        self.change(&self.marks, change)
    }
}

fn now() -> u64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    u64::try_from(since.as_millis()).unwrap()
}

fn entry(pane: u64, time: u64, subject: &str) -> RecordEntry {
    RecordEntry {
        time,
        pane,
        event: "PostToolUse".to_owned(),
        tool: Some("Bash".to_owned()),
        subject: Some(subject.to_owned()),
        ..RecordEntry::default()
    }
}

fn store(place: &Path, keys: &Arc<Keys>) -> RecordStore {
    let vault: Arc<dyn RecordVault> = keys.clone();
    RecordStore::with_vault(&place.join("record"), RecordLimits::default(), Some(vault))
        .expect("a store")
        .with_kept_notes()
        .with_waiting_note()
}

/// The files that say that something waits.
fn notes(place: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(place.join("record").join(DIRECTORY))
        .map(|listed| listed.flatten().map(|entry| entry.path()).collect())
        .unwrap_or_default()
}

/// A crash, and an end in good order: the next run says how many entries were
/// never recorded and since when, and the one after it nothing. Fails without
/// the call of `note_waiting` in `RecordStore::put` (after a crash nothing is
/// said), without `leave_note` in `ends` (the end keeps an old number), or if
/// the file has a word of what waited.
#[test]
fn a_run_that_ended_before_the_vault_was_opened_is_told_by_the_next() {
    for in_good_order in [false, true] {
        let place = tempfile::tempdir().unwrap();
        let keys = Arc::new(Keys::default());
        let first = now();
        let run = store(place.path(), &keys);
        assert_eq!(notes(place.path()), Vec::<PathBuf>::new());
        for at in 0..3 {
            run.append(&entry(7, first + at, "rm -rf secret-place"), first + at)
                .unwrap();
        }
        let [note]: [PathBuf; 1] = notes(place.path()).try_into().expect("one file");
        let text = std::fs::read_to_string(&note).unwrap();
        assert!(!text.contains("secret") && !text.contains("Bash"), "{text}");
        assert!(text.contains(&first.to_string()), "{text}");

        // Another Mimir that starts meanwhile takes nothing of it for lost.
        assert_eq!(store(place.path(), &keys).never_kept(), None);
        assert!(note.is_file());
        if in_good_order {
            run.ends(first + 10);
            run.ends(first + 11);
        } else {
            // As a crash with the last second not written, or written.
            run.keep_counts();
        }
        drop(run);

        let next = store(place.path(), &keys);
        let told = NeverKept {
            entries: 3,
            since: Some(first),
            unread: false,
        };
        assert_eq!(next.never_kept(), Some(told), "{in_good_order}");
        // Said once, not here and among what the limits did as well.
        assert_eq!(next.earlier().over_budget, 0);
        next.never_kept_is_logged();
        assert_eq!(notes(place.path()), Vec::<PathBuf>::new());
        assert_eq!(next.never_kept(), Some(told), "for as long as this runs");
        drop(next);
        assert_eq!(store(place.path(), &keys).never_kept(), None);
    }
}

/// Fails if the file stays once what waited is sealed (`note_waiting` in
/// `RecordStore::key`): the next run would say that it was lost.
#[test]
fn once_the_vault_was_opened_nothing_says_that_something_is_missing() {
    let place = tempfile::tempdir().unwrap();
    let keys = Arc::new(Keys::default());
    let at = now();
    let run = store(place.path(), &keys);
    run.append(&entry(7, at, "waited"), at).unwrap();
    assert_eq!(notes(place.path()).len(), 1);
    keys.open.store(true, Ordering::SeqCst);
    run.unlocked().unwrap();
    assert_eq!(notes(place.path()), Vec::<PathBuf>::new());
    // Nothing waits any more, so nothing is noted either.
    run.append(&entry(7, at + 1, "sealed at once"), at + 1)
        .unwrap();
    assert_eq!(notes(place.path()), Vec::<PathBuf>::new());
    run.ends(at + 2);
    drop(run);
    assert_eq!(store(place.path(), &keys).never_kept(), None);
}

/// Nobody vouches for these files. Fails if one that does not read is taken
/// for "nothing is missing", or if a forged number is added up past its
/// bounds.
#[test]
fn a_forged_or_broken_note_only_ever_says_that_something_is_missing() {
    let place = tempfile::tempdir().unwrap();
    let keys = Arc::new(Keys::default());
    let directory = place.path().join("record").join(DIRECTORY);
    std::fs::create_dir_all(&directory).unwrap();
    for private in [place.path().join("record"), directory.clone()] {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::Permissions::from_mode(0o700);
        std::fs::set_permissions(private, mode).unwrap();
    }
    let since = now() - 5_000;
    let put = |name: &str, text: &str| std::fs::write(directory.join(name), text).unwrap();
    put(&"a".repeat(32), &format!("v1 {since:020} {:020}\n", 40));
    put(&"b".repeat(32), &format!("v1 {since:020} {}\n", u64::MAX));
    put(&"c".repeat(32), "");
    put(&"d".repeat(32), &"9".repeat(4096));
    // No name of such a file: not looked at, and not removed.
    put("notes.txt", "mine");
    let target = place.path().join("elsewhere");
    std::fs::write(&target, format!("v1 {since:020} {:020}\n", 7)).unwrap();
    std::os::unix::fs::symlink(&target, directory.join("e".repeat(32))).unwrap();

    let run = store(place.path(), &keys);
    let told = NeverKept {
        entries: 40,
        since: Some(since),
        unread: true,
    };
    assert_eq!(run.never_kept(), Some(told));
    run.never_kept_is_logged();
    assert_eq!(notes(place.path()), [directory.join("notes.txt")]);
    assert!(target.is_file(), "a link goes itself");
}

/// Fails if the core does not say it in its own log, says it at every start,
/// or keeps it from the page.
#[tokio::test]
async fn the_core_logs_it_once_and_hands_it_to_the_page() {
    let place = tempfile::tempdir().unwrap();
    let keys = Arc::new(Keys::default());
    let at = now();
    let run = store(place.path(), &keys);
    run.append(&entry(7, at, "waits"), at).unwrap();
    run.ends(at + 1);
    drop(run);

    let audit = place.path().join("audit");
    for start in 0..2 {
        let (core, _events) = Core::start(CoreOptions {
            data: Some(place.path().join("data")),
            record: Some(place.path().join("record")),
            security_log: SecurityLog::open(&audit),
            ..CoreOptions::default()
        });
        let begun = Instant::now();
        while start == 0 && !notes(place.path()).is_empty() {
            assert!(begun.elapsed() < Duration::from_secs(20), "never logged");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let answer = core.request(Request::RecordStatus {}).await;
        let Response::RecordStatus { status } = answer else {
            panic!("no status: {answer:?}");
        };
        let said = status.never_kept.map(|told| (told.entries, told.since_ms));
        assert_eq!(said, (start == 0).then_some((1, Some(at))));
        core.stop().await;
        let log = AuditLog::open(&audit.join(LOG_DIRECTORY)).unwrap();
        let logged: Vec<_> = log
            .recent(100)
            .unwrap()
            .entries
            .into_iter()
            .filter(|entry| entry.tool == RECORD_NEVER_KEPT)
            .map(|entry| (entry.role, entry.count))
            .collect();
        assert_eq!(logged, [(CORE.to_owned(), Some(1))], "start {start}");
    }
}

/// Entries beyond the rate of a pane: counted, said in its record by an entry
/// of Mimir's own, and among what was not stored. Fails without the entry or
/// the count in `RecordStore::too_many`, or if a flood that spent the hour of
/// the pane keeps the entry out (`own` in `append_or_fail`).
#[test]
fn what_came_too_fast_stands_in_the_record_as_a_number() {
    let place = tempfile::tempdir().unwrap();
    let limits = RecordLimits {
        file_bytes: 64 * 1024,
        ..RecordLimits::default()
    };
    let store = RecordStore::with_limits(&place.path().join("record"), limits).unwrap();
    let at = now();
    // The hour of the pane is spent: 16 KiB.
    let long = "x".repeat(1000);
    for number in 0..30 {
        store
            .append(&entry(3, at + number, &long), at + number)
            .unwrap();
    }
    let over = |store: &RecordStore| -> u64 {
        let limited = store.limited();
        limited.iter().map(|one| one.note.over_budget).sum()
    };
    let before = over(&store);
    assert!(before > 0, "the hour is not spent");
    let mut too_many = TooMany::default();
    let start = Instant::now();
    for _ in 0..137 {
        too_many.refused(&entry(3, at, "never stored"), start);
    }
    for missed in too_many.due(start + Duration::from_secs(2)) {
        store.too_many(&missed, at + 100);
    }
    assert_eq!(over(&store), before + 137);
    let scope = RecordScope::Pane { pane: PaneId(3) };
    let read = store.read(&scope, at + 200, 5000).unwrap();
    let last = read.entries.last().expect("an entry");
    assert_eq!(
        (last.event.as_str(), last.subject.as_deref()),
        (TOO_MANY_EVENT, Some("137"))
    );
    assert!(!last.from_host);
}
