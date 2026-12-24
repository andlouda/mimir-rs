//! The entries of the isolated panes and the marks of their sessions,
//! against a vault that is only in memory and can be locked, emptied and
//! broken, and a store in a directory of the test. Above each test stands
//! the line of the program to revert to see it fail.
//!
//! The same against the real vault, with its limit for one secret:
//! `tests/isolated_marks_vault.rs`.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};

use super::marks::{chunk_name, is_chunk_name, CHUNK_MARKS, MAX_CHUNKS, MAX_MARKS};
use super::*;

const PROJECT: &str = "-home-u-proj";
const ID: &str = "0b7d1c9e-5a3f-4c21-9d8e-7f6a5b4c3d2e";
const OTHER: &str = "11111111-2222-4333-8444-555555555555";
const PROFILE: &str = "0123456789abcdef0123456789abcdef";

/// 0: open, format 3. 1: locked. 2: open, an older format. 3: not set up.
#[derive(Default)]
struct Memory {
    state: AtomicU8,
    refuses_writes: AtomicBool,
    kept: Mutex<HashMap<String, Vec<u8>>>,
}

impl Memory {
    fn set(&self, state: u8) {
        self.state.store(state, Ordering::SeqCst);
    }

    fn text(&self, name: &str) -> Option<String> {
        let kept = self.kept.lock().unwrap();
        kept.get(name).map(|bytes| String::from_utf8_lossy(bytes).into_owned())
    }

    fn take(&self, name: &str) -> Option<Vec<u8>> {
        self.kept.lock().unwrap().remove(name)
    }

    fn plant(&self, name: &str, bytes: Vec<u8>) {
        self.kept.lock().unwrap().insert(name.to_owned(), bytes);
    }
}

impl RecordsVault for Memory {
    fn why_not(&self) -> Option<MarksUnknown> {
        match self.state.load(Ordering::SeqCst) {
            0 => None,
            1 => Some(MarksUnknown::VaultLocked),
            2 => Some(MarksUnknown::NotTakenOver),
            _ => Some(MarksUnknown::NoVault),
        }
    }

    fn get(&self, id: &SecretId) -> Result<Option<Secret>, SecretError> {
        if self.why_not().is_some() {
            return Err(SecretError::Locked);
        }
        let kept = self.kept.lock().unwrap();
        Ok(kept.get(id.as_str()).map(|bytes| Secret::new(bytes.clone())))
    }

    fn put(&self, id: &SecretId, secret: &Secret) -> Result<(), SecretError> {
        if self.why_not().is_some() || self.refuses_writes.load(Ordering::SeqCst) {
            return Err(SecretError::Locked);
        }
        // What the real vault takes for one secret.
        if secret.expose().len() > crate::secrets::MAX_SECRET {
            return Err(SecretError::TooLarge);
        }
        let mut kept = self.kept.lock().unwrap();
        kept.insert(id.as_str().to_owned(), secret.expose().to_vec());
        Ok(())
    }
}

struct Set {
    vault: Arc<Memory>,
    store: Arc<Store>,
    records: IsolatedRecords,
    directory: tempfile::TempDir,
}

fn set() -> Set {
    let directory = tempfile::tempdir().unwrap();
    let vault = Arc::new(Memory::default());
    let store = Arc::new(Store::open(directory.path()).unwrap());
    let records = IsolatedRecords::new(Some(vault.clone()), Some(store.clone()));
    Set {
        vault,
        store,
        records,
        directory,
    }
}

fn session(profile: Option<&str>, project: &str, id: &str) -> SessionRef {
    SessionRef {
        profile: profile.map(str::to_owned),
        project: project.to_owned(),
        session: id.to_owned(),
    }
}

fn why(result: Result<Known, Unknown>) -> Option<MarksUnknown> {
    result.err().map(|unknown| unknown.0)
}

fn marks(records: &IsolatedRecords, profile: Option<&str>, project: &str, id: &str) -> bool {
    records.known().expect("known").marks(profile, project, id)
}

/// A session id that differs with every number.
fn id(number: usize) -> String {
    format!("00000000-0000-4000-8000-{number:012}")
}

// Fails if `IsolatedRecords::settle` no longer writes the fingerprint of a
// session that is owed, or if `Known::marks` asks with another message than
// the one the fingerprint was made over.
#[test]
fn a_session_that_is_marked_is_recognised_and_no_other() {
    let set = set();
    let record = set.records.began(7, Some("pane-7".to_owned()), None, 1_000).unwrap();
    set.records
        .owe(vec![(session(None, PROJECT, ID), record)])
        .unwrap();

    assert!(marks(&set.records, None, PROJECT, ID));
    assert!(!marks(&set.records, None, PROJECT, OTHER));
    assert!(!marks(&set.records, None, "-home-u-other", ID));
    // The same names on a host are another session.
    assert!(!marks(&set.records, Some(PROFILE), PROJECT, ID));
}

// Fails if `PaneEntry` gets a field for anything of the pane, if a mark
// holds more than a fingerprint and the id of an entry, or if a
// fingerprint is written into the entry of a pane (findings R3-M4, R3-H2).
#[test]
fn the_entry_names_the_pane_and_nothing_out_of_it_and_the_marks_are_in_the_vault_alone() {
    let set = set();
    let record = set
        .records
        .began(7, Some("pane-7".to_owned()), Some(PROFILE.to_owned()), 1_000)
        .unwrap();
    set.records
        .owe(vec![(session(Some(PROFILE), PROJECT, ID), record.clone())])
        .unwrap();

    // The entry: a file of the store, with exactly these fields.
    let file = set.directory.path().join(KIND).join(format!("{record}.json"));
    let written = std::fs::read_to_string(file).unwrap();
    let entry: serde_json::Value = serde_json::from_str(&written).unwrap();
    let mut fields: Vec<&str> = entry["value"].as_object().unwrap().keys().map(String::as_str).collect();
    fields.sort_unstable();
    assert_eq!(fields, ["held_in", "pane", "profile", "seal", "since_ms"]);
    assert_eq!(entry["value"]["pane"], 7);
    assert_eq!(entry["id"], record.as_str());
    for word in [PROJECT, ID, "home", "proj"] {
        assert!(!written.contains(word), "{word} in the entry");
    }
    // The marks: fingerprint and entry, no name of anything.
    let head = set.vault.text(HEAD_NAME).unwrap();
    assert_eq!(head, r#"{"version":1,"write":1,"chunks":1}"#);
    let chunk = set.vault.text(&chunk_name(0)).unwrap();
    for word in [PROJECT, ID, PROFILE, "home"] {
        assert!(!chunk.contains(word), "{word} in the marks");
    }
    let chunk: serde_json::Value = serde_json::from_str(&chunk).unwrap();
    let mark = &chunk["marks"][0];
    assert_eq!(mark["f"].as_str().unwrap().len(), 32);
    assert_eq!(mark["r"], record.as_str());
    assert!(!written.contains(mark["f"].as_str().unwrap()));
}

// Fails if `message` joins its parts without their lengths, or leaves the
// machine out.
#[test]
fn no_two_sessions_have_the_same_message() {
    let messages = [
        message(None, "ab", "c"),
        message(None, "a", "bc"),
        message(Some("a"), "b", "c"),
        message(Some("ab"), "", "c"),
        message(None, "", "abc"),
    ];
    for (at, one) in messages.iter().enumerate() {
        for other in &messages[at + 1..] {
            assert_ne!(one, other);
        }
    }
    // A profile cannot be called like this machine.
    assert_ne!(message(None, "p", "s"), message(Some(""), "p", "s"));
}

// Finding R3-H1. Fails if `IsolatedRecords::owe` replaces what is owed
// instead of merging it (`inner.owed = sessions...`), if `settle` strikes
// what it did not write, or if `known` says `Ok` while something is owed
// (drop the last check of `settle`).
#[test]
fn what_is_owed_while_the_vault_is_locked_is_all_written_once_it_opens() {
    let set = set();
    set.vault.set(1);
    let record = set.records.began(7, None, None, 1_000).unwrap();
    // The pane shows one session, then another (the agent began anew),
    // then it goes: each of them was told once.
    let first = set.records.owe(vec![(session(None, PROJECT, ID), record.clone())]);
    assert_eq!(first, Err(Unknown(MarksUnknown::VaultLocked)));
    let second = set.records.owe(vec![(session(None, PROJECT, OTHER), record.clone())]);
    assert_eq!(second, Err(Unknown(MarksUnknown::VaultLocked)));
    set.records.ended(&record, 7, None, 2_000, false);
    assert_eq!(why(set.records.known()), Some(MarksUnknown::VaultLocked));

    // A vault that opens and takes no write yet: still nothing is known.
    set.vault.set(0);
    set.vault.refuses_writes.store(true, Ordering::SeqCst);
    assert!(set.records.known().is_err());

    set.vault.refuses_writes.store(false, Ordering::SeqCst);
    assert!(marks(&set.records, None, PROJECT, ID));
    assert!(marks(&set.records, None, PROJECT, OTHER));
}

// Finding R3-H1. Fails if `IsolatedRecords::owe` drops a session beyond
// the bound without setting `overflowed`: the run would say "known" with a
// session unmarked.
#[test]
fn more_owed_than_a_run_holds_leaves_nothing_known() {
    let set = set();
    set.vault.set(1);
    let many: Vec<(SessionRef, String)> = (0..MAX_OWED + 1)
        .map(|number| (session(None, PROJECT, &id(number)), String::new()))
        .collect();
    assert!(set.records.owe(many).is_err());

    set.vault.set(0);
    // What fits is written; the run still does not say "known".
    assert_eq!(why(set.records.known()), Some(MarksUnknown::Owed));
}

// Finding R3-H1, beyond the run. Fails if `IsolatedRecords::ended` no
// longer keeps an entry that is not resolved in mind, if `open_of` leaves
// out what the store holds from an earlier run, or if `Known::owed_on`
// answers for another machine.
#[test]
fn an_entry_that_is_not_resolved_keeps_its_machine_from_clients_also_in_the_next_run() {
    let set = set();
    let record = set.records.began(7, None, Some(PROFILE.to_owned()), 1_000).unwrap();
    set.records.advance(&record, 5_000);
    // Watched by this run: its own steps cover it.
    assert!(!set.records.known().unwrap().owed_on(Some(PROFILE)));
    set.records.ended(&record, 7, Some(PROFILE.to_owned()), 2_000, false);
    let known = set.records.known().unwrap();
    assert!(known.owed_on(Some(PROFILE)));
    assert!(!known.owed_on(None));

    // The next run: another memory, the same store and vault.
    let next = IsolatedRecords::new(Some(set.vault.clone()), Some(set.store.clone()));
    let open = next.open_entries();
    assert_eq!(open.len(), 1);
    assert_eq!((open[0].pane, open[0].baseline_ms), (7, Some(5_000)));
    assert!(next.known().unwrap().owed_on(Some(PROFILE)));
    // Deleting the file afterwards changes nothing for this run.
    assert!(set.store.delete(KIND, &record).unwrap());
    assert!(next.known().unwrap().owed_on(Some(PROFILE)));

    // Resolved: its sessions are marked, and the machine is free again.
    assert!(next.resolve(&record, vec![session(Some(PROFILE), PROJECT, ID)]));
    let known = next.known().unwrap();
    assert!(!known.owed_on(Some(PROFILE)));
    assert!(known.marks(Some(PROFILE), PROJECT, ID));
}

// Fails if `IsolatedRecords::resolve` says "resolved" although the vault
// did not take the marks (drop the `return false`).
#[test]
fn an_entry_is_not_resolved_while_the_vault_takes_no_mark() {
    let set = set();
    let record = set.records.began(7, None, None, 1_000).unwrap();
    set.records.ended(&record, 7, None, 2_000, false);
    set.vault.set(1);

    assert!(!set.records.resolve(&record, vec![session(None, PROJECT, ID)]));

    set.vault.set(0);
    assert!(set.records.known().unwrap().owed_on(None));
    assert!(marks(&set.records, None, PROJECT, ID));
}

// Finding R3-M3. Fails if `marks::read` asks a vault that says why it
// cannot be asked (drop the look at `why_not`), or takes a head that is
// gone, after this run has seen one, for "none yet" (drop `seen.head`).
#[test]
fn a_vault_that_cannot_tell_a_deleted_head_from_none_knows_nothing() {
    let set = set();
    set.vault.set(2);
    assert_eq!(why(set.records.known()), Some(MarksUnknown::NotTakenOver));
    set.vault.set(3);
    assert_eq!(why(set.records.known()), Some(MarksUnknown::NoVault));
    set.vault.set(1);
    assert_eq!(why(set.records.known()), Some(MarksUnknown::VaultLocked));
    assert!(IsolatedRecords::new(None, None).known().is_err());

    set.vault.set(0);
    set.records
        .owe(vec![(session(None, PROJECT, ID), String::new())])
        .unwrap();
    // Head and pieces are deleted: for this run that is damage.
    set.vault.take(HEAD_NAME);
    set.vault.take(&chunk_name(0));
    assert_eq!(why(set.records.known()), Some(MarksUnknown::Damaged));
}

// Fails if `marks::read` makes anything of a key, a head or a piece that is
// gone or does not read, or writes over it.
#[test]
fn a_key_a_head_or_a_piece_that_is_gone_or_broken_is_not_taken_for_none() {
    for broken in 0..5 {
        let set = set();
        set.records
            .owe(vec![(session(None, PROJECT, ID), String::new())])
            .unwrap();
        match broken {
            0 => drop(set.vault.take(KEY_NAME)),
            1 => drop(set.vault.take(&chunk_name(0))),
            2 => set.vault.plant(&chunk_name(0), b"{".to_vec()),
            3 => set.vault.plant(HEAD_NAME, br#"{"version":2,"write":9,"chunks":1}"#.to_vec()),
            _ => set.vault.plant(KEY_NAME, vec![7; 16]),
        }
        // Another run, which has seen nothing yet.
        let next = IsolatedRecords::new(Some(set.vault.clone()), Some(set.store.clone()));
        assert_eq!(why(next.known()), Some(MarksUnknown::Damaged), "{broken}");
        let owing = next.owe(vec![(session(None, PROJECT, OTHER), String::new())]);
        assert_eq!(owing, Err(Unknown(MarksUnknown::Damaged)), "{broken}");
    }
}

// Finding R3-L7. Fails if `marks::read` takes a head whose number of
// writes is lower than one this run has seen (drop the comparison with
// `seen.write`): an older copy of the marks put back would be believed.
#[test]
fn an_older_head_put_back_is_not_believed() {
    let set = set();
    set.records
        .owe(vec![(session(None, PROJECT, ID), String::new())])
        .unwrap();
    let (old_head, old_chunk) = (set.vault.take(HEAD_NAME).unwrap(), set.vault.take(&chunk_name(0)).unwrap());
    set.vault.plant(HEAD_NAME, old_head.clone());
    set.vault.plant(&chunk_name(0), old_chunk.clone());
    set.records
        .owe(vec![(session(None, PROJECT, OTHER), String::new())])
        .unwrap();
    assert!(marks(&set.records, None, PROJECT, OTHER));

    set.vault.plant(HEAD_NAME, old_head);
    set.vault.plant(&chunk_name(0), old_chunk);

    assert_eq!(why(set.records.known()), Some(MarksUnknown::Damaged));
}

// Finding R3-H2. Fails if `marks::add` puts more marks into one piece than
// `CHUNK_MARKS` (the piece would outgrow a secret: the vault of the test
// refuses it as the real one does), takes more than `MAX_MARKS`, or pushes
// an old mark out to make room.
#[test]
fn the_marks_fill_pieces_up_to_their_bound_and_then_say_full() {
    let set = set();
    // In two halves: one call takes no more than a run may owe at once.
    for half in [0..MAX_MARKS / 2, MAX_MARKS / 2..MAX_MARKS] {
        let owed: Vec<(SessionRef, String)> = half
            .map(|number| (session(None, PROJECT, &id(number)), PROFILE.to_owned()))
            .collect();
        assert!(owed.len() <= MAX_OWED);
        set.records.owe(owed).unwrap();
    }

    let head = set.vault.text(HEAD_NAME).unwrap();
    assert!(head.contains(&format!("\"chunks\":{MAX_CHUNKS}")), "{head}");
    for number in 0..MAX_CHUNKS {
        let chunk = set.vault.text(&chunk_name(number)).unwrap();
        assert!(chunk.len() <= crate::secrets::MAX_SECRET, "{}", chunk.len());
        let chunk: serde_json::Value = serde_json::from_str(&chunk).unwrap();
        assert_eq!(chunk["marks"].as_array().unwrap().len(), CHUNK_MARKS);
    }
    assert!(set.vault.text(&chunk_name(MAX_CHUNKS)).is_none());
    assert!(marks(&set.records, None, PROJECT, &id(0)));
    assert!(marks(&set.records, None, PROJECT, &id(MAX_MARKS - 1)));

    // One more: nothing is written, nothing goes, and the state has a name.
    let one_more = set.records.owe(vec![(session(None, PROJECT, ID), String::new())]);
    assert_eq!(one_more, Err(Unknown(MarksUnknown::Full)));
    assert_eq!(why(set.records.known()), Some(MarksUnknown::Full));

    // The user lifts one: there is room, and what was owed is written.
    assert_eq!(set.records.lift(None, PROJECT, &id(5), 9_000), Ok(true));
    assert!(marks(&set.records, None, PROJECT, ID));
    assert!(!marks(&set.records, None, PROJECT, &id(5)));
    assert!(marks(&set.records, None, PROJECT, &id(0)));
}

// Fails if `is_chunk_name` takes a name that is no piece, or leaves one
// out: `crate::secrets::is_own` rests on it, and a piece that is no own
// secret would read as "never there" once it is deleted.
#[test]
fn every_piece_of_the_marks_is_one_of_mimirs_own_secrets_and_nothing_else_is() {
    for number in [0, 1, 9, 10, MAX_CHUNKS - 1] {
        let name = chunk_name(number);
        assert!(is_chunk_name(&name), "{name}");
        assert!(crate::secrets::is_own(&SecretId::new(&name).unwrap()), "{name}");
    }
    for name in [HEAD_NAME, KEY_NAME] {
        assert!(!is_chunk_name(name));
        assert!(crate::secrets::is_own(&SecretId::new(name).unwrap()), "{name}");
    }
    let beyond = chunk_name(MAX_CHUNKS);
    for name in [
        beyond.as_str(),
        "sessions/isolated-marks/0",
        "sessions/isolated-marks/000",
        "sessions/isolated-marks/a1",
        "sessions/isolated-marks/00/x",
        "sessions/isolated-marksx/00",
        "sessions/isolated-panes",
        "ssh/0123456789abcdef0123456789abcdef/password",
    ] {
        assert!(!is_chunk_name(name), "{name}");
        assert!(!crate::secrets::is_own(&SecretId::new(name).unwrap()), "{name}");
    }
}

// Fails if `IsolatedRecords::lift` takes more than the one fingerprint
// away, or no longer notes in the entry of the pane when a mark was lifted.
#[test]
fn only_the_mark_that_is_lifted_goes_and_the_entry_of_its_pane_says_when() {
    let set = set();
    let record = set.records.began(7, None, None, 1_000).unwrap();
    set.records
        .owe(vec![
            (session(None, PROJECT, ID), record.clone()),
            (session(None, PROJECT, OTHER), record.clone()),
        ])
        .unwrap();
    assert_eq!(set.records.has_mark(None, PROJECT, ID), Ok(true));

    assert_eq!(set.records.lift(None, PROJECT, ID, 9_000), Ok(true));

    assert!(!marks(&set.records, None, PROJECT, ID));
    assert!(marks(&set.records, None, PROJECT, OTHER));
    assert_eq!(set.records.has_mark(None, PROJECT, ID), Ok(false));
    let (shown, more) = set.records.shown();
    assert!(!more);
    assert_eq!(shown.len(), 1);
    assert_eq!((shown[0].id.as_str(), shown[0].lifted_ms), (record.as_str(), Some(9_000)));
    // A session without a mark: nothing is lifted, and it says so.
    assert_eq!(set.records.lift(None, PROJECT, ID, 9_500), Ok(false));
    set.vault.set(1);
    assert!(set.records.lift(None, PROJECT, OTHER, 9_600).is_err());
}

// Finding R3-M4. Fails if `IsolatedRecords::began` writes no entry while
// the vault is locked or not there, if `shown` needs the vault, or if an
// entry whose content was changed by hand is said to carry its seal.
#[test]
fn the_entries_are_written_and_read_without_the_vault_and_sealed_once_it_is_open() {
    let set = set();
    set.vault.set(1);
    let record = set.records.began(7, Some("pane-7".to_owned()), None, 1_000).unwrap();
    let (shown, _) = set.records.shown();
    assert_eq!(shown.len(), 1);
    assert_eq!((shown[0].pane.0, shown[0].since_ms, shown[0].until_ms), (7, 1_000, None));
    assert_eq!(shown[0].held_in.as_deref(), Some("pane-7"));
    assert!(!shown[0].sealed);

    // No vault at all: the entry is written all the same.
    let without = IsolatedRecords::new(None, Some(set.store.clone()));
    assert!(without.began(8, None, None, 1_500).is_some());
    assert_eq!(without.shown().0.len(), 2);

    // The vault opens; the next write of the entry seals it.
    set.vault.set(0);
    set.records.ended(&record, 7, None, 2_000, true);
    let (shown, _) = set.records.shown();
    let ended = shown.iter().find(|shown| shown.id == record).unwrap();
    assert_eq!(ended.until_ms, Some(2_000));
    assert!(ended.sealed);

    // Changed by hand: shown as it stands, and its seal does not hold.
    let mut entry = pane_records::get(&set.store, &record).unwrap();
    entry.since_ms = 1;
    set.store.put(KIND, &record, &entry).unwrap();
    let (shown, _) = set.records.shown();
    let changed = shown.iter().find(|shown| shown.id == record).unwrap();
    assert_eq!(changed.since_ms, 1);
    assert!(!changed.sealed);
}

// Fails if `pane_records::prune` deletes an entry that is not resolved or
// has not ended, or deletes none beyond the bound.
#[test]
fn old_entries_go_beyond_the_bound_and_one_that_is_not_resolved_never() {
    let set = set();
    let entry = |since_ms: u64, until_ms: Option<u64>, resolved: bool| PaneEntry {
        pane: since_ms,
        held_in: None,
        profile: None,
        since_ms,
        until_ms,
        lifted_ms: None,
        baseline_ms: None,
        resolved,
        seal: None,
    };
    let open = Store::new_id().unwrap();
    let running = Store::new_id().unwrap();
    assert!(pane_records::put(&set.store, &open, entry(1, Some(2), false), None));
    assert!(pane_records::put(&set.store, &running, entry(2, None, false), None));
    for number in 0..pane_records::MAX_PANE_RECORDS as u64 {
        let id = Store::new_id().unwrap();
        assert!(pane_records::put(&set.store, &id, entry(10 + number, Some(11 + number), true), None));
    }

    pane_records::prune(&set.store);

    // The two oldest that are done went; the two that are not stay.
    assert!(pane_records::get(&set.store, &open).is_some());
    assert!(pane_records::get(&set.store, &running).is_some());
    let (shown, more) = set.records.shown();
    assert!(more);
    assert_eq!(shown.len(), pane_records::MAX_SHOWN);
    let left = pane_records::open(&set.store).len();
    assert_eq!(left, 2);
    let listing = set.store.list::<PaneEntry>(KIND).unwrap();
    let live = listing.entries.iter().filter(|entry| entry.deleted.is_none()).count();
    assert_eq!(live, pane_records::MAX_PANE_RECORDS);
    let oldest_live = listing
        .entries
        .iter()
        .filter_map(|entry| entry.value.as_ref())
        .filter(|value| value.resolved)
        .map(|value| value.since_ms)
        .min();
    assert_eq!(oldest_live, Some(12));
}
