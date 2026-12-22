//! The record of the agents sealed with the vault ("Verschlüsselt mit dem
//! Vault" in docs/SPEC.md, the owner's decision D3 of 22 December 2026):
//! written while the vault is locked, read only while it is open, nothing
//! but sizes and times without it, a line that is changed or moved does not
//! open, the public key beside the record is checked, the plain record is
//! sealed or removed only on the owner's word, a run without a vault keeps
//! the plain record as before, and text from a host is cleaned wherever it
//! is shown.
//!
//! The plain record of a run without a vault is tested in `record.rs`,
//! unchanged from before the seal.

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use mimir_core::guard::{Call, Verdict};
use mimir_core::record::{
    self, check_entry, read_record_line, AgentRecord, KeyCheck, RecordError, RecordLimits,
    RecordLine, RecordSite, RecordStore, RecordVault, PUBLIC_FILE,
};
use mimir_core::record_seal::{self, LinePlace, PrivateKey, PublicKey};
use mimir_core::secrets::{Secret, SecretError, SecretId, SecretSource, Vault};
use mimir_proto::{PaneId, RecordEntry, RecordLevel, RecordScope};
use serde_json::{json, Value};

/// A vault for the tests: set up or not, open or locked, and the one key
/// of the record.
struct Keys {
    set_up: AtomicBool,
    open: AtomicBool,
    key: Mutex<Option<Vec<u8>>>,
}

impl Keys {
    fn open() -> Arc<Self> {
        Arc::new(Self {
            set_up: AtomicBool::new(true),
            open: AtomicBool::new(true),
            key: Mutex::new(None),
        })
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
        self.set_up.load(Ordering::SeqCst)
    }

    fn record_key(&self) -> Result<Option<Secret>, SecretError> {
        self.opened()?;
        Ok(self.key.lock().unwrap().clone().map(Secret::new))
    }

    fn keep_record_key(&self, key: &Secret) -> Result<(), SecretError> {
        self.opened()?;
        *self.key.lock().unwrap() = Some(key.expose().to_vec());
        Ok(())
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
    // the record is enough to write.
    keys.lock();
    let again = store_with(place.path(), &keys);
    again
        .append(&entry(1, NOW + 3, "next-run"), NOW + 3)
        .unwrap();
    assert_eq!(again.seal_state().waiting, 0);
    keys.unlock();
    assert_eq!(again.unlocked().unwrap(), KeyCheck::Fine);
    assert_eq!(read_pane(&again, 1, NOW + 4), ["while-locked", "next-run"]);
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

#[test]
fn a_swapped_public_key_is_found_named_and_not_used() {
    let place = tempfile::tempdir().unwrap();
    let (store, keys) = sealed_store(place.path());
    store.append(&entry(6, NOW, "before-swap"), NOW).unwrap();
    let ours = public_key(place.path());
    drop(store);

    // Somebody puts a key of their own beside the record.
    let theirs = PrivateKey::generate().unwrap();
    let pub_file = root(place.path()).join(PUBLIC_FILE);
    std::fs::write(&pub_file, theirs.public().to_text()).unwrap();

    // The next run writes to it while the vault is locked...
    keys.lock();
    let store = store_with(place.path(), &keys);
    store
        .append(&entry(6, NOW + 1, "to-their-key"), NOW + 1)
        .unwrap();
    // ...and they can read that file.
    let theirs_opens = sealed_files(place.path()).into_iter().any(|file| {
        let first = lines(&file)[0].clone();
        record_seal::open(&theirs, &first_place(&file), first.as_bytes()).is_ok()
    });
    assert!(theirs_opens, "a file sealed to their key");

    // At the opening of the vault the swap is found and set right.
    keys.unlock();
    assert_eq!(store.unlocked().unwrap(), KeyCheck::Swapped);
    assert_eq!(public_key(place.path()), ours);
    assert_eq!(store.seal_state().check, Some(KeyCheck::Swapped));
    // It stays said for the run, also after another opening.
    assert_eq!(store.unlocked().unwrap(), KeyCheck::Swapped);
    // Their key is used no more: what comes is sealed to ours.
    store
        .append(&entry(6, NOW + 4, "after-swap"), NOW + 4)
        .unwrap();
    let read = store
        .read(&RecordScope::Pane { pane: PaneId(6) }, NOW + 5, 10)
        .unwrap();
    assert_eq!(subjects(&read.entries), ["before-swap", "after-swap"]);
    assert_eq!(read.unopened, 1);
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

#[test]
fn a_sealed_pane_keeps_two_files_of_a_run_and_old_files_go_when_tidied() {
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
    assert!(files.len() <= 2, "{files:?}");
    for file in &files {
        assert!(std::fs::metadata(file).unwrap().len() <= 4096);
    }
    let shown = read_pane(&store, 1, NOW + 40);
    assert_eq!(
        shown.last().map(String::as_str),
        Some("command number 0039")
    );
    assert!(!shown.iter().any(|subject| subject == "command number 0000"));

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
