//! What waits for the core's own log is bounded, and nothing of it is dropped
//! without being counted.

use super::*;
use crate::vault_lock::vault_entry;

/// Fails if lines wait without a bound, or if one that does not fit is not
/// counted.
#[test]
fn what_waits_is_bounded_and_the_rest_is_counted() {
    let log = SecurityLog::default();
    for _ in 0..MOST_WAITING + 3 {
        log.after(vault_entry("vault_master_wrong"));
    }
    let state = log.state();
    assert_eq!((state.waiting, state.lost), (MOST_WAITING as u64, 3));
    assert_eq!(*log.watch_unwritten().borrow(), MOST_WAITING as u64 + 3);
}

/// What the log says: when, which word, and the number beside it.
fn said(log: &SecurityLog) -> Vec<(u64, String, Option<u64>)> {
    let read = log.log().unwrap().recent(20).unwrap();
    assert_eq!(read.damaged, 0);
    read.entries
        .into_iter()
        .map(|entry| (entry.time, entry.tool, entry.count))
        .collect()
}

/// An entry of this time, so that its place in the log is known.
fn at(time: u64, word: &'static str) -> AuditEntry {
    AuditEntry {
        time,
        ..vault_entry(word)
    }
}

/// Finding M1 of the review of `9e941716`. Fails if a line whose form the log
/// does not take keeps those behind it waiting (`write_waiting` that stops at
/// any refusal), goes without a word, or is counted a second time.
#[test]
fn a_line_with_a_form_the_log_does_not_take_holds_up_none_behind_it() {
    let place = tempfile::tempdir().unwrap();
    let audit = place.path().join("audit");
    let log = SecurityLog::open(&audit);
    log.after(at(1, "vault_set_up"));
    log.after(at(2, "a_word_of_no_list"));
    log.after(AuditEntry {
        profile: Some("no id".to_owned()),
        ..at(3, "vault_secret_stored")
    });
    log.after(at(4, "vault_locked_asked"));
    let lost = |time| (time, crate::audit::CORE_LINES_LOST.to_owned(), Some(1));
    let whole: [(u64, String, Option<u64>); 4] = [
        (1, "vault_set_up".to_owned(), None),
        lost(2),
        lost(3),
        (4, "vault_locked_asked".to_owned(), None),
    ];
    assert_eq!(said(&log), whole);
    let state = log.state();
    assert_eq!((state.waiting, state.lost), (0, 0));
    assert!(!audit.join(UNWRITTEN_FILE).exists());
    // The next run has nothing to add.
    drop(log);
    assert_eq!(said(&SecurityLog::open(&audit)), whole);
}

/// The same with a disk that takes nothing for a while. Fails if a line the
/// log does not take is dropped although nothing says so yet, or if the order
/// is another one afterwards.
#[test]
fn a_log_that_cannot_be_written_keeps_every_line_in_its_order() {
    let place = tempfile::tempdir().unwrap();
    let audit = place.path().join("audit");
    let log = SecurityLog::open(&audit);
    // No file can be opened under a name a directory has.
    let in_the_way = audit.join(LOG_DIRECTORY).join(crate::audit::CURRENT_FILE);
    std::fs::create_dir(&in_the_way).unwrap();
    log.after(at(1, "a_word_of_no_list"));
    log.after(at(2, "vault_set_up"));
    let state = log.state();
    assert_eq!((state.waiting, state.lost), (2, 0));
    let noted = std::fs::read_to_string(audit.join(UNWRITTEN_FILE)).unwrap();
    assert_eq!(noted, "2\n");
    std::fs::remove_dir(&in_the_way).unwrap();
    log.catch_up();
    let lost = crate::audit::CORE_LINES_LOST.to_owned();
    let whole: [(u64, String, Option<u64>); 2] =
        [(1, lost, Some(1)), (2, "vault_set_up".to_owned(), None)];
    assert_eq!(said(&log), whole);
    assert_eq!(log.state().waiting, 0);
    assert!(!audit.join(UNWRITTEN_FILE).exists());
}

/// Every word the core hands to its log once something has happened. Fails if
/// one of them has no form the log takes: it would only ever be counted.
#[test]
fn the_log_takes_every_line_the_core_has_for_it() {
    use crate::secrets::GivenUp;
    use crate::vault_changes::VaultChange;

    let words = VaultChange::ALL
        .into_iter()
        .map(VaultChange::word)
        .chain(crate::vault_ways_log::WORDS)
        .chain(GivenUp::ALL.map(GivenUp::word));
    for word in words {
        assert!(AuditLog::takes(&vault_entry(word)), "{word}");
    }
    let of_a_secret = AuditEntry {
        profile: Some("0123456789abcdef0123456789abcdef".to_owned()),
        ..vault_entry(VaultChange::SecretStored.word())
    };
    assert!(AuditLog::takes(&of_a_secret));
}

/// Fails if a note that is no number, or a link, is taken for one.
#[test]
fn a_note_that_is_none_says_nothing() {
    let place = tempfile::tempdir().unwrap();
    let note = place.path().join(UNWRITTEN_FILE);
    std::fs::write(&note, "many\n").unwrap();
    assert_eq!(left_by_the_run_before(&note), 0);
    std::fs::write(&note, "7\n").unwrap();
    assert_eq!(left_by_the_run_before(&note), 7);
    let link = place.path().join("link");
    std::os::unix::fs::symlink(&note, &link).unwrap();
    assert_eq!(left_by_the_run_before(&link), 0);
}

/// A run with both logs, as the program has them: what is done at the vault
/// goes into the core's own, which the events of the hooks cannot push off.
/// Fails if it goes into that of the hooks (`SecurityLog::or_beside`).
#[test]
fn the_log_of_the_hooks_never_takes_the_place_of_the_cores_own() {
    let place = tempfile::tempdir().unwrap();
    let hooks = Arc::new(AuditLog::open(&place.path().join("hooks")).unwrap());
    let own = SecurityLog::open(&place.path().join("audit"));
    let used = own.or_beside(Some(Arc::clone(&hooks))).log().unwrap();
    assert!(Arc::ptr_eq(&used, &own.log().unwrap()));
    // Without one of its own the lines are not lost.
    let beside = SecurityLog::default().or_beside(Some(Arc::clone(&hooks)));
    assert!(Arc::ptr_eq(&beside.log().unwrap(), &hooks));
}
