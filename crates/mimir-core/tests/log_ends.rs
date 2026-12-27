//! The end of a log that was cut off while Mimir did not look is said
//! (`docs/SPEC.md`, "Das Ende der Protokolle"; survey of 26 December 2026,
//! S1 7).

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

use mimir_core::audit::{AuditLog, Limits};
use mimir_core::log_ends::{keep, look, missing, ENDS_NAME, LOG_CUT, RECORD_CUT};
use mimir_core::record::{ChangeSecret, RecordStore, RecordVault};
use mimir_core::seal::{Changing, MemorySeals, SealVault, VaultSeals, VaultUnreadable};
use mimir_core::secrets::{HeldCopy, Secret, SecretError, Vault, VaultState};
use mimir_proto::{PaneId, RecordEntry, RecordScope};
use zeroize::Zeroizing;

fn outer() -> tempfile::TempDir {
    let base = Path::new(env!("CARGO_TARGET_TMPDIR"));
    std::fs::create_dir_all(base).unwrap();
    tempfile::tempdir_in(base).unwrap()
}

/// A log of small files, with `count` entries.
fn log(place: &Path, count: usize) -> AuditLog {
    let limits = Limits {
        file_bytes: 1024,
        old_files: 2,
    };
    let log = AuditLog::open_with(&place.join("hooks"), limits).unwrap();
    write(&log, count);
    log
}

fn write(log: &AuditLog, count: usize) {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    for _ in 0..count {
        // Each entry later than the one before.
        let time = NEXT.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        log.record_dropped(time, Some(1), 1).unwrap();
    }
}

/// Keeps the ends; whatever is said to be gone is heard.
fn keep_now(vault: &dyn SealVault, log: &AuditLog) -> Vec<&'static str> {
    let mut said = Vec::new();
    keep(vault, &[("hooks", log)], None, &mut |word| {
        said.push(word);
        true
    });
    said
}

fn current(place: &Path) -> PathBuf {
    place.join("hooks").join("audit.log")
}

/// Takes the last `count` lines off a file.
fn cut(file: &Path, count: usize) {
    let text = std::fs::read_to_string(file).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    let left = lines[..lines.len() - count].join("\n");
    std::fs::write(file, format!("{left}\n")).unwrap();
}

/// Fails if the end is not looked for, or if a log that goes on, or turns
/// over, is taken for one that was cut.
#[test]
fn a_log_whose_last_lines_are_gone_is_named_and_one_that_goes_on_is_not() {
    let place = outer();
    let log = log(place.path(), 4);
    let vault = MemorySeals::open();
    let says = || missing(vault.as_ref(), &[("hooks", &log)], None);
    assert!(says().is_empty(), "nothing is kept yet");
    keep_now(vault.as_ref(), &log);
    assert!(says().is_empty());
    write(&log, 2);
    assert!(says().is_empty(), "it goes on");
    cut(&current(place.path()), 2);
    assert!(says().is_empty(), "what stood last is there");
    cut(&current(place.path()), 1);
    assert_eq!(says(), [LOG_CUT]);
    // New entries behind the gap do not hide it.
    write(&log, 1);
    assert_eq!(says(), [LOG_CUT]);
    keep_now(vault.as_ref(), &log);
    assert!(says().is_empty(), "said once, and kept anew");
}

/// Fails if an entry that went with the oldest file counts as cut off, or if
/// a log that was taken away whole does not.
#[test]
fn an_end_that_left_with_the_oldest_file_is_not_missing_and_a_log_taken_away_is() {
    let place = outer();
    let log = log(place.path(), 2);
    let vault = MemorySeals::open();
    keep_now(vault.as_ref(), &log);
    write(&log, 60);
    assert!(place.path().join("hooks/audit.2.log").exists());
    assert!(missing(vault.as_ref(), &[("hooks", &log)], None).is_empty());

    keep_now(vault.as_ref(), &log);
    // Every file is there, and older entries with them: only the end is not.
    cut(&current(place.path()), 1);
    assert_eq!(missing(vault.as_ref(), &[("hooks", &log)], None), [LOG_CUT]);
    for name in ["audit.log", "audit.1.log", "audit.2.log"] {
        std::fs::remove_file(place.path().join("hooks").join(name)).unwrap();
    }
    assert_eq!(
        missing(vault.as_ref(), &[("hooks", &log)], None),
        [LOG_CUT],
        "nothing is left"
    );
    write(&log, 2);
    assert_eq!(missing(vault.as_ref(), &[("hooks", &log)], None), [LOG_CUT]);
}

/// Fails if a locked vault is written to or says anything, or if ends that do
/// not read pass for "nothing is missing".
#[test]
fn only_an_open_vault_says_it_and_ends_that_do_not_read_vouch_for_nothing() {
    let place = outer();
    let log = log(place.path(), 2);
    let vault = MemorySeals::locked();
    keep_now(vault.as_ref(), &log);
    assert_eq!(vault.writes(), 0);
    assert!(missing(vault.as_ref(), &[("hooks", &log)], None).is_empty());
    vault.unlock();
    keep_now(vault.as_ref(), &log);
    let written = vault.writes();
    keep_now(vault.as_ref(), &log);
    assert_eq!(vault.writes(), written, "nothing changed");
    vault.put_raw(ENDS_NAME, b"nonsense");
    assert_eq!(missing(vault.as_ref(), &[("hooks", &log)], None), [LOG_CUT]);
    keep_now(vault.as_ref(), &log);
    assert!(missing(vault.as_ref(), &[("hooks", &log)], None).is_empty());
}

/// Review of 27 December 2026, M2. Fails if the end that is kept is replaced
/// before anybody asked whether it is still there: what was cut off with the
/// vault open was covered up within a minute.
#[test]
fn what_is_cut_off_while_the_vault_is_open_is_said_before_anything_new_is_kept() {
    let place = outer();
    let log = log(place.path(), 4);
    let vault = MemorySeals::open();
    let logs = [("hooks", &log)];
    assert!(keep_now(vault.as_ref(), &log).is_empty());
    cut(&current(place.path()), 1);
    // It could not be said: it is not forgotten.
    keep(vault.as_ref(), &logs, None, &mut |_| false);
    assert_eq!(missing(vault.as_ref(), &logs, None), [LOG_CUT]);
    assert_eq!(keep_now(vault.as_ref(), &log), [LOG_CUT]);
    assert!(keep_now(vault.as_ref(), &log).is_empty(), "said once");
    // One nobody can look into now is neither gone nor let go.
    write(&log, 1);
    assert!(keep_now(vault.as_ref(), &log).is_empty());
    cut(&current(place.path()), 1);
    let held = std::fs::File::open(place.path().join("hooks")).unwrap();
    held.lock().unwrap();
    assert!(keep_now(vault.as_ref(), &log).is_empty());
    drop(held);
    assert_eq!(keep_now(vault.as_ref(), &log), [LOG_CUT]);
}

/// The same review, M1. Fails if a log whose file is gone is left out: cutting
/// one line off was noticed, deleting the whole log was not.
#[test]
fn an_audit_log_that_was_deleted_is_said_in_the_log_of_hooks() {
    let place = outer();
    let hooks = log(place.path(), 1);
    let vault = MemorySeals::open();
    let words = || -> Vec<String> {
        let read = hooks.recent(50).unwrap();
        let tools = read.entries.iter().map(|entry| entry.tool.clone());
        tools.filter(|tool| tool == LOG_CUT).collect()
    };
    look(vault.as_ref(), None, Some(&hooks));
    assert!(words().is_empty());
    assert!(!place.path().join("audit.log").exists(), "none is made");
    let audit = AuditLog::open(place.path()).unwrap();
    write(&audit, 3);
    look(vault.as_ref(), None, Some(&hooks));
    assert!(words().is_empty());
    std::fs::remove_file(place.path().join("audit.log")).unwrap();
    look(vault.as_ref(), None, Some(&hooks));
    assert_eq!(words().len(), 1);
    look(vault.as_ref(), None, Some(&hooks));
    assert_eq!(words().len(), 1, "said once");
}

/// A file of the record that this run still writes to: a gap in it is said
/// once, not at every look.
#[test]
fn a_gap_in_a_file_of_this_run_is_said_once() {
    let place = outer();
    let real = Arc::new(Vault::open(&place.path().join("vault")));
    real.set_up(&Secret::new(b"correct horse battery".to_vec()))
        .unwrap();
    let store = RecordStore::with_vault(
        &place.path().join("record"),
        mimir_core::record::RecordLimits::default(),
        Some(real.clone()),
    )
    .unwrap();
    store.unlocked().unwrap();
    for _ in 0..3 {
        store.append(&entry(), NOW).unwrap();
    }
    let vault = VaultSeals::new(real);
    let said = || {
        let mut said = Vec::new();
        keep(&vault, &[], Some(&store), &mut |word| {
            said.push(word);
            true
        });
        said
    };
    assert!(said().is_empty());
    let sealed = std::fs::read_dir(place.path().join("record/sealed")).unwrap();
    let file = sealed.flatten().next().unwrap().path();
    cut(&file, 1);
    assert_eq!(said(), [RECORD_CUT]);
    assert!(said().is_empty());
}

const NOW: u64 = 1_800_000_000_000;

fn entry() -> RecordEntry {
    RecordEntry {
        time: NOW,
        pane: 1,
        event: "PostToolUse".into(),
        tool: Some("Bash".into()),
        subject: Some("cargo test".into()),
        ..RecordEntry::default()
    }
}

/// The vault of the ends: says when its turn is taken for a change, and lets
/// the change go on only once the reader has the turn of the record (or has
/// not come for a while).
struct InTurn {
    vault: VaultSeals,
    taken: Mutex<Sender<()>>,
    reader: Mutex<Receiver<()>>,
}

impl SealVault for InTurn {
    fn state(&self) -> VaultState {
        self.vault.state()
    }
    fn is_open(&self) -> bool {
        self.vault.is_open()
    }
    fn rollback_checked(&self) -> bool {
        self.vault.rollback_checked()
    }
    fn get(&self, name: &str) -> Result<Option<Zeroizing<Vec<u8>>>, VaultUnreadable> {
        self.vault.get(name)
    }
    fn put(&self, name: &str, value: &[u8]) -> Result<(), VaultUnreadable> {
        self.vault.put(name, value)
    }
    fn change(&self, name: &str, change: &mut Changing<'_>) -> Result<bool, VaultUnreadable> {
        self.vault.change(name, &mut |before| {
            let _ = self.taken.lock().unwrap().send(());
            let reader = self.reader.lock().unwrap();
            let _ = reader.recv_timeout(Duration::from_secs(5));
            change(before)
        })
    }
    fn tell_on_lock(&self, listener: Weak<dyn HeldCopy>) {
        self.vault.tell_on_lock(listener);
    }
}

/// The same vault for the record: says when somebody asks it for the key,
/// which is with the turn of the record in their hands.
struct Asked {
    vault: Arc<Vault>,
    asked: Mutex<Sender<()>>,
    says: AtomicBool,
}

impl RecordVault for Asked {
    fn is_set_up(&self) -> bool {
        RecordVault::is_set_up(self.vault.as_ref())
    }
    fn record_key(&self) -> Result<Option<Secret>, SecretError> {
        if self.says.load(Ordering::SeqCst) {
            let _ = self.asked.lock().unwrap().send(());
        }
        self.vault.record_key()
    }
    fn change_record_key(&self, change: &mut ChangeSecret<'_>) -> Result<bool, SecretError> {
        self.vault.change_record_key(change)
    }
    fn isolation_marks(&self) -> Result<Option<Secret>, SecretError> {
        self.vault.isolation_marks()
    }
    fn change_isolation_marks(&self, change: &mut ChangeSecret<'_>) -> Result<bool, SecretError> {
        self.vault.change_isolation_marks(change)
    }
}

/// The same review, H1. The ends are kept while somebody reads the sealed
/// record, over one real vault. Fails if keeping them waits for the turn of
/// the record with the turn of the vault in its hands: the reader has the one
/// and waits for the other, and neither ever goes on.
#[test]
fn keeping_the_ends_and_reading_the_record_never_wait_for_each_other() {
    let place = outer();
    let real = Arc::new(Vault::open(&place.path().join("vault")));
    real.set_up(&Secret::new(b"correct horse battery".to_vec()))
        .unwrap();
    let (tell_taken, taken) = channel();
    let (tell_asked, asked) = channel();
    let for_record = Arc::new(Asked {
        vault: real.clone(),
        asked: Mutex::new(tell_asked),
        says: AtomicBool::new(false),
    });
    let store = Arc::new(
        RecordStore::with_vault(
            &place.path().join("record"),
            mimir_core::record::RecordLimits::default(),
            Some(for_record.clone()),
        )
        .unwrap(),
    );
    store.unlocked().unwrap();
    store.append(&entry(), NOW).unwrap();
    for_record.says.store(true, Ordering::SeqCst);
    let ends = InTurn {
        vault: VaultSeals::new(real),
        taken: Mutex::new(tell_taken),
        reader: Mutex::new(asked),
    };

    // Not joined where they stand still: the test ends all the same.
    let (done, finished) = channel();
    let (keeps, tell) = (store.clone(), done.clone());
    std::thread::spawn(move || {
        keep(&ends, &[], Some(&keeps), &mut |_| true);
        let _ = tell.send("kept");
    });
    std::thread::spawn(move || {
        taken.recv_timeout(Duration::from_secs(20)).unwrap();
        let scope = RecordScope::Pane { pane: PaneId(1) };
        let read = store.read(&scope, NOW, 10).unwrap();
        assert_eq!(read.entries.len(), 1);
        let _ = done.send("read");
    });
    let mut ended = Vec::new();
    for _ in 0..2 {
        ended.push(finished.recv_timeout(Duration::from_secs(60)).expect(
            "one waits for the other: the turn of the vault was held while waiting for the record",
        ));
    }
    ended.sort_unstable();
    assert_eq!(ended, ["kept", "read"]);
}
