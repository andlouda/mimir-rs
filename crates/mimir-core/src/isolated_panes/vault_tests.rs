//! The marks against the real vault on the disk of the test, with its
//! real limit for one secret and its real formats. Above each test stands
//! the line of the program to revert to see it fail.

use std::sync::Arc;

use mimir_proto::MarksUnknown;

use super::marks::{CHUNK_MARKS, MAX_CHUNKS, MAX_MARKS};
use super::{IsolatedRecords, RecordsVault, SessionRef, Unknown, MAX_OWED};
use crate::secrets::{Secret, Vault, MAX_SECRET};

const MASTER: &str = "not-a-real-master-password";
const PROJECT: &str = "-home-u-proj";

fn master() -> Secret {
    Secret::new(MASTER.as_bytes().to_vec())
}

fn session(number: usize) -> SessionRef {
    SessionRef {
        profile: None,
        project: PROJECT.to_owned(),
        session: format!("00000000-0000-4000-8000-{number:012}"),
    }
}

// Finding R3-H2. Fails if a piece of the marks can outgrow what the vault
// takes for one secret (raise `CHUNK_MARKS` until a full piece is larger
// than `MAX_SECRET`: the vault refuses it, and the marks are never
// written), or if the bound of all marks is not held.
#[test]
fn the_real_vault_takes_the_marks_up_to_their_bound_and_no_piece_outgrows_a_secret() {
    let place = tempfile::tempdir().unwrap();
    let vault = Arc::new(Vault::open(&place.path().join("vault")));
    vault.set_up(&master()).unwrap();
    assert_eq!(vault.why_not(), None);
    let records = IsolatedRecords::new(Some(vault.clone() as Arc<dyn RecordsVault>), None);
    // The entry of a pane is 32 characters, as the store makes ids.
    let record = "0123456789abcdef0123456789abcdef";

    for half in [0..MAX_MARKS / 2, MAX_MARKS / 2..MAX_MARKS] {
        let owed: Vec<(SessionRef, String)> =
            half.map(|number| (session(number), record.to_owned())).collect();
        assert!(owed.len() <= MAX_OWED);
        assert_eq!(records.owe(owed), Ok(()));
    }

    // A full piece as it is written is below the limit, with room.
    let full = serde_json::json!({
        "version": 1,
        "marks": vec![serde_json::json!({"f": record, "r": record}); CHUNK_MARKS],
    });
    assert!(full.to_string().len() < MAX_SECRET - 8 * 1024, "{}", full.to_string().len());
    let known = records.known().ok().expect("known");
    assert!(known.marks(None, PROJECT, &session(0).session));
    assert!(known.marks(None, PROJECT, &session(MAX_MARKS - 1).session));
    assert_eq!(MAX_MARKS, MAX_CHUNKS * CHUNK_MARKS);

    // Beyond the bound: a state of its own, and nothing that was marked
    // goes.
    let one_more = records.owe(vec![(session(MAX_MARKS), String::new())]);
    assert_eq!(one_more, Err(Unknown(MarksUnknown::Full)));
    // Another run reads the same marks from the disk.
    let next = IsolatedRecords::new(Some(vault as Arc<dyn RecordsVault>), None);
    let known = next.known().ok().expect("known by the next run");
    assert!(known.marks(None, PROJECT, &session(7).session));
    assert!(!known.marks(None, PROJECT, &session(MAX_MARKS).session));
}

// Finding R3-M3. Fails if `RecordsVault::why_not` of the real vault lets a
// vault of an older format be asked (answer `None` for `Layout::Old`):
// there a head of the marks that was deleted reads as "none yet".
#[test]
fn a_vault_of_an_older_format_is_not_asked_for_the_marks() {
    let place = tempfile::tempdir().unwrap();
    let vault = Arc::new(Vault::open(&place.path().join("vault")));
    assert_eq!(vault.why_not(), Some(MarksUnknown::NoVault));
    vault.set_up_second_format(&master()).unwrap();
    assert_eq!(vault.why_not(), Some(MarksUnknown::NotTakenOver));
    let records = IsolatedRecords::new(Some(vault.clone() as Arc<dyn RecordsVault>), None);

    let unknown = records.known().err().map(|unknown| unknown.0);
    assert_eq!(unknown, Some(MarksUnknown::NotTakenOver));
    let owing = records.owe(vec![(session(1), String::new())]);
    assert_eq!(owing, Err(Unknown(MarksUnknown::NotTakenOver)));

    vault.lock();
    assert_eq!(vault.why_not(), Some(MarksUnknown::VaultLocked));
}

// Fails if a head of the marks that is deleted from a vault of the current
// format is read as "none yet" by a run that never saw it (take
// `HEAD_NAME` out of `crate::secrets::OWN_SECRETS`, or the pieces out of
// `is_own`): whoever deletes the file would give clients the sessions back.
#[test]
fn a_head_or_a_piece_deleted_from_the_vault_is_damage_for_every_run() {
    for gone in ["sessions.isolated-marks.json", "sessions.isolated-marks.00.json"] {
        let place = tempfile::tempdir().unwrap();
        let vault = Arc::new(Vault::open(&place.path().join("vault")));
        vault.set_up(&master()).unwrap();
        let records = IsolatedRecords::new(Some(vault.clone() as Arc<dyn RecordsVault>), None);
        assert_eq!(records.owe(vec![(session(1), String::new())]), Ok(()));

        let mut deleted = 0;
        let mut left = vec![place.path().to_owned()];
        while let Some(directory) = left.pop() {
            for entry in std::fs::read_dir(&directory).unwrap().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    left.push(path);
                } else if entry.file_name().to_string_lossy() == gone {
                    std::fs::remove_file(&path).unwrap();
                    deleted += 1;
                }
            }
        }
        assert_eq!(deleted, 1, "{gone} is one file of the vault");

        let next = IsolatedRecords::new(Some(vault as Arc<dyn RecordsVault>), None);
        let unknown = next.known().err().map(|unknown| unknown.0);
        assert_eq!(unknown, Some(MarksUnknown::Damaged), "{gone}");
    }
}
