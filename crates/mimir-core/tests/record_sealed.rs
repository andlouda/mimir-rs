//! The record of the agents sealed with the vault ("Verschlüsselt mit dem
//! Vault" in docs/SPEC.md, the owner's decision D3 of 22 December 2026):
//! written while the vault is locked, read only while it is open, nothing
//! but sizes and times without it, a line that is changed or moved does not
//! open, the public key beside the record is checked, the plain record is
//! sealed or removed only on the owner's word, a run without a vault keeps
//! the plain record as before, and text from a host is cleaned wherever it
//! is shown. Once a vault was seen the record is never plain again in the
//! run (finding H2), and the public key beside the record is never sealed
//! to before the vault vouched for it in the run (finding H4).
//!
//! The plain record of a run without a vault is tested in `record.rs`,
//! unchanged from before the seal.

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use mimir_core::guard::{Call, Verdict};
use mimir_core::record::{
    self, check_entry, read_record_line, AgentRecord, AnewStep, ChangeSecret, KeyCheck,
    RecordError, RecordLimits, RecordLine, RecordSite, RecordStore, RecordVault, PUBLIC_FILE,
};
use mimir_core::record_seal::{self, LinePlace, PrivateKey, PublicKey};
use mimir_core::seal::{MemorySeals, SealState, Seals};
use mimir_core::secrets::{Secret, SecretError, SecretId, SecretSource, Vault};
use mimir_core::vault_seen::VaultSeen;
use mimir_proto::{PaneId, RecordEntry, RecordLevel, RecordScope};
use serde_json::{json, Value};

/// A vault for the tests: set up or not, open or locked, and the one key
/// of the record. `hidden` is a vault whose head was renamed while it was
/// open: it says it is not set up, and still answers from memory.
struct Keys {
    set_up: AtomicBool,
    open: AtomicBool,
    hidden: AtomicBool,
    key: Mutex<Option<Vec<u8>>>,
    /// The keys the record had before the vault got a new key, the newest
    /// last (`RecordVault::retired_record_keys`).
    retired: Mutex<Vec<(u64, Vec<u8>)>>,
    /// The marks of isolation the vault keeps (`record::ISOLATION_MARKS`).
    marks: Mutex<Option<Vec<u8>>>,
}

impl Keys {
    fn open() -> Arc<Self> {
        Arc::new(Self {
            set_up: AtomicBool::new(true),
            open: AtomicBool::new(true),
            hidden: AtomicBool::new(false),
            key: Mutex::new(None),
            retired: Mutex::new(Vec::new()),
            marks: Mutex::new(None),
        })
    }

    /// What a new key of the vault does with the key of the record: it
    /// leaves its name and is kept as a retired one.
    fn retire_key(&self) {
        let old = self.key.lock().unwrap().take().expect("a key to retire");
        let mut retired = self.retired.lock().unwrap();
        let number = retired.iter().map(|(number, _)| *number).max().unwrap_or(0) + 1;
        retired.push((number, old));
    }

    fn lock(&self) {
        self.open.store(false, Ordering::SeqCst);
    }

    fn unlock(&self) {
        self.open.store(true, Ordering::SeqCst);
    }

    fn opened(&self) -> Result<(), SecretError> {
        if !self.set_up.load(Ordering::SeqCst) {
            Err(SecretError::NotSetUp)
        } else if self.open.load(Ordering::SeqCst) {
            Ok(())
        } else {
            Err(SecretError::Locked)
        }
    }
}

impl RecordVault for Keys {
    fn is_set_up(&self) -> bool {
        self.set_up.load(Ordering::SeqCst) && !self.hidden.load(Ordering::SeqCst)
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

    fn retired_record_keys(&self) -> Result<Vec<(u64, Secret)>, SecretError> {
        self.opened()?;
        let retired = self.retired.lock().unwrap();
        Ok(retired
            .iter()
            .map(|(number, key)| (*number, Secret::new(key.clone())))
            .collect())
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

const MARK: &str = "0123456789abcdef0123456789abcdef";
const PROFILE: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const DAY: u64 = 24 * 60 * 60 * 1000;
const NOW: u64 = 1_800_000_000_000;

fn root(place: &Path) -> PathBuf {
    place.join("record")
}

/// The store of a run with this vault.
fn store_with(place: &Path, keys: &Arc<Keys>) -> RecordStore {
    store_with_limits(place, keys, RecordLimits::default())
}

fn store_with_limits(place: &Path, keys: &Arc<Keys>, limits: RecordLimits) -> RecordStore {
    let vault: Arc<dyn RecordVault> = keys.clone();
    RecordStore::with_vault(&root(place), limits, Some(vault)).expect("a store")
}

/// A store whose key is made, as after the first opening of the vault.
fn sealed_store(place: &Path) -> (RecordStore, Arc<Keys>) {
    let keys = Keys::open();
    let store = store_with(place, &keys);
    assert_eq!(store.unlocked().unwrap(), KeyCheck::Made);
    (store, keys)
}

/// The sealed files of the entries.
fn sealed_files(place: &Path) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(root(place).join("sealed"))
        .map(|listing| listing.flatten().map(|entry| entry.path()).collect())
        .unwrap_or_default();
    files.sort();
    files
}

fn subjects(entries: &[RecordEntry]) -> Vec<String> {
    entries
        .iter()
        .map(|entry| entry.subject.clone().unwrap_or_default())
        .collect()
}

fn read_pane(store: &RecordStore, pane: u64, now: u64) -> Vec<String> {
    let read = store
        .read(&RecordScope::Pane { pane: PaneId(pane) }, now, 5000)
        .unwrap();
    subjects(&read.entries)
}

fn public_key(place: &Path) -> PublicKey {
    let text = std::fs::read_to_string(root(place).join(PUBLIC_FILE)).unwrap();
    PublicKey::from_text(&text).expect("a public key beside the record")
}

fn parsed(record: Value) -> Option<AgentRecord> {
    let line = serde_json::to_vec(&json!({"v": 1, "mark": MARK, "record": record})).unwrap();
    match read_record_line(&line) {
        RecordLine::Record { record, .. } => Some(*record),
        _ => None,
    }
}

fn entry(pane: u64, time: u64, subject: &str) -> RecordEntry {
    parsed(json!({
        "event": "PostToolUse",
        "tool_name": "Bash",
        "subject": subject,
        "tool_use_id": "toolu_01",
        "session_id": "0b7d1c9e-5a43-4f0e-9d2a-6c1e8f3b2a10",
        "duration_ms": 120,
    }))
    .expect("a record line")
    .entry(RecordLevel::Actions, pane, &RecordSite::Local, time)
    .expect("kept at the level of what was done")
}

/// Every byte of every file below a directory.
fn all_bytes(path: &Path) -> Vec<u8> {
    let mut all = Vec::new();
    if let Ok(entries) = std::fs::read_dir(path) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                all.extend(all_bytes(&path));
            } else if let Ok(bytes) = std::fs::read(&path) {
                all.extend(bytes);
            }
        }
    }
    all
}

fn contains(haystack: &[u8], needle: &str) -> bool {
    haystack
        .windows(needle.len())
        .any(|window| window == needle.as_bytes())
}

fn lines(file: &Path) -> Vec<String> {
    std::fs::read_to_string(file)
        .unwrap()
        .lines()
        .map(str::to_owned)
        .collect()
}

fn write_lines(file: &Path, lines: &[String]) {
    std::fs::write(file, lines.join("\n") + "\n").unwrap();
}

/// The place of the first line of a sealed file, from its name.
fn first_place(file: &Path) -> LinePlace {
    let stem = file.file_stem().unwrap().to_str().unwrap();
    LinePlace {
        file: record_seal::file_id(stem).expect("a sealed name"),
        number: 0,
    }
}

// Without the vault.

#[test]
fn without_the_vault_the_files_tell_nothing_but_sizes_and_times() {
    let place = tempfile::tempdir().unwrap();
    let (store, _keys) = sealed_store(place.path());
    let mut remote = entry(
        41,
        NOW,
        "curl -H 'Authorization: Bearer tok-0123' https://intra.example", // gitleaks:allow (test dummy, not a key)
    );
    remote.profile = Some(PROFILE.to_owned());
    store.append(&remote, NOW).unwrap();
    store
        .append(&entry(42, NOW, "cat /home/dev/project/secret-plan.md"), NOW)
        .unwrap();
    let call = Call {
        tool: "Read",
        fields: vec![("file_path", "/home/dev/.ssh/id_ed25519".to_owned())],
    };
    let check = check_entry(
        &call,
        &Verdict::deny("ssh_files"),
        RecordLevel::Actions,
        42,
        &RecordSite::Local,
        NOW,
    )
    .unwrap();
    store.append(&check, NOW).unwrap();
    let prompt = parsed(json!({"event": "UserPromptSubmit", "text": "deploy the thing"}))
        .unwrap()
        .entry(RecordLevel::Prompts, 42, &RecordSite::Local, NOW)
        .unwrap();
    store.append(&prompt, NOW).unwrap();
    store.seal(42, true, NOW + 1).unwrap();

    // Every byte of every file. (Only words of six characters and more,
    // or with characters Base64 does not have: a shorter word could stand
    // in the sealed bytes by chance.)
    let bytes = all_bytes(place.path());
    for told in [
        "tok-0123",
        "Authorization",
        "intra.example",
        "/home/dev",
        "secret-plan",
        "id_ed25519",
        "ssh_files",
        "\"deny\"",
        "deploy the thing",
        "\"Bash\"",
        "PostToolUse",
        "\"Check\"",
        PROFILE,
        "\"pane\"",
        "isolated",
        "\"agent\"",
        "toolu_01",
    ] {
        assert!(!contains(&bytes, told), "{told} stands in a file");
    }
    // Every name: random, no pane, no profile, no time in it.
    for directory in ["sealed", "isolation"] {
        for file in std::fs::read_dir(root(place.path()).join(directory))
            .unwrap()
            .flatten()
        {
            let name = file.file_name().into_string().unwrap();
            let stem = name.strip_suffix(".rec").expect("a sealed file");
            assert!(record_seal::file_id(stem).is_some(), "{name}");
            assert_eq!(
                std::fs::metadata(file.path()).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
    }
    // Nothing of the plain record.
    for plain in ["local", &format!("host-{PROFILE}"), "seals"] {
        assert!(!root(place.path()).join(plain).exists(), "{plain}");
    }
    // With the vault it is all there.
    assert_eq!(read_pane(&store, 41, NOW).len(), 1);
    assert_eq!(read_pane(&store, 42, NOW).len(), 3);
}

#[test]
fn a_record_written_while_the_vault_is_locked_opens_after_it_is_opened() {
    let place = tempfile::tempdir().unwrap();
    let (store, keys) = sealed_store(place.path());
    keys.lock();
    store.append(&entry(1, NOW, "while-locked"), NOW).unwrap();
    store.seal(1, true, NOW + 1).unwrap();
    // Written at once, sealed: nothing waits.
    assert_eq!(sealed_files(place.path()).len(), 1);
    assert_eq!(store.seal_state().waiting, 0);
    assert!(!contains(&all_bytes(place.path()), "while-locked"));
    keys.unlock();
    assert_eq!(read_pane(&store, 1, NOW + 2), ["while-locked"]);

    // Another run, the vault locked from its start: the public key beside
    // the record is not taken on its word (finding H4; the old code sealed
    // to it at once). The entry waits in memory until the vault vouches
    // for the key, and nothing of it is on disk, sealed or plain.
    keys.lock();
    let again = store_with(place.path(), &keys);
    again
        .append(&entry(1, NOW + 3, "next-run"), NOW + 3)
        .unwrap();
    let state = again.seal_state();
    assert!(state.vault);
    assert!(!state.sealing);
    assert_eq!(state.waiting, 1);
    assert_eq!(sealed_files(place.path()).len(), 1);
    assert!(!contains(&all_bytes(place.path()), "next-run"));
    assert!(!root(place.path()).join("local").exists());
    keys.unlock();
    assert_eq!(again.unlocked().unwrap(), KeyCheck::Fine);
    assert_eq!(again.seal_state().waiting, 0);
    assert_eq!(read_pane(&again, 1, NOW + 4), ["while-locked", "next-run"]);
    // Vouched for once, the key is kept in memory: locked again, what
    // comes is written at once.
    keys.lock();
    again
        .append(&entry(1, NOW + 5, "locked-again"), NOW + 5)
        .unwrap();
    assert_eq!(again.seal_state().waiting, 0);
}

#[test]
fn reading_while_the_vault_is_locked_is_refused_everywhere_and_never_empty() {
    let place = tempfile::tempdir().unwrap();
    let (store, keys) = sealed_store(place.path());
    store.append(&entry(4, NOW, "x"), NOW).unwrap();
    keys.lock();
    let pane = RecordScope::Pane { pane: PaneId(4) };
    assert!(matches!(
        store.read(&pane, NOW, 10),
        Err(RecordError::Locked)
    ));
    // A client is told that the vault is locked, not that there is
    // nothing.
    assert!(matches!(
        store.read_for_client(4, NOW, 10),
        Err(RecordError::Locked)
    ));
    assert!(record::needs_the_vault(&RecordError::Locked));
    // Isolation fails closed while the seals cannot be read.
    assert_eq!(store.sealed_through(4), u64::MAX);
    assert!(matches!(store.delete(&pane), Err(RecordError::Locked)));
    assert!(matches!(store.seal_plain(NOW), Err(RecordError::Locked)));
    // Nothing was deleted by the refused deletion.
    assert_eq!(sealed_files(place.path()).len(), 1);
    keys.unlock();
    assert_eq!(read_pane(&store, 4, NOW), ["x"]);
    assert_eq!(store.read_for_client(4, NOW, 10).unwrap().entries.len(), 1);
}

#[test]
fn before_there_is_a_key_entries_wait_in_memory_and_are_sealed_at_the_opening() {
    let place = tempfile::tempdir().unwrap();
    let keys = Keys::open();
    keys.lock();
    let store = store_with(place.path(), &keys);
    store.append(&entry(2, NOW, "waits-1"), NOW).unwrap();
    store
        .append(&entry(2, NOW + 1, "waits-2"), NOW + 1)
        .unwrap();
    store.seal(2, true, NOW + 2).unwrap();
    let state = store.seal_state();
    assert!(state.vault);
    assert!(!state.sealing);
    assert_eq!(state.waiting, 3);
    // Nothing on disk, neither sealed nor plain.
    assert!(!contains(&all_bytes(place.path()), "waits-"));
    assert!(sealed_files(place.path()).is_empty());
    assert!(!root(place.path()).join("local").exists());

    keys.unlock();
    assert_eq!(store.unlocked().unwrap(), KeyCheck::Made);
    let state = store.seal_state();
    assert!(state.sealing);
    assert_eq!(state.waiting, 0);
    assert_eq!(read_pane(&store, 2, NOW + 3), ["waits-1", "waits-2"]);
    // The seal waited too, and holds.
    assert!(store
        .read_for_client(2, NOW + 3, 50)
        .unwrap()
        .entries
        .is_empty());
    assert!(!contains(&all_bytes(place.path()), "waits-"));
}

#[test]
fn the_real_vault_seals_the_record_and_opens_it_again() {
    let place = tempfile::tempdir().unwrap();
    let vault = Arc::new(Vault::open(&place.path().join("vault")));
    let master = Secret::new(b"not-a-real-master-password".to_vec());
    vault.set_up(&master).unwrap();
    let shared: Arc<dyn RecordVault> = vault.clone();
    let store = RecordStore::with_vault(&root(place.path()), RecordLimits::default(), Some(shared))
        .unwrap();
    assert_eq!(store.unlocked().unwrap(), KeyCheck::Made);
    vault.lock();
    store.append(&entry(3, NOW, "with-the-vault"), NOW).unwrap();
    assert!(matches!(
        store.read(&RecordScope::Pane { pane: PaneId(3) }, NOW, 10),
        Err(RecordError::Locked)
    ));
    vault.unlock(&master).unwrap();
    assert_eq!(read_pane(&store, 3, NOW), ["with-the-vault"]);
    // The private key is a secret of the vault, never beside the record.
    let id = SecretId::new(record::RECORD_KEY).unwrap();
    let private = vault.get(&id).unwrap().expect("the key of the record");
    let private = PrivateKey::from_bytes(private.expose()).unwrap();
    assert_eq!(private.public(), public_key(place.path()));
    let hex: String = private
        .expose()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    assert!(!contains(&all_bytes(&root(place.path())), &hex));
    // It is never named among the secrets an export takes along.
    assert!(!mimir_core::secrets::may_leave_in_export(&id));
}

// A line that is changed or moved.

#[test]
fn a_changed_line_is_refused_and_the_rest_still_reads() {
    let place = tempfile::tempdir().unwrap();
    let (store, _keys) = sealed_store(place.path());
    for (at, subject) in ["first", "second", "third"].into_iter().enumerate() {
        let time = NOW + at as u64;
        store.append(&entry(5, time, subject), time).unwrap();
    }
    let [file] = sealed_files(place.path()).try_into().unwrap();
    let mut text = lines(&file);
    // The header, then three entries: change one character in the middle
    // of the second entry.
    assert_eq!(text.len(), 4);
    let middle = text[2].len() / 2;
    let mut changed: Vec<char> = text[2].chars().collect();
    changed[middle] = if changed[middle] == 'A' { 'B' } else { 'A' };
    text[2] = changed.into_iter().collect();
    write_lines(&file, &text);
    let read = store
        .read(&RecordScope::Pane { pane: PaneId(5) }, NOW + 3, 10)
        .unwrap();
    assert_eq!(subjects(&read.entries), ["first", "third"]);
    assert_eq!(read.damaged, 1);

    // A file whose first line was changed is nobody's: counted, not read.
    let mut text = lines(&file);
    let mut header: Vec<char> = text[0].chars().collect();
    header[10] = if header[10] == 'A' { 'B' } else { 'A' };
    text[0] = header.into_iter().collect();
    write_lines(&file, &text);
    let read = store
        .read(&RecordScope::Pane { pane: PaneId(5) }, NOW + 3, 10)
        .unwrap();
    assert!(read.entries.is_empty());
    assert_eq!(read.unopened, 1);
}

/// Each line is bound to the id of its file and its number in it: two
/// lines swapped, a line taken out in the middle, or a line moved into the
/// file of another pane do not open. (Lines cut off at the end of a file
/// are not told: SPEC says so.)
#[test]
fn a_line_moved_within_its_file_or_into_another_does_not_open() {
    let place = tempfile::tempdir().unwrap();
    let (store, _keys) = sealed_store(place.path());
    for (at, subject) in ["one", "two", "three"].into_iter().enumerate() {
        let time = NOW + at as u64;
        store.append(&entry(7, time, subject), time).unwrap();
    }
    store.append(&entry(8, NOW, "other-pane"), NOW).unwrap();
    let pane = |number| RecordScope::Pane {
        pane: PaneId(number),
    };
    // The file of pane 7 has its first line and three more, that of pane
    // 8 its first line and one more.
    let files = sealed_files(place.path());
    let with_lines = |count: usize| {
        files
            .iter()
            .find(|file| lines(file).len() == count)
            .cloned()
            .expect("a file of the pane")
    };
    let seven = with_lines(4);
    let eight = with_lines(2);
    let original = lines(&seven);

    // Two lines swapped within the file.
    let mut swapped = original.clone();
    swapped.swap(1, 2);
    write_lines(&seven, &swapped);
    let read = store.read(&pane(7), NOW + 5, 10).unwrap();
    assert_eq!(subjects(&read.entries), ["three"]);
    assert_eq!(read.damaged, 2);

    // A line taken out in the middle: those after it stand at other
    // numbers now.
    let mut gap = original.clone();
    gap.remove(1);
    write_lines(&seven, &gap);
    let read = store.read(&pane(7), NOW + 5, 10).unwrap();
    assert!(read.entries.is_empty());
    assert_eq!(read.damaged, 2);

    // A line of pane 7 put into the file of pane 8, at the number it had
    // there. Opened, it would not be taken for pane 8 either (an entry
    // says its pane); that it does not open at all is the binding to its
    // file.
    write_lines(&seven, &original);
    let mut other = lines(&eight);
    other[1] = original[1].clone();
    write_lines(&eight, &other);
    let read = store.read(&pane(8), NOW + 5, 10).unwrap();
    assert!(read.entries.is_empty(), "{:?}", subjects(&read.entries));
    assert_eq!(read.damaged, 1);
    // Pane 7 still reads whole.
    assert_eq!(read_pane(&store, 7, NOW + 5), ["one", "two", "three"]);
}

// The public key beside the record.

/// Finding H4: whoever can write beside the record puts a public key of
/// their own there before a start. The old code sealed everything of the
/// run to it until the vault was opened (they could read it, the owner
/// could not), and a key put back before the next start hid that.
#[test]
fn a_swapped_public_key_is_never_sealed_to_and_is_found_at_the_opening() {
    let place = tempfile::tempdir().unwrap();
    let (store, keys) = sealed_store(place.path());
    store.append(&entry(6, NOW, "before-swap"), NOW).unwrap();
    let ours = public_key(place.path());
    drop(store);
    let before = sealed_files(place.path());

    // Somebody puts a key of their own beside the record.
    let theirs = PrivateKey::generate().unwrap();
    let pub_file = root(place.path()).join(PUBLIC_FILE);
    std::fs::write(&pub_file, theirs.public().to_text()).unwrap();
    let theirs_opens = |place: &Path| {
        sealed_files(place).into_iter().any(|file| {
            let first = lines(&file)[0].clone();
            record_seal::open(&theirs, &first_place(&file), first.as_bytes()).is_ok()
        })
    };

    // The next run, the vault locked: nothing is sealed to their key, the
    // entry waits in memory, nothing of it is on disk.
    keys.lock();
    let store = store_with(place.path(), &keys);
    store
        .append(&entry(6, NOW + 1, "to-their-key"), NOW + 1)
        .unwrap();
    assert_eq!(store.seal_state().waiting, 1);
    assert_eq!(sealed_files(place.path()), before);
    assert!(!theirs_opens(place.path()), "a file sealed to their key");
    assert!(!contains(&all_bytes(place.path()), "to-their-key"));

    // At the opening of the vault the swap is found, set right, and told
    // once for the audit log.
    keys.unlock();
    assert_eq!(store.unlocked().unwrap(), KeyCheck::Swapped);
    assert_eq!(public_key(place.path()), ours);
    assert_eq!(store.seal_state().check, Some(KeyCheck::Swapped));
    assert_eq!(store.take_key_finding(), Some(KeyCheck::Swapped));
    // The log took nothing just then: it is not lost (review of `aff75f1c`,
    // L5).
    store.give_back_finding(KeyCheck::Swapped);
    assert_eq!(store.take_key_finding(), Some(KeyCheck::Swapped));
    assert_eq!(store.take_key_finding(), None);
    // It stays said for the run, also after another opening, and is not
    // told to the log twice.
    assert_eq!(store.unlocked().unwrap(), KeyCheck::Swapped);
    assert_eq!(store.take_key_finding(), None);
    // What waited is sealed to ours, and so is what comes.
    store
        .append(&entry(6, NOW + 4, "after-swap"), NOW + 4)
        .unwrap();
    let read = store
        .read(&RecordScope::Pane { pane: PaneId(6) }, NOW + 5, 10)
        .unwrap();
    assert_eq!(
        subjects(&read.entries),
        ["before-swap", "to-their-key", "after-swap"]
    );
    assert_eq!(read.unopened, 0);
    assert_eq!(read.damaged, 0);
    assert!(!theirs_opens(place.path()));
}

// Once a vault was seen, never plain again (finding H2).

/// Renaming the head of the vault in the middle of a run makes it say "not
/// set up". The old code asked that on every write: every entry and every
/// seal after it went into the plain files, and reads switched to them.
#[test]
fn a_vault_hidden_in_the_run_never_turns_the_record_plain() {
    let place = tempfile::tempdir().unwrap();
    let (store, keys) = sealed_store(place.path());
    store.append(&entry(1, NOW, "before-hiding"), NOW).unwrap();
    keys.lock();
    keys.set_up.store(false, Ordering::SeqCst);
    store
        .append(&entry(1, NOW + 1, "after-hiding"), NOW + 1)
        .unwrap();
    store.seal(1, true, NOW + 2).unwrap();
    assert!(store.is_sealed());
    let state = store.seal_state();
    assert!(state.vault);
    // Sealed to the key the vault vouched for in this run: written, and
    // nothing plain.
    assert_eq!(state.waiting, 0);
    for plain in ["local", "seals"] {
        assert!(!root(place.path()).join(plain).exists(), "{plain}");
    }
    assert!(!contains(&all_bytes(place.path()), "after-hiding"));
    // Reads are refused as without the open vault, never served plain.
    let pane = RecordScope::Pane { pane: PaneId(1) };
    assert!(matches!(
        store.read(&pane, NOW + 3, 10),
        Err(RecordError::NoVault)
    ));
    assert!(matches!(
        store.read_for_client(1, NOW + 3, 10),
        Err(RecordError::NoVault)
    ));
    assert!(record::needs_the_vault(&RecordError::NoVault));
    assert_eq!(store.sealed_through(1), u64::MAX);
    // The head back and the vault open: all of it is there, the seal too.
    keys.set_up.store(true, Ordering::SeqCst);
    keys.unlock();
    assert_eq!(
        read_pane(&store, 1, NOW + 3),
        ["before-hiding", "after-hiding"]
    );
    assert_eq!(store.sealed_through(1), u64::MAX);
}

/// The same before a start: what only a vault leaves behind (`record.pub`,
/// or a sealed file of entries) keeps the record sealed, and entries wait
/// in memory. The old code wrote them plain.
#[test]
fn a_vault_hidden_before_a_start_keeps_the_record_from_going_plain() {
    let place = tempfile::tempdir().unwrap();
    let (store, keys) = sealed_store(place.path());
    store.append(&entry(2, NOW, "first-run"), NOW).unwrap();
    drop(store);
    keys.set_up.store(false, Ordering::SeqCst);
    let no_plain = |place: &Path| {
        for plain in ["local", "seals"] {
            assert!(!root(place).join(plain).exists(), "{plain}");
        }
    };

    let next = store_with(place.path(), &keys);
    assert!(next.is_sealed());
    next.append(&entry(2, NOW + 1, "hidden-run"), NOW + 1)
        .unwrap();
    next.seal(2, true, NOW + 2).unwrap();
    assert_eq!(next.seal_state().waiting, 2);
    assert!(!contains(&all_bytes(place.path()), "hidden-run"));
    no_plain(place.path());
    drop(next);

    // The key beside the record gone too: the sealed files still tell.
    std::fs::remove_file(root(place.path()).join(PUBLIC_FILE)).unwrap();
    let next = store_with(place.path(), &keys);
    assert!(next.is_sealed());
    next.append(&entry(2, NOW + 3, "hidden-run"), NOW + 3)
        .unwrap();
    assert_eq!(next.seal_state().waiting, 1);
    no_plain(place.path());
    drop(next);

    // Everything a vault leaves behind gone as well: nothing tells this
    // device from one that never had a vault, and the record is plain
    // (SPEC says so; the window says "no vault").
    for file in sealed_files(place.path()) {
        std::fs::remove_file(file).unwrap();
    }
    let next = store_with(place.path(), &keys);
    assert!(!next.is_sealed());
}

/// Finding V-H1 of the audit of the vault (25 December 2026), second line:
/// a vault that says "I have no key for the record" is given none while a
/// public key says that there was one, beside the record or vouched for
/// earlier in the run. That is also what a vault says whose head was put
/// aside for a moment, and what a vault says that is not the one of this
/// record; a key made then orphans everything sealed so far.
///
/// Fails if `RecordStore::key_of` makes a key in its `None` arm whatever
/// stands beside the record (as it did, calling it `Orphaned` afterwards).
#[test]
fn a_vault_without_the_key_of_a_record_that_has_one_is_given_no_new_key() {
    let place = tempfile::tempdir().unwrap();
    let (store, keys) = sealed_store(place.path());
    let public_file = root(place.path()).join(PUBLIC_FILE);
    let before = std::fs::read(&public_file).unwrap();

    // In the same run: the vault vouched for a key, and has none now.
    *keys.key.lock().unwrap() = None;
    assert!(matches!(
        store.unlocked(),
        Err(RecordError::Vault(SecretError::Damaged))
    ));
    assert!(keys.key.lock().unwrap().is_none(), "no key was made");
    assert_eq!(std::fs::read(&public_file).unwrap(), before);
    assert_eq!(store.seal_state().check, Some(KeyCheck::Orphaned));
    // Told for the log once, however often it is found.
    assert_eq!(store.take_key_finding(), Some(KeyCheck::Orphaned));
    assert!(store.unlocked().is_err());
    assert_eq!(store.take_key_finding(), None);
    drop(store);

    // The next run knows only the file beside the record: the same.
    let next = store_with(place.path(), &keys);
    assert!(matches!(
        next.unlocked(),
        Err(RecordError::Vault(SecretError::Damaged))
    ));
    assert!(keys.key.lock().unwrap().is_none(), "no key was made");
    assert_eq!(std::fs::read(&public_file).unwrap(), before);
    assert_eq!(next.take_key_finding(), Some(KeyCheck::Orphaned));

    // Something else in the place of the public key is a witness as well.
    std::fs::write(&public_file, b"not a key\n").unwrap();
    let other = store_with(place.path(), &keys);
    assert!(other.unlocked().is_err());
    assert!(keys.key.lock().unwrap().is_none(), "no key was made");
    assert_eq!(std::fs::read(&public_file).unwrap(), b"not a key\n");
}

/// Finding V-M3 of the audit of the vault (25 December 2026): a new key of
/// the vault retires the key of the record, and the record makes a new
/// one. Whoever read the old private key under the old way reads nothing
/// that is recorded from then on; what was sealed before still opens, with
/// the retired key the vault keeps.
///
/// Fails if `RecordStore::key_made` takes a retired key for no reason to
/// make a new one (it would answer `Orphaned` and make nothing), or if
/// `opened_header` asks only today's key.
#[test]
fn after_a_new_key_of_the_vault_the_record_gets_a_new_key_and_still_reads_what_was_sealed() {
    let place = tempfile::tempdir().unwrap();
    let (store, keys) = sealed_store(place.path());
    store.append(&entry(4, NOW, "before"), NOW).unwrap();
    let old_public = public_key(place.path());
    let old_private = PrivateKey::from_bytes(keys.key.lock().unwrap().as_ref().unwrap()).unwrap();
    let before = sealed_files(place.path());

    keys.retire_key();
    assert_eq!(store.unlocked().unwrap(), KeyCheck::Renewed);
    // No fault: nothing for the log, and nothing said on the page.
    assert_eq!(store.take_key_finding(), None);
    let new_public = public_key(place.path());
    assert!(new_public != old_public, "the same key pair as before");
    assert!(
        keys.key.lock().unwrap().is_some(),
        "the vault keeps the new key"
    );

    // What comes is sealed to the new key, in a file of its own that the
    // old private key does not open.
    store.append(&entry(4, NOW + 1, "after"), NOW + 1).unwrap();
    let new_files: Vec<PathBuf> = sealed_files(place.path())
        .into_iter()
        .filter(|file| !before.contains(file))
        .collect();
    assert_eq!(new_files.len(), 1);
    let first = lines(&new_files[0])[0].clone();
    let place_of_first = first_place(&new_files[0]);
    assert!(record_seal::open(&old_private, &place_of_first, first.as_bytes()).is_err());

    // Both read, in this run and in the next.
    assert_eq!(read_pane(&store, 4, NOW + 2), ["before", "after"]);
    drop(store);
    let next = store_with(place.path(), &keys);
    assert_eq!(next.unlocked().unwrap(), KeyCheck::Fine);
    assert_eq!(read_pane(&next, 4, NOW + 2), ["before", "after"]);

    // Without the retired key the old file is nobody's: counted, and
    // nothing else is lost.
    keys.retired.lock().unwrap().clear();
    let read = next
        .read(&RecordScope::Pane { pane: PaneId(4) }, NOW + 2, 5000)
        .unwrap();
    assert_eq!(subjects(&read.entries), ["after"]);
    assert_eq!(read.unopened, 1);
}

/// Finding VH-M3 of the review of 25 December 2026: a retired key is the
/// vault's word that the key of the record is to be made anew only for the
/// public key it belongs to. Before, any retired key switched the witness
/// off for good: after the first new key of the vault, "no key although
/// `record.pub` is there" was made anew again.
///
/// Fails if `RecordStore::key_made` renews whenever the vault keeps some
/// retired key (`retired.is_empty() && witnessed`), or takes no sealed file
/// for a witness.
#[test]
fn a_retired_key_speaks_only_for_the_public_key_beside_the_record() {
    let place = tempfile::tempdir().unwrap();
    let (store, keys) = sealed_store(place.path());
    store.append(&entry(4, NOW, "first"), NOW).unwrap();
    keys.retire_key();
    assert_eq!(store.unlocked().unwrap(), KeyCheck::Renewed);
    store.append(&entry(4, NOW + 1, "second"), NOW + 1).unwrap();
    drop(store);
    let public_file = root(place.path()).join(PUBLIC_FILE);
    let ours = std::fs::read(&public_file).unwrap();

    // The vault loses the key of the record (a foreign vault, a head put
    // aside): a retired key from the new key of before is there, and it is
    // not the one of the public key beside the record.
    let kept = keys.key.lock().unwrap().take();
    let next = store_with(place.path(), &keys);
    assert!(matches!(
        next.unlocked(),
        Err(RecordError::Vault(SecretError::Damaged))
    ));
    assert!(keys.key.lock().unwrap().is_none(), "no key was made");
    assert_eq!(std::fs::read(&public_file).unwrap(), ours);
    assert_eq!(next.take_key_finding(), Some(KeyCheck::Orphaned));
    drop(next);

    // The public key taken away as well: the sealed files still say that
    // there was a key.
    std::fs::remove_file(&public_file).unwrap();
    let next = store_with(place.path(), &keys);
    assert!(next.unlocked().is_err());
    assert!(keys.key.lock().unwrap().is_none(), "no key was made");
    assert!(!public_file.exists());
    drop(next);

    // Another public key in its place, with the vault's key back and
    // retired: not the newest retired key's, so nothing is renewed either.
    *keys.key.lock().unwrap() = kept;
    keys.retire_key();
    let theirs = PrivateKey::generate().unwrap().public();
    std::fs::write(&public_file, format!("{}\n", theirs.to_text())).unwrap();
    let next = store_with(place.path(), &keys);
    assert!(next.unlocked().is_err());
    assert!(keys.key.lock().unwrap().is_none(), "no key was made");
}

/// Review of 25 December 2026, "ways this could lock a user out", 2: an
/// orphaned record gets its key anew by the user's act, and only then; the
/// sealed files of before are left where they are.
///
/// Fails if `RecordStore::make_key_anew` makes a key for a record that is
/// not orphaned, removes or rewrites the files of before, or leaves the
/// record orphaned afterwards.
#[test]
fn the_key_of_an_orphaned_record_is_made_anew_only_on_the_users_act() {
    let place = tempfile::tempdir().unwrap();
    let (store, keys) = sealed_store(place.path());
    store.append(&entry(4, NOW, "before"), NOW).unwrap();
    // Not orphaned: refused, and the key stays the one it is.
    assert!(!store.key_is_orphaned());
    let kept = keys.key.lock().unwrap().clone();
    assert!(matches!(
        store.make_key_anew(NOW + 5),
        Err((AnewStep::NotNeeded, RecordError::Invalid(_)))
    ));
    assert_eq!(*keys.key.lock().unwrap(), kept);
    drop(store);

    // The vault has no key for the record any more.
    *keys.key.lock().unwrap() = None;
    let store = store_with(place.path(), &keys);
    assert!(store.unlocked().is_err());
    assert!(store.key_is_orphaned());
    store.append(&entry(4, NOW + 1, "waits"), NOW + 1).unwrap();
    assert_eq!(store.seal_state().waiting, 1);
    // Locked, nothing can be told and nothing is made.
    keys.lock();
    assert!(!store.key_is_orphaned());
    assert!(store.make_key_anew(NOW + 5).is_err());
    assert!(keys.key.lock().unwrap().is_none());
    keys.unlock();

    let before = sealed_files(place.path());
    let bytes_before: Vec<Vec<u8>> = before
        .iter()
        .map(|file| std::fs::read(file).unwrap())
        .collect();
    store.make_key_anew(NOW + 5).unwrap();
    assert!(keys.key.lock().unwrap().is_some());
    assert!(!store.key_is_orphaned());
    assert_eq!(store.seal_state().waiting, 0, "what waited is sealed");
    assert_eq!(store.seal_state().check, Some(KeyCheck::Fine));
    // The files of before are where they were, byte for byte.
    for (file, bytes) in before.iter().zip(&bytes_before) {
        assert_eq!(&std::fs::read(file).unwrap(), bytes);
    }
    // What comes is read; what was sealed before counts as not opened.
    let read = store
        .read(&RecordScope::Pane { pane: PaneId(4) }, NOW + 2, 5000)
        .unwrap();
    assert_eq!(subjects(&read.entries), ["waits"]);
    assert_eq!(read.unopened, 1);
    // A second time there is nothing to make anew.
    assert!(matches!(
        store.make_key_anew(NOW + 5),
        Err((AnewStep::NotNeeded, RecordError::Invalid(_)))
    ));
}

/// Second review of 25 December 2026, VH2-M3: after the key of the record
/// was made anew, the sealed files of isolation that no key opens no longer
/// leave every pane isolated for clients for good. They are set aside, and
/// the strictest finite reading of what they said holds instead: the record
/// of every pane up to that moment stays closed.
///
/// Fails if `RecordStore::make_key_anew` leaves those files among the live
/// ones (every pane then reads as isolated without end), deletes them, or
/// moves them without keeping the floor in the vault first.
#[test]
fn after_the_key_is_made_anew_unreadable_isolation_files_are_set_aside_and_panes_open_again() {
    let place = tempfile::tempdir().unwrap();
    let (store, keys) = sealed_store(place.path());
    store.append(&entry(4, NOW, "before"), NOW).unwrap();
    store.seal(7, true, NOW + 1).unwrap();
    drop(store);
    let live = root(place.path()).join("isolation");
    let aside = root(place.path()).join(mimir_core::record::ISOLATION_ASIDE);
    let files = |directory: &Path| -> Vec<Vec<u8>> {
        let mut found: Vec<PathBuf> = std::fs::read_dir(directory)
            .map(|listing| listing.flatten().map(|entry| entry.path()).collect())
            .unwrap_or_default();
        found.sort();
        found
            .iter()
            .map(|file| std::fs::read(file).unwrap())
            .collect()
    };
    let sealed_isolation = files(&live);
    assert_eq!(sealed_isolation.len(), 1);

    // A vault that has no key for this record, and knows nothing of its
    // panes.
    *keys.key.lock().unwrap() = None;
    *keys.marks.lock().unwrap() = None;
    let store = store_with(place.path(), &keys);
    assert!(store.key_is_orphaned());
    assert_eq!(store.sealed_through(4), u64::MAX, "closed while orphaned");
    assert_eq!(store.isolation_set_aside(), 0);

    let made_at = NOW + 10;
    store.make_key_anew(made_at).unwrap();
    // Kept as they were, in a place nothing reads.
    assert!(files(&live).is_empty());
    assert_eq!(files(&aside), sealed_isolation);
    assert_eq!(store.isolation_set_aside(), 1);
    // Every pane: closed up to that moment, and not for good.
    for pane in [4, 7, 99] {
        assert_eq!(store.sealed_through(pane), made_at, "pane {pane}");
    }
    // The next run reads the same from the vault.
    drop(store);
    let next = store_with(place.path(), &keys);
    next.unlocked().unwrap();
    assert_eq!(next.sealed_through(4), made_at);
    assert_eq!(next.isolation_set_aside(), 1);
}

/// Third review of 25 December 2026, "blind spots": the record's keeper run
/// over the mark a new key of the vault leaves for a key that was gone
/// (`mimir_core::secrets::GONE`), with a real vault.
///
/// Fails if `RecordStore::key_of` takes the mark for a key or makes one in
/// its place without the user's act, if `orphaned` does not see it, if the
/// act cannot write a key over it, or if a later new key of the vault does
/// not retire and renew that key as any other.
#[test]
fn the_record_reads_the_mark_of_a_gone_key_as_orphaned_and_the_act_writes_a_key_over_it() {
    let place = tempfile::tempdir().unwrap();
    let directory = place.path().join("vault");
    let vault = Arc::new(Vault::open(&directory));
    let master = Secret::new(b"not-a-real-master-password".to_vec());
    let new_master = Secret::new(b"not-another-real-master-password".to_vec());
    vault.set_up(&master).unwrap();
    let shared: Arc<dyn RecordVault> = vault.clone();
    let store = RecordStore::with_vault(&root(place.path()), RecordLimits::default(), Some(shared))
        .unwrap();
    assert_eq!(store.unlocked().unwrap(), KeyCheck::Made);
    store.append(&entry(3, NOW, "before"), NOW).unwrap();
    let public = std::fs::read(root(place.path()).join(PUBLIC_FILE)).unwrap();

    // The file of the key is lost, and the vault gets a new key.
    vault.lock();
    std::fs::remove_file(directory.join("secrets").join("record.x25519.json")).unwrap();
    vault.unlock(&master).unwrap();
    vault
        .change_master_password(&master, &new_master, &[])
        .unwrap();
    let name = SecretId::new(record_seal::RECORD_KEY).unwrap();
    let kept = vault.get(&name).unwrap().expect("the mark");
    assert_eq!(kept.expose(), mimir_core::secrets::GONE);

    // Nothing is made by an opening; the record is orphaned.
    assert!(store.unlocked().is_err());
    assert!(store.key_is_orphaned());
    assert_eq!(
        std::fs::read(root(place.path()).join(PUBLIC_FILE)).unwrap(),
        public
    );
    assert_eq!(
        vault.get(&name).unwrap().unwrap().expose(),
        mimir_core::secrets::GONE
    );

    // The user's act writes a real key over the mark.
    store.make_key_anew(NOW + 5).unwrap();
    assert!(!store.key_is_orphaned());
    store.unlocked().unwrap();
    assert_ne!(
        vault.get(&name).unwrap().unwrap().expose(),
        mimir_core::secrets::GONE
    );
    store.append(&entry(3, NOW + 6, "after"), NOW + 6).unwrap();
    assert_eq!(read_pane(&store, 3, NOW + 7), ["after"]);
    // And a later new key of the vault retires it and a new one is made,
    // as for any key of the record.
    vault
        .change_master_password(&new_master, &master, &[])
        .unwrap();
    assert_eq!(store.unlocked().unwrap(), KeyCheck::Renewed);
    assert_eq!(RecordVault::retired_record_keys(&*vault).unwrap().len(), 1);
    assert_eq!(read_pane(&store, 3, NOW + 8), ["after"]);
}

/// Third review of 25 December 2026, VH3-M2: the floor is kept before the
/// key is made. Marks in the vault that do not read stop the act with
/// nothing changed, the record still orphaned, so that it can be repeated;
/// and a move that broke off after the key was made is finished at the
/// next opening.
///
/// Fails if `RecordStore::make_key_anew` makes the key before
/// `close_before_aside` (the record is then "not orphaned" with the
/// unreadable files among the live ones, for good), or if nothing finishes
/// a move that broke off.
#[test]
fn the_key_is_not_made_anew_while_the_marks_do_not_read_and_a_broken_move_is_finished() {
    let place = tempfile::tempdir().unwrap();
    let (store, keys) = sealed_store(place.path());
    store.seal(7, true, NOW + 1).unwrap();
    drop(store);
    let live = root(place.path()).join("isolation");
    let aside = root(place.path()).join(mimir_core::record::ISOLATION_ASIDE);
    let count = |directory: &Path| std::fs::read_dir(directory).map_or(0, |found| found.count());
    assert_eq!(count(&live), 1);
    let public = std::fs::read(root(place.path()).join(PUBLIC_FILE)).unwrap();

    // No key for this record, and marks that do not read.
    *keys.key.lock().unwrap() = None;
    *keys.marks.lock().unwrap() = Some(b"no marks".to_vec());
    let store = store_with(place.path(), &keys);
    assert!(store.key_is_orphaned());
    let stopped = store.make_key_anew(NOW + 10);
    assert!(
        matches!(stopped, Err((AnewStep::Closing, _))),
        "{stopped:?}"
    );
    // Nothing was changed: no key, the same public key, the file in place.
    assert!(keys.key.lock().unwrap().is_none());
    assert_eq!(
        std::fs::read(root(place.path()).join(PUBLIC_FILE)).unwrap(),
        public
    );
    assert_eq!(count(&live), 1);
    assert!(store.key_is_orphaned(), "the act can be repeated");

    // The cause is gone (as after a new master password): the act goes
    // through. Its move is undone here, as if it had broken off.
    *keys.marks.lock().unwrap() = None;
    store.make_key_anew(NOW + 20).unwrap();
    assert_eq!((count(&live), count(&aside)), (0, 1));
    let moved = std::fs::read_dir(&aside).unwrap().next().unwrap().unwrap();
    std::fs::rename(moved.path(), live.join(moved.file_name())).unwrap();
    assert!(!store.key_is_orphaned());
    assert!(store.anew_unfinished(), "the act stays offered");
    assert_eq!(
        store.sealed_through(4),
        u64::MAX,
        "closed until it is finished"
    );
    // The next opening finishes it.
    store.finish_aside(NOW + 30);
    assert!(!store.anew_unfinished());
    assert_eq!((count(&live), count(&aside)), (0, 1));
    assert_eq!(store.sealed_through(4), NOW + 30);
    // And the act itself would have done the same.
    let moved = std::fs::read_dir(&aside).unwrap().next().unwrap().unwrap();
    std::fs::rename(moved.path(), live.join(moved.file_name())).unwrap();
    store.make_key_anew(NOW + 40).unwrap();
    assert_eq!((count(&live), count(&aside)), (0, 1));
    assert!(matches!(
        store.make_key_anew(NOW + 50),
        Err((AnewStep::NotNeeded, _))
    ));
}

/// Second review, VH2-M2: "the key was taken from it" is the likeliest
/// orphan, and the act did not cover it. A vault of format 3 whose file of
/// the record key is gone answers "damaged", not "none": the record was
/// dead, and no action was offered.
///
/// Fails if `RecordStore::orphaned` asks only for `Ok(None)`.
#[test]
fn a_record_key_whose_file_is_gone_counts_as_orphaned_and_can_be_made_anew() {
    let place = tempfile::tempdir().unwrap();
    let directory = place.path().join("vault");
    let vault = Arc::new(Vault::open(&directory));
    let master = Secret::new(b"not-a-real-master-password".to_vec());
    vault.set_up(&master).unwrap();
    let shared: Arc<dyn RecordVault> = vault.clone();
    let store = RecordStore::with_vault(&root(place.path()), RecordLimits::default(), Some(shared))
        .unwrap();
    assert_eq!(store.unlocked().unwrap(), KeyCheck::Made);
    store.append(&entry(3, NOW, "before"), NOW).unwrap();
    assert!(!store.key_is_orphaned());

    std::fs::remove_file(directory.join("secrets").join("record.x25519.json")).unwrap();
    assert!(store.key_is_orphaned());
    // Locked, nothing is told.
    vault.lock();
    assert!(!store.key_is_orphaned());
    vault.unlock(&master).unwrap();

    store.make_key_anew(NOW + 5).unwrap();
    assert!(!store.key_is_orphaned());
    store.append(&entry(3, NOW + 6, "after"), NOW + 6).unwrap();
    assert_eq!(read_pane(&store, 3, NOW + 7), ["after"]);
    // The vault is whole again: nothing of it is missing.
    assert!(vault.findings().unwrap().is_clean());
}

/// A renewal that broke off between the new key in the vault and its public
/// half beside the record is no swap: the public key there is the one of
/// the newest retired key.
///
/// Fails if `RecordStore::key_of` calls every other public key beside the
/// record swapped.
#[test]
fn a_renewal_that_broke_off_before_the_public_key_is_finished_and_is_no_swap() {
    let place = tempfile::tempdir().unwrap();
    let (store, keys) = sealed_store(place.path());
    store.append(&entry(4, NOW, "first"), NOW).unwrap();
    drop(store);
    keys.retire_key();
    // The new key reached the vault; the machine went off before
    // `record.pub` was written.
    let new_key = PrivateKey::generate().unwrap();
    *keys.key.lock().unwrap() = Some(new_key.expose().to_vec());

    let next = store_with(place.path(), &keys);
    assert_eq!(next.unlocked().unwrap(), KeyCheck::Fine);
    assert_eq!(next.take_key_finding(), None);
    assert!(public_key(place.path()) == new_key.public());
    assert_eq!(read_pane(&next, 4, NOW + 1), ["first"]);
}

/// Second review of 25 December 2026, VH2-H1 (and the main session's
/// decision): a retired key of the record is never removed by itself. The
/// rule that removed one "once no sealed file opens with it" removed all
/// of them whenever the record directory listed as empty: missing, not yet
/// copied over, unreadable for a moment. The files that came back never
/// opened again.
///
/// Fails if anything in `RecordStore::unlocked` (or a read) has the vault
/// drop a retired key.
#[test]
fn an_empty_missing_or_unreadable_record_directory_removes_no_retired_key() {
    let place = tempfile::tempdir().unwrap();
    let (store, keys) = sealed_store(place.path());
    store
        .append(&entry(4, NOW, "under-the-first"), NOW)
        .unwrap();
    let numbers = |keys: &Keys| -> Vec<u64> {
        let retired = keys.retired.lock().unwrap();
        retired.iter().map(|(number, _)| *number).collect()
    };
    for _ in 0..3 {
        keys.retire_key();
        assert_eq!(store.unlocked().unwrap(), KeyCheck::Renewed);
    }
    // Every one is kept, also those no file was ever sealed to.
    assert_eq!(numbers(&keys), [1, 2, 3]);
    drop(store);

    let sealed = root(place.path()).join("sealed");
    let aside = place.path().join("sealed-aside");
    // The sealed files are not there at this opening (the directory came
    // later, on a new machine): nothing goes.
    std::fs::rename(&sealed, &aside).unwrap();
    let store = store_with(place.path(), &keys);
    let _ = store.unlocked();
    assert_eq!(numbers(&keys), [1, 2, 3]);
    drop(store);
    // An empty directory: nothing goes.
    std::fs::create_dir(&sealed).unwrap();
    let store = store_with(place.path(), &keys);
    let _ = store.unlocked();
    let _ = store.read(&RecordScope::Pane { pane: PaneId(4) }, NOW + 1, 50);
    assert_eq!(numbers(&keys), [1, 2, 3]);
    drop(store);
    // One that cannot be listed: nothing goes.
    std::fs::set_permissions(&sealed, std::fs::Permissions::from_mode(0o000)).unwrap();
    let store = store_with(place.path(), &keys);
    let _ = store.unlocked();
    assert_eq!(numbers(&keys), [1, 2, 3]);
    drop(store);
    std::fs::set_permissions(&sealed, std::fs::Permissions::from_mode(0o700)).unwrap();

    // The files are back: what was sealed under the first key still reads.
    std::fs::remove_dir(&sealed).unwrap();
    std::fs::rename(&aside, &sealed).unwrap();
    let store = store_with(place.path(), &keys);
    store.unlocked().unwrap();
    assert_eq!(read_pane(&store, 4, NOW + 1), ["under-the-first"]);
}

/// VH2-H1, the same listing as a witness: sealed files that cannot be
/// listed are not "no sealed file". With the public key gone as well, no
/// key is made over files that may be there.
///
/// Fails if `RecordStore::key_made` reads a listing that failed as empty
/// (`sealed_files(..).is_empty()`).
#[test]
fn sealed_files_that_cannot_be_listed_are_not_taken_for_none() {
    let place = tempfile::tempdir().unwrap();
    let (store, keys) = sealed_store(place.path());
    store.append(&entry(4, NOW, "before"), NOW).unwrap();
    drop(store);
    *keys.key.lock().unwrap() = None;
    std::fs::remove_file(root(place.path()).join(PUBLIC_FILE)).unwrap();
    let sealed = root(place.path()).join("sealed");
    std::fs::set_permissions(&sealed, std::fs::Permissions::from_mode(0o000)).unwrap();
    let store = store_with(place.path(), &keys);
    let opened = store.unlocked();
    std::fs::set_permissions(&sealed, std::fs::Permissions::from_mode(0o700)).unwrap();
    // (A run as root lists everything; then the files are the witness.)
    assert!(opened.is_err());
    assert!(keys.key.lock().unwrap().is_none(), "no key was made");
}

/// Finding VH-M4 of the review of 25 December 2026: files put among the
/// entries of the vault under the names of retired keys are not asked, and
/// do not stand in the place of the real ones.
///
/// Fails if the vault takes the names of retired keys from the directory
/// of its entries (`SecretSource::kept`) instead of from its sealed index.
#[test]
fn planted_names_of_retired_keys_do_not_crowd_out_the_real_ones() {
    let place = tempfile::tempdir().unwrap();
    let directory = place.path().join("vault");
    let vault = Arc::new(Vault::open(&directory));
    let master = Secret::new(b"not-a-real-master-password".to_vec());
    let new_master = Secret::new(b"not-another-real-master-password".to_vec());
    vault.set_up(&master).unwrap();
    let shared: Arc<dyn RecordVault> = vault.clone();
    let store = RecordStore::with_vault(&root(place.path()), RecordLimits::default(), Some(shared))
        .unwrap();
    store.unlocked().unwrap();
    store.append(&entry(3, NOW, "before"), NOW).unwrap();
    vault
        .change_master_password(&master, &new_master, &[])
        .unwrap();

    // Whoever can write the directory drops files under names of retired
    // keys with large numbers, shaped like entries.
    let entries = std::fs::read_dir(&directory)
        .unwrap()
        .flatten()
        .map(|found| found.path())
        .find(|path| path.is_dir())
        .expect("the directory of the entries");
    for number in 900..920 {
        let text = json!({
            "id": format!("record/x25519-retired/{number}"),
            "version": 1,
            "nonce": "00",
            "sealed": "00",
        });
        let file = entries.join(format!("record.x25519-retired.{number}.json"));
        std::fs::write(file, text.to_string()).unwrap();
    }

    let retired = RecordVault::retired_record_keys(&*vault).unwrap();
    assert_eq!(retired.len(), 1, "the one the vault retired");
    assert_eq!(retired[0].0, 1);
    assert_eq!(store.unlocked().unwrap(), KeyCheck::Renewed);
    store.append(&entry(3, NOW + 1, "after"), NOW + 1).unwrap();
    assert_eq!(read_pane(&store, 3, NOW + 2), ["before", "after"]);
    // The vault names what was planted, as every file it does not know.
    assert_eq!(vault.findings().unwrap().foreign.len(), 20);
}

/// The same with the real vault: another master password gives the vault
/// a new key, which retires the key of the record under a second name.
///
/// Fails if `Vault::rekey` does not walk `secrets::OWN`
/// (`carried_under_a_new_key`), or if the vault does not hand the retired
/// keys to the record.
#[test]
fn another_master_password_renews_the_key_of_the_record_in_the_real_vault() {
    let place = tempfile::tempdir().unwrap();
    let vault = Arc::new(Vault::open(&place.path().join("vault")));
    let master = Secret::new(b"not-a-real-master-password".to_vec());
    let new_master = Secret::new(b"not-another-real-master-password".to_vec());
    vault.set_up(&master).unwrap();
    let shared: Arc<dyn RecordVault> = vault.clone();
    let store = RecordStore::with_vault(&root(place.path()), RecordLimits::default(), Some(shared))
        .unwrap();
    assert_eq!(store.unlocked().unwrap(), KeyCheck::Made);
    store.append(&entry(3, NOW, "before"), NOW).unwrap();
    let old_public = public_key(place.path());
    let record_key = SecretId::new(record_seal::RECORD_KEY).unwrap();
    let old_private = vault.get(&record_key).unwrap().unwrap();

    vault
        .change_master_password(&master, &new_master, &[])
        .unwrap();
    // The key left its name, and is kept as the first retired one.
    assert!(vault.get(&record_key).unwrap().is_none());
    let retired = RecordVault::retired_record_keys(&*vault).unwrap();
    assert_eq!(retired.len(), 1);
    assert_eq!(retired[0].0, 1);
    assert_eq!(retired[0].1.expose(), old_private.expose());
    assert!(vault.findings().unwrap().is_clean());

    assert_eq!(store.unlocked().unwrap(), KeyCheck::Renewed);
    assert!(public_key(place.path()) != old_public);
    store.append(&entry(3, NOW + 1, "after"), NOW + 1).unwrap();
    assert_eq!(read_pane(&store, 3, NOW + 2), ["before", "after"]);
    assert!(vault.findings().unwrap().is_clean());

    // A second new key: two retired keys, the newest last.
    let renewed = vault.get(&record_key).unwrap().unwrap();
    vault
        .change_master_password(&new_master, &master, &[])
        .unwrap();
    let retired = RecordVault::retired_record_keys(&*vault).unwrap();
    assert_eq!(retired.len(), 2);
    assert_eq!(retired[0].1.expose(), old_private.expose());
    assert_eq!(retired[1].1.expose(), renewed.expose());
    assert_eq!(store.unlocked().unwrap(), KeyCheck::Renewed);
    assert_eq!(read_pane(&store, 3, NOW + 2), ["before", "after"]);
}

/// A vault gone in the run (seen, and its head away now) that still
/// answers from memory is never given a new key of the record: that would
/// orphan everything sealed before. Not a fault of the old code (it took
/// such a vault for none and wrote plain); a guard for the latch, which
/// keeps asking the vault.
#[test]
fn a_vault_gone_in_the_run_is_never_given_a_new_key_of_the_record() {
    let place = tempfile::tempdir().unwrap();
    let keys = Keys::open();
    let store = store_with(place.path(), &keys);
    store.append(&entry(4, NOW, "waits"), NOW).unwrap();
    keys.hidden.store(true, Ordering::SeqCst);
    assert!(matches!(store.unlocked(), Err(RecordError::NoVault)));
    assert!(keys.key.lock().unwrap().is_none());
    assert!(!root(place.path()).join(PUBLIC_FILE).exists());
    assert_eq!(store.seal_state().waiting, 1);
    keys.hidden.store(false, Ordering::SeqCst);
    assert_eq!(store.unlocked().unwrap(), KeyCheck::Made);
    assert_eq!(read_pane(&store, 4, NOW), ["waits"]);
}

/// Only the user's ending of the vault in the window makes the record
/// plain again. The public key and the sealed entries go with the vault
/// (nothing opens them now), so that the next start does not take them
/// for a vault; what waited in memory is written plain, its seal too.
#[test]
fn ending_the_vault_makes_the_record_plain_and_keeps_what_waited() {
    let place = tempfile::tempdir().unwrap();
    let (store, keys) = sealed_store(place.path());
    store.append(&entry(3, NOW, "sealed-gone"), NOW).unwrap();
    drop(store);
    keys.lock();
    let store = store_with(place.path(), &keys);
    store.append(&entry(3, NOW + 1, "waited"), NOW + 1).unwrap();
    store.seal(3, true, NOW + 2).unwrap();
    assert_eq!(store.seal_state().waiting, 2);

    // The user deleted the vault in the window.
    keys.set_up.store(false, Ordering::SeqCst);
    store.vault_ended().unwrap();
    assert!(!store.is_sealed());
    assert!(!store.seal_state().vault);
    assert_eq!(store.seal_state().waiting, 0);
    assert!(!root(place.path()).join(PUBLIC_FILE).exists());
    assert!(sealed_files(place.path()).is_empty());
    assert_eq!(read_pane(&store, 3, NOW + 3), ["waited"]);
    assert!(root(place.path()).join("seals/pane-3").exists());
    assert_eq!(store.sealed_through(3), u64::MAX);
    store
        .append(&entry(3, NOW + 4, "plain-after"), NOW + 4)
        .unwrap();
    assert!(root(place.path()).join("local/pane-3.jsonl").exists());
    // The next start takes nothing for a vault.
    let next = store_with(place.path(), &keys);
    assert!(!next.is_sealed());
}

/// Review of `aff75f1c`, L4. Fails if a line that waited, and could not be
/// written plain when the vault ended, is gone without being counted; or if a
/// record somebody holds at that moment goes on sealing for a vault that is
/// gone.
#[test]
fn what_waited_and_could_not_be_written_when_the_vault_ended_is_counted() {
    let place = tempfile::tempdir().unwrap();
    let (store, keys) = sealed_store(place.path());
    drop(store);
    keys.lock();
    let store = store_with(place.path(), &keys);
    store.append(&entry(3, NOW + 1, "waited"), NOW + 1).unwrap();
    store.append(&entry(4, NOW + 2, "waited"), NOW + 2).unwrap();
    store.seal(3, true, NOW + 3).unwrap();
    keys.set_up.store(false, Ordering::SeqCst);
    let held = std::fs::File::open(root(place.path())).unwrap();
    held.lock().unwrap();
    store.vault_ended().unwrap_err();
    drop(held);
    let unwritten = |store: &RecordStore| -> u64 {
        let limited = store.limited();
        limited.iter().map(|limited| limited.note.unwritten).sum()
    };
    assert_eq!(unwritten(&store), 2);
    assert_eq!(store.seal_state().waiting, 0);
    assert!(!store.is_sealed());
    assert_eq!(store.sealed_through(3), u64::MAX, "the mark is there");
    store.append(&entry(3, NOW + 4, "after"), NOW + 4).unwrap();
    assert_eq!(read_pane(&store, 3, NOW + 5), ["after"]);
}

/// The record and the seals of a run share one latch: a vault hidden
/// before the start, with the record's key left beside the record, is
/// "gone" for the seals too (rights entries count only with a seal), not
/// "no vault" (every entry counts as stored). On the old code the seals
/// had a latch of their own that nothing set at a start.
#[test]
fn the_seals_take_a_vault_the_record_saw_at_the_start_as_gone() {
    let place = tempfile::tempdir().unwrap();
    let (store, keys) = sealed_store(place.path());
    drop(store);
    keys.set_up.store(false, Ordering::SeqCst);
    let seen = VaultSeen::new();
    let vault: Arc<dyn RecordVault> = keys.clone();
    let record = RecordStore::with_vault_seen(
        &root(place.path()),
        RecordLimits::default(),
        Some(vault),
        seen.clone(),
    )
    .unwrap();
    let seals = Seals::with_seen(MemorySeals::not_set_up(), seen);
    assert_eq!(seals.state(), SealState::Gone);
    assert!(record.is_sealed());
    // Only the user's ending lowers it, for both.
    seals.vault_ended();
    assert_eq!(seals.state(), SealState::NoVault);
    assert!(!record.is_sealed());
}

// Without a vault: plain, as before the seal.

#[test]
fn without_a_vault_the_record_is_plain_as_before_and_says_so() {
    let place = tempfile::tempdir().unwrap();
    let keys = Keys::open();
    keys.set_up.store(false, Ordering::SeqCst);
    let store = store_with(place.path(), &keys);
    store.append(&entry(9, NOW, "plain-now"), NOW).unwrap();
    store.seal(9, true, NOW + 1).unwrap();
    let state = store.seal_state();
    assert!(!state.vault);
    assert!(!state.sealing);
    assert!(!store.is_sealed());
    assert!(root(place.path()).join("local/pane-9.jsonl").exists());
    assert!(root(place.path()).join("seals/pane-9").exists());
    assert!(contains(&all_bytes(place.path()), "plain-now"));
    // Read as before, and kept from clients while isolated.
    assert_eq!(read_pane(&store, 9, NOW + 2), ["plain-now"]);
    assert!(store
        .read_for_client(9, NOW + 2, 50)
        .unwrap()
        .entries
        .is_empty());
    // Removing "the plain record of before" is for a run with a vault.
    assert!(matches!(store.remove_plain(), Err(RecordError::NoVault)));

    // The vault is set up: what comes is sealed (here once the key is made),
    // the plain files stay and are offered, the isolation holds.
    keys.set_up.store(true, Ordering::SeqCst);
    assert_eq!(store.unlocked().unwrap(), KeyCheck::Made);
    store
        .append(&entry(9, NOW + 3, "sealed-now"), NOW + 3)
        .unwrap();
    assert!(!contains(&all_bytes(place.path()), "sealed-now"));
    assert_eq!(read_pane(&store, 9, NOW + 4), ["sealed-now"]);
    assert_eq!(store.seal_state().plain_files, 1);
    assert_eq!(store.sealed_through(9), u64::MAX);
    store.seal(9, false, NOW + 5).unwrap();
    assert_eq!(store.sealed_through(9), NOW + 5);
}

// The plain record beside the vault.

/// A file of the plain record as Mimir wrote it before the seal.
fn plain_line(entry: &RecordEntry) -> String {
    let mut line = serde_json::Map::new();
    line.insert("v".to_owned(), json!(1));
    line.insert("kind".to_owned(), json!("agent"));
    if let Value::Object(fields) = serde_json::to_value(entry).unwrap() {
        line.extend(fields);
    }
    format!("{}\n", Value::Object(line))
}

fn write_plain(root: &Path, directory: &str, name: &str, text: &str) {
    use std::os::unix::fs::DirBuilderExt;
    let directory = root.join(directory);
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&directory)
        .unwrap();
    let path = directory.join(name);
    std::fs::write(&path, text).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
}

fn plain_record(place: &Path) -> PathBuf {
    let root = root(place);
    write_plain(
        &root,
        "local",
        "pane-3.jsonl",
        &plain_line(&entry(3, NOW - DAY, "plain-before")),
    );
    let mut remote = entry(4, NOW - DAY, "plain-on-host");
    remote.profile = Some(PROFILE.to_owned());
    write_plain(
        &root,
        &format!("host-{PROFILE}"),
        "pane-4.jsonl",
        &plain_line(&remote),
    );
    write_plain(&root, "seals", "pane-3", "isolated");
    root
}

#[test]
fn the_plain_record_beside_the_vault_is_listed_and_sealed_only_on_request() {
    let place = tempfile::tempdir().unwrap();
    let root = plain_record(place.path());
    let (store, _keys) = sealed_store(place.path());
    store.append(&entry(3, NOW, "sealed-after"), NOW).unwrap();
    store.tidy(NOW);

    // Listed with its days, left alone, and not read as the record.
    let state = store.seal_state();
    assert_eq!(state.plain_files, 2);
    assert!(state.plain_bytes > 0);
    assert!(state.plain_oldest.is_some() && state.plain_oldest <= state.plain_newest);
    assert!(root.join("local/pane-3.jsonl").exists());
    assert!(root.join("seals/pane-3").exists());
    assert_eq!(read_pane(&store, 3, NOW), ["sealed-after"]);
    // Its isolation still counts for clients.
    assert_eq!(store.sealed_through(3), u64::MAX);

    // On request: sealed, and only then the plain files go.
    assert_eq!(store.seal_plain(NOW).unwrap(), 2);
    assert_eq!(store.seal_state().plain_files, 0);
    for gone in ["local", &format!("host-{PROFILE}"), "seals"] {
        assert!(!root.join(gone).exists(), "{gone}");
    }
    assert!(!contains(&all_bytes(&root), "plain-"));
    assert_eq!(read_pane(&store, 3, NOW), ["plain-before", "sealed-after"]);
    assert_eq!(read_pane(&store, 4, NOW), ["plain-on-host"]);
    // The isolation of before still holds, and a lifting after it wins.
    assert_eq!(store.sealed_through(3), u64::MAX);
    store.seal(3, false, NOW + 1).unwrap();
    assert_eq!(store.sealed_through(3), NOW + 1);
}

#[test]
fn the_plain_record_beside_the_vault_is_removed_only_on_request() {
    let place = tempfile::tempdir().unwrap();
    let root = plain_record(place.path());
    let (store, _keys) = sealed_store(place.path());
    // Opening the vault again changes nothing of it.
    store.unlocked().unwrap();
    assert_eq!(store.seal_state().plain_files, 2);
    assert_eq!(store.remove_plain().unwrap(), 2);
    for gone in ["local", &format!("host-{PROFILE}"), "seals"] {
        assert!(!root.join(gone).exists(), "{gone}");
    }
    assert!(read_pane(&store, 3, NOW).is_empty());
    assert_eq!(store.seal_state().plain_files, 0);
}

// The limits, deletion and isolation of the sealed record.

// Changed with finding M5 of the audit of the hooks on hosts (was
// `a_sealed_pane_keeps_two_files_of_a_run_and_old_files_go_when_tidied`):
// the old test held fast that 40 lines within a moment push the first ones
// out of the two files of a pane. Now the first ones stay and what is
// beyond the budget of the hour is counted. Fails without the call of
// `self.charged(..)` in `RecordStore::append`.
#[test]
fn a_sealed_pane_keeps_the_budget_of_its_hour_and_old_files_go_when_tidied() {
    let place = tempfile::tempdir().unwrap();
    let keys = Keys::open();
    let limits = RecordLimits {
        file_bytes: 4096,
        store_bytes: 256 << 20,
        age_ms: 30 * DAY,
    };
    let store = store_with_limits(place.path(), &keys, limits);
    store.unlocked().unwrap();
    for at in 0..40 {
        let time = NOW + at;
        store
            .append(&entry(1, time, &format!("command number {at:04}")), time)
            .unwrap();
    }
    let files = sealed_files(place.path());
    assert_eq!(files.len(), 1, "{files:?}");
    for file in &files {
        assert!(std::fs::metadata(file).unwrap().len() <= 4096);
    }
    // The first entries are there; the flood pushed nothing out, and what
    // came beyond the budget of the hour was counted and not stored.
    let shown = read_pane(&store, 1, NOW + 40);
    assert_eq!(
        shown.first().map(String::as_str),
        Some("command number 0000")
    );
    assert!(!shown.iter().any(|subject| subject == "command number 0039"));
    let limited = store.limited();
    assert_eq!(limited.len(), 1);
    assert_eq!(limited[0].pane, Some(1));
    assert_eq!(limited[0].note.over_budget, 40 - shown.len() as u64);
    assert_eq!(limited[0].note.pushed_out, 0);

    // A day later a new file begins; 31 days after the last entry the old
    // ones are gone, by their time alone, with no key.
    let later = NOW + DAY + 1;
    store
        .append(&entry(1, later, "a-day-later"), later)
        .unwrap();
    keys.lock();
    store.tidy(later + 31 * DAY);
    assert!(sealed_files(place.path()).is_empty());
}

#[test]
fn deleting_a_sealed_pane_or_host_removes_its_files_and_all_of_it_needs_no_key() {
    let place = tempfile::tempdir().unwrap();
    let (store, keys) = sealed_store(place.path());
    let mut on_host = entry(7, NOW, "first-vm-cmd");
    on_host.profile = Some(PROFILE.to_owned());
    for kept in [&entry(6, NOW, "local-command"), &on_host] {
        store.append(kept, NOW).unwrap();
    }
    store.seal(6, true, NOW).unwrap();
    assert_eq!(
        store
            .delete(&RecordScope::Pane { pane: PaneId(6) })
            .unwrap(),
        1
    );
    assert!(read_pane(&store, 6, NOW).is_empty());
    assert_eq!(read_pane(&store, 7, NOW), ["first-vm-cmd"]);
    // The seal stays.
    assert_eq!(store.sealed_through(6), u64::MAX);
    store
        .delete(&RecordScope::Host {
            profile: Some(PROFILE.to_owned()),
        })
        .unwrap();
    assert!(read_pane(&store, 7, NOW).is_empty());

    store.append(&entry(8, NOW, "x"), NOW).unwrap();
    keys.lock();
    assert_eq!(store.delete(&RecordScope::All {}).unwrap(), 1);
    assert!(sealed_files(place.path()).is_empty());
    keys.unlock();
    assert_eq!(store.sealed_through(6), u64::MAX);
}

#[test]
fn a_sealed_pane_isolated_later_takes_its_earlier_record_out_of_reach_for_good() {
    let place = tempfile::tempdir().unwrap();
    let (store, _keys) = sealed_store(place.path());
    store.append(&entry(6, NOW, "before"), NOW).unwrap();
    assert_eq!(store.read_for_client(6, NOW, 50).unwrap().entries.len(), 1);
    store.seal(6, true, NOW + 1).unwrap();
    store.append(&entry(6, NOW + 2, "during"), NOW + 2).unwrap();
    assert!(store
        .read_for_client(6, NOW + 2, 50)
        .unwrap()
        .entries
        .is_empty());
    store.seal(6, false, NOW + 3).unwrap();
    store.append(&entry(6, NOW + 4, "after"), NOW + 4).unwrap();
    let told = store.read_for_client(6, NOW + 5, 50).unwrap();
    assert_eq!(subjects(&told.entries), ["after"]);
    assert!(!told.complete);
    // The window sees all of it.
    assert_eq!(read_pane(&store, 6, NOW + 5), ["before", "during", "after"]);

    // A file of seals that does not open could be anybody's: every pane
    // counts as isolated for clients.
    let isolation = root(place.path()).join("isolation");
    let [file] = std::fs::read_dir(&isolation)
        .unwrap()
        .flatten()
        .map(|item| item.path())
        .collect::<Vec<_>>()
        .try_into()
        .unwrap();
    let mut text = lines(&file);
    text[1] = text[1].chars().rev().collect();
    write_lines(&file, &text);
    assert_eq!(store.sealed_through(99), u64::MAX);
    assert!(store
        .read_for_client(6, NOW + 5, 50)
        .unwrap()
        .entries
        .is_empty());
}

/// The third review of 22 December 2026, M6: deleting the files of
/// isolation does not give a client the record of the time a pane was
/// isolated. The vault keeps what they said.
///
/// On the old code only the files counted: with them gone, `sealed_through`
/// was 0 and the client read "during".
#[test]
fn deleting_the_files_of_isolation_gives_clients_nothing_they_kept_back() {
    let place = tempfile::tempdir().unwrap();
    let (store, keys) = sealed_store(place.path());
    store.append(&entry(6, NOW, "before"), NOW).unwrap();
    store.seal(6, true, NOW + 1).unwrap();
    store.append(&entry(6, NOW + 2, "during"), NOW + 2).unwrap();
    store.seal(6, false, NOW + 3).unwrap();
    store.append(&entry(6, NOW + 4, "after"), NOW + 4).unwrap();
    assert!(keys.marks.lock().unwrap().is_some(), "kept in the vault");

    std::fs::remove_dir_all(root(place.path()).join("isolation")).unwrap();

    assert_eq!(store.sealed_through(6), NOW + 3);
    let told = store.read_for_client(6, NOW + 5, 50).unwrap();
    assert_eq!(subjects(&told.entries), ["after"]);
    // A new run on the same files and the same vault says the same.
    drop(store);
    let again = store_with(place.path(), &keys);
    assert_eq!(again.sealed_through(6), NOW + 3);
}

/// A pane isolated while the vault is locked: the mark reaches the vault
/// at the opening, and the pane stays isolated for clients after its file
/// is gone. Marks the vault keeps that do not read isolate every pane.
#[test]
fn a_mark_written_while_locked_reaches_the_vault_at_the_opening() {
    let place = tempfile::tempdir().unwrap();
    let (store, keys) = sealed_store(place.path());
    keys.lock();
    store.seal(4, true, NOW).unwrap();
    keys.unlock();
    assert_eq!(store.unlocked().unwrap(), KeyCheck::Fine);
    std::fs::remove_dir_all(root(place.path()).join("isolation")).unwrap();
    drop(store);
    let again = store_with(place.path(), &keys);
    assert_eq!(again.sealed_through(4), u64::MAX);

    *keys.marks.lock().unwrap() = Some(b"{not marks".to_vec());
    assert_eq!(again.sealed_through(5), u64::MAX);
}

/// Where the vault keeps no marks yet (a vault of before), what the files
/// say is kept in it at the first opening.
#[test]
fn the_files_of_isolation_of_before_are_kept_in_the_vault_at_the_first_opening() {
    let place = tempfile::tempdir().unwrap();
    let (store, keys) = sealed_store(place.path());
    store.seal(2, true, NOW).unwrap();
    store.seal(2, false, NOW + 1).unwrap();
    // As a vault of before the marks: it keeps none.
    *keys.marks.lock().unwrap() = None;
    drop(store);
    let again = store_with(place.path(), &keys);
    again.unlocked().unwrap();
    assert!(keys.marks.lock().unwrap().is_some());
    std::fs::remove_dir_all(root(place.path()).join("isolation")).unwrap();
    assert_eq!(again.sealed_through(2), NOW + 1);
}

// What is recorded, and how it is shown.

/// Terminal content never comes into the record: a line that carries the
/// output of a tool is dropped whole, and what is kept of a call has no
/// output, sealed or not.
#[test]
fn terminal_content_is_never_recorded() {
    let place = tempfile::tempdir().unwrap();
    let (store, _keys) = sealed_store(place.path());
    assert!(parsed(json!({
        "event": "PostToolUse",
        "tool_name": "Bash",
        "subject": "cat notes",
        "tool_response": {"stdout": "screen-secret"},
    }))
    .is_none());
    assert!(parsed(json!({"event": "PostToolUse", "output": "screen-secret"})).is_none());
    store.append(&entry(2, NOW, "cat notes"), NOW).unwrap();
    let read = store
        .read(&RecordScope::Pane { pane: PaneId(2) }, NOW, 10)
        .unwrap();
    let shown = serde_json::to_string(&read.entries).unwrap();
    assert!(!shown.contains("screen-secret"));
    assert!(!shown.contains("stdout"));
}

/// Finding V7: control, escape, direction and zero-width characters from a
/// host come out as their codes wherever the record is shown, to the
/// window and to a client, plain or sealed, also from a file written
/// before this rule; what is on disk is what arrived.
#[test]
fn control_escape_and_bidi_characters_from_a_host_come_out_cleaned() {
    let sent =
        "ls\u{1b}[2J\u{1b}]0;owned\u{7}\u{202e}gpj.exe\u{2066}x\u{2069}\u{200b}\u{9b}31m\u{7f}";
    assert_eq!(
        record::cleaned(sent),
        "ls\\u{1b}[2J\\u{1b}]0;owned\\u{7}\\u{202e}gpj.exe\\u{2066}x\\u{2069}\\u{200b}\\u{9b}31m\\u{7f}"
    );
    let from_host = |pane: u64| {
        let mut kept = parsed(json!({
            "event": "PostToolUse",
            "tool_name": "Bash",
            "subject": sent,
        }))
        .unwrap()
        .entry(
            RecordLevel::Actions,
            pane,
            &RecordSite::Host(PROFILE.to_owned()),
            NOW,
        )
        .unwrap();
        kept.agent_type = Some("x\u{202e}y".to_owned());
        kept
    };
    let prompt = parsed(json!({"event": "UserPromptSubmit", "text": "hi\u{2067}there\r\n"}))
        .unwrap()
        .entry(
            RecordLevel::Prompts,
            7,
            &RecordSite::Host(PROFILE.to_owned()),
            NOW,
        )
        .unwrap();
    let clean = |entry: &RecordEntry| {
        let texts = [
            entry.subject.as_deref(),
            entry.text.as_deref(),
            entry.agent_type.as_deref(),
            Some(entry.event.as_str()),
        ];
        texts.into_iter().flatten().all(|text| {
            text.chars()
                .all(|character| !mimir_core::pane_name::is_refused(character))
        })
    };

    // Sealed: the window and a client.
    let place = tempfile::tempdir().unwrap();
    let (store, _keys) = sealed_store(place.path());
    store.append(&from_host(7), NOW).unwrap();
    store.append(&prompt, NOW).unwrap();
    let read = store
        .read(&RecordScope::Pane { pane: PaneId(7) }, NOW, 10)
        .unwrap();
    assert_eq!(read.entries.len(), 2);
    assert!(read.entries.iter().all(clean), "{:?}", read.entries);
    assert!(read
        .entries
        .iter()
        .any(|entry| entry.text.as_deref() == Some("hi\\u{2067}there\\u{d}\\u{a}")));
    let told = store.read_for_client(7, NOW, 10).unwrap();
    assert_eq!(told.entries.len(), 2);
    assert!(told.entries.iter().all(clean));

    // Plain, from a file written before the rule, by a host that sent it.
    let plain = tempfile::tempdir().unwrap();
    write_plain(
        &root(plain.path()),
        &format!("host-{PROFILE}"),
        "pane-8.jsonl",
        &plain_line(&from_host(8)),
    );
    let store = RecordStore::open(&root(plain.path())).unwrap();
    assert!(contains(&all_bytes(plain.path()), "\u{202e}gpj"));
    let read = store
        .read(&RecordScope::Pane { pane: PaneId(8) }, NOW, 10)
        .unwrap();
    assert_eq!(read.entries.len(), 1);
    assert!(read.entries.iter().all(clean));
    assert_eq!(
        read.entries[0].subject.as_deref(),
        Some(record::cleaned(sent).as_str())
    );
    assert!(store
        .read_for_client(8, NOW, 10)
        .unwrap()
        .entries
        .iter()
        .all(clean));
}

#[test]
fn a_store_without_a_vault_seals_nothing_and_a_relative_place_is_refused() {
    let place = tempfile::tempdir().unwrap();
    let keys = Keys::open();
    let vault: Arc<dyn RecordVault> = keys;
    assert!(
        RecordStore::with_vault(Path::new("relative"), RecordLimits::default(), Some(vault))
            .is_err()
    );
    let store = RecordStore::open(&root(place.path())).unwrap();
    assert!(!store.is_sealed());
    assert!(matches!(store.unlocked(), Err(RecordError::NoVault)));
    assert!(matches!(store.seal_plain(NOW), Err(RecordError::NoVault)));
}

/// The second witness (finding H5): a vault was moved away before this
/// start, and the record's key and sealed files were taken away with it.
/// Only the marker beside the record is left. Entries wait in memory and
/// nothing is written plain. On the old code nothing was left that a start took for a vault: the record
/// was plain, and the entry stood in a file in clear.
#[test]
fn a_marker_beside_the_record_keeps_it_from_going_plain_after_the_vault_was_moved() {
    let place = tempfile::tempdir().unwrap();
    mimir_core::vault_marker::VaultMarkers::new([root(place.path())])
        .write()
        .unwrap();
    let keys = Keys::open();
    keys.set_up.store(false, Ordering::SeqCst);
    let store = store_with(place.path(), &keys);
    assert!(store.is_sealed(), "the vault counts as missing, not absent");
    store
        .append(&entry(4, NOW, "while-the-vault-is-away"), NOW)
        .unwrap();
    assert!(!contains(
        &all_bytes(place.path()),
        "while-the-vault-is-away"
    ));
    assert!(!root(place.path()).join("local").exists());
    let state = store.seal_state();
    assert!(state.vault);
    assert_eq!(state.waiting, 1);
}
