//! The record of the panes that ran isolated, against a vault that is only
//! in memory and can be locked, emptied and broken. Above each test stands
//! the line of `isolated_panes.rs` to revert to see it fail.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};

use super::*;

const PROJECT: &str = "-home-u-proj";
const ID: &str = "0b7d1c9e-5a3f-4c21-9d8e-7f6a5b4c3d2e";
const OTHER: &str = "11111111-2222-4333-8444-555555555555";
const PROFILE: &str = "0123456789abcdef0123456789abcdef";

#[derive(Default)]
struct Memory {
    locked: AtomicBool,
    refuses_writes: AtomicBool,
    kept: Mutex<HashMap<String, Vec<u8>>>,
}

impl Memory {
    fn text(&self, name: &str) -> Option<String> {
        let kept = self.kept.lock().unwrap();
        kept.get(name).map(|bytes| String::from_utf8_lossy(bytes).into_owned())
    }
}

impl RecordsVault for Memory {
    fn is_open(&self) -> bool {
        !self.locked.load(Ordering::SeqCst)
    }

    fn get(&self, id: &SecretId) -> Result<Option<Secret>, SecretError> {
        if !self.is_open() {
            return Err(SecretError::Locked);
        }
        let kept = self.kept.lock().unwrap();
        Ok(kept.get(id.as_str()).map(|bytes| Secret::new(bytes.clone())))
    }

    fn put(&self, id: &SecretId, secret: &Secret) -> Result<(), SecretError> {
        if !self.is_open() || self.refuses_writes.load(Ordering::SeqCst) {
            return Err(SecretError::Locked);
        }
        let mut kept = self.kept.lock().unwrap();
        kept.insert(id.as_str().to_owned(), secret.expose().to_vec());
        Ok(())
    }
}

fn records() -> (Arc<Memory>, IsolatedRecords) {
    let vault = Arc::new(Memory::default());
    let records = IsolatedRecords::new(Some(vault.clone()), "device-1".to_owned());
    (vault, records)
}

fn pane(pane: u64, profile: Option<&str>, session: Option<&str>) -> IsolatedNow {
    IsolatedNow {
        pane,
        held_in: Some(format!("pane-{pane}")),
        profile: profile.map(str::to_owned),
        since_ms: 1_000 + pane,
        session: session.map(|id| (PROJECT.to_owned(), id.to_owned())),
    }
}

fn marks(records: &IsolatedRecords, profile: Option<&str>, project: &str, id: &str) -> bool {
    records.known().expect("known").marks(profile, project, id)
}

// Fails if `IsolatedRecords::write` no longer puts the fingerprint of the
// session of an isolated pane into its record, or if `Known::marks` asks
// with another message than the one the fingerprint was made over.
#[test]
fn the_session_of_an_isolated_pane_is_recognised_and_no_other() {
    let (_, records) = records();
    records.note(vec![pane(7, None, Some(ID))]);

    assert!(marks(&records, None, PROJECT, ID));
    assert!(!marks(&records, None, PROJECT, OTHER));
    assert!(!marks(&records, None, "-home-u-other", ID));
    // The same names on another machine are another session.
    assert!(!marks(&records, Some(PROFILE), PROJECT, ID));
}

// Fails if `PaneRecord` gets a field for the project, the id or anything
// else out of a pane, or if `write` keeps the session beside its
// fingerprint: the record says which pane ran isolated and nothing of it.
#[test]
fn the_record_names_the_pane_and_holds_nothing_out_of_it() {
    let (vault, records) = records();
    records.note(vec![pane(7, Some(PROFILE), Some(ID))]);

    let kept = records.records().unwrap();
    assert_eq!(kept.len(), 1);
    let record = &kept[0];
    assert_eq!((record.pane, record.held_in.as_deref()), (7, Some("pane-7")));
    assert_eq!(record.profile.as_deref(), Some(PROFILE));
    assert_eq!((record.since_ms, record.until_ms), (1_007, None));
    assert_eq!(record.device, "device-1");
    assert_eq!(record.id.len(), 32);
    assert_eq!(record.fingerprints.len(), 1);
    assert_eq!(record.fingerprints[0].len(), 64);
    // As it lies in the vault: neither name is in it, in any form a search
    // would find.
    let text = vault.text(RECORDS_NAME).unwrap();
    assert!(!text.contains(ID) && !text.contains(PROJECT), "{text}");
    assert!(!text.contains("proj") && !text.contains("0b7d1c9e"), "{text}");
    // Exactly the fields the specification names.
    let fields: BTreeSet<String> = serde_json::to_value(record)
        .unwrap()
        .as_object()
        .unwrap()
        .keys()
        .cloned()
        .collect();
    let named = [
        "changed_ms",
        "device",
        "fingerprints",
        "held_in",
        "id",
        "pane",
        "profile",
        "since_ms",
    ];
    assert_eq!(fields, named.into_iter().map(str::to_owned).collect());
}

// Fails if `message` in `isolated_panes.rs` joins its parts without their
// lengths, or marks this machine and a profile alike.
#[test]
fn no_two_sessions_have_the_same_message() {
    let all = [
        message(None, "ab", "c"),
        message(None, "a", "bc"),
        message(None, "", "abc"),
        message(Some("ab"), "c", ""),
        message(Some(""), "ab", "c"),
        message(Some("a"), "b", "c"),
        message(Some("\u{0}"), "ab", "c"),
    ];
    let distinct: BTreeSet<&Vec<u8>> = all.iter().collect();
    assert_eq!(distinct.len(), all.len());
    // And a fingerprint depends on the key.
    assert_ne!(
        fingerprint(&[1; 32], None, PROJECT, ID),
        fingerprint(&[2; 32], None, PROJECT, ID)
    );
}

// Fails if `known` answers although something of this run is not written
// (drop `if pending.owed`), or if `read` takes a locked vault for an empty
// one: with the vault locked nothing is known, and what was seen then is
// written when it opens.
#[test]
fn with_the_vault_locked_nothing_is_known_and_what_was_seen_is_written_later() {
    let (vault, records) = records();
    vault.locked.store(true, Ordering::SeqCst);
    records.note(vec![pane(7, None, Some(ID))]);
    assert!(records.known().is_err());
    assert!(vault.kept.lock().unwrap().is_empty());

    vault.locked.store(false, Ordering::SeqCst);
    // The next look writes it first.
    assert!(marks(&records, None, PROJECT, ID));

    // A vault that takes no write: the session stays owed, nothing is known.
    vault.refuses_writes.store(true, Ordering::SeqCst);
    records.note(vec![pane(7, None, Some(ID)), pane(8, None, Some(OTHER))]);
    assert!(records.known().is_err());
    vault.refuses_writes.store(false, Ordering::SeqCst);
    assert!(marks(&records, None, PROJECT, OTHER));
}

// Fails if `read` makes a new key where records stand without theirs, or
// reads records that are damaged or of another version as none: a key or
// a record that is gone or broken never unhides.
#[test]
fn a_key_or_a_record_that_is_gone_or_broken_is_not_taken_for_none() {
    let (vault, records) = records();
    records.note(vec![pane(7, None, Some(ID))]);
    let good = vault.kept.lock().unwrap().clone();
    let set = |name: &str, bytes: Option<&[u8]>| {
        let mut kept = vault.kept.lock().unwrap();
        *kept = good.clone();
        match bytes {
            Some(bytes) => kept.insert(name.to_owned(), bytes.to_vec()),
            None => kept.remove(name),
        };
    };

    set(KEY_NAME, None);
    assert!(records.known().is_err());
    set(KEY_NAME, Some(b"short"));
    assert!(records.known().is_err());
    set(RECORDS_NAME, Some(b"{not json"));
    assert!(records.known().is_err());
    set(RECORDS_NAME, Some(br#"{"version":2,"panes":[]}"#));
    assert!(records.known().is_err());
    set(RECORDS_NAME, Some(br#"{"version":1,"panes":[],"sessions":["x"]}"#));
    assert!(records.known().is_err());
    // Another key in the place of the right one recognises nothing, and
    // nothing is written over the record: the right key recognises again.
    set(KEY_NAME, Some(&[9; 32]));
    assert!(!marks(&records, None, PROJECT, ID));
    set(KEY_NAME, good.get(KEY_NAME).map(Vec::as_slice));
    assert!(marks(&records, None, PROJECT, ID));
    // Without a vault at all nothing is ever known.
    let none = IsolatedRecords::new(None, String::new());
    none.note(vec![pane(7, None, Some(ID))]);
    assert!(none.known().is_err());
}

// Fails if `lift` leaves the fingerprint in a record, forgets to note when
// and by whom, or notes which session it was.
#[test]
fn only_the_mark_that_is_lifted_goes_and_the_record_says_when() {
    let (vault, records) = records();
    records.note(vec![pane(7, None, Some(ID))]);
    records.note(vec![pane(7, None, Some(OTHER))]);
    assert!(marks(&records, None, PROJECT, ID) && marks(&records, None, PROJECT, OTHER));

    assert_eq!(records.lift(None, PROJECT, ID, 5_000), Ok(true));

    assert!(!marks(&records, None, PROJECT, ID));
    assert!(marks(&records, None, PROJECT, OTHER));
    let record = &records.records().unwrap()[0];
    let lifted = Lifted {
        at_ms: 5_000,
        by: "user".to_owned(),
    };
    assert_eq!(record.lifted, [lifted]);
    assert_eq!(record.changed_ms, 5_000);
    assert!(!vault.text(RECORDS_NAME).unwrap().contains(ID));
    // A session that has no mark is done already; with the vault locked
    // nothing is lifted.
    assert_eq!(records.lift(None, PROJECT, ID, 6_000), Ok(false));
    vault.locked.store(true, Ordering::SeqCst);
    assert_eq!(records.lift(None, PROJECT, OTHER, 7_000), Err(Unknown));
    vault.locked.store(false, Ordering::SeqCst);
    assert!(marks(&records, None, PROJECT, OTHER));
    // A pane that shows the lifted session once more marks it once more.
    records.note(vec![pane(7, None, Some(ID))]);
    assert!(marks(&records, None, PROJECT, ID));
}

// Fails if `ended` no longer notes when an isolation ended, or if `write`
// takes the fingerprints of a record away with its end: the mark does not
// go with the pane.
#[test]
fn the_end_of_an_isolation_is_noted_and_its_sessions_stay_marked() {
    let (_, records) = records();
    records.note(vec![pane(7, None, Some(ID))]);
    records.ended(7, 1_007, 9_000);

    let record = &records.records().unwrap()[0];
    assert_eq!(record.until_ms, Some(9_000));
    assert!(marks(&records, None, PROJECT, ID));
}

// Fails if `Kept::bound` drops the fingerprints of the records it lets go
// (take the `extend` away): beyond the bound a session would be unhidden.
#[test]
fn records_beyond_the_bound_go_and_their_fingerprints_stay() {
    let mut kept = Kept {
        version: VERSION,
        ..Kept::default()
    };
    for number in 0..MAX_RECORDS as u64 + 3 {
        kept.panes.push(PaneRecord {
            id: format!("{number:032x}"),
            pane: number,
            held_in: None,
            profile: None,
            since_ms: number,
            until_ms: (number != 1).then_some(number + 1),
            changed_ms: number,
            device: String::new(),
            fingerprints: vec![format!("print-{number}")],
            lifted: Vec::new(),
        });
    }

    kept.bound();

    assert_eq!(kept.panes.len(), MAX_RECORDS);
    assert_eq!(kept.count(), MAX_RECORDS + 3);
    // The oldest that have ended went; the one that still stands stays.
    assert_eq!(kept.older, ["print-0", "print-2", "print-3"]);
    assert!(kept.panes.iter().any(|pane| pane.pane == 1));
}
