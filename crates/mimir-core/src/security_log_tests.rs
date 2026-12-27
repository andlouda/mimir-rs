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
