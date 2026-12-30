//! What the log says of a change Mimir makes for the user: one entry where it
//! was made, two where it failed, and nothing dropped without being counted.

use std::path::Path;

use super::*;
use crate::audit::{ReadEntry, ReadOutcome, CURRENT_FILE};
use crate::security_log::{SecurityLog, UNWRITTEN_FILE};

/// The id of a profile, or of a key.
const ID: &str = "0123456789abcdef0123456789abcdef";

/// The intent with what has to stand beside its word.
fn intent(change: UsersChange) -> Intent {
    use UsersChange::{
        HooksHostCleared, HooksHostLeft, HooksHostRecommendedOff, HooksHostRecommendedOn,
        LoginSecretGiven, SshKeyDeleted,
    };
    let intent = Intent::new(change);
    match change {
        SshKeyDeleted => intent.of_key(ID),
        LoginSecretGiven => intent.of_pane(Some(3)).of_profile(Some(ID.to_owned())),
        HooksHostRecommendedOn | HooksHostRecommendedOff | HooksHostCleared | HooksHostLeft => {
            intent.of_profile(Some(ID.to_owned()))
        }
        _ => intent,
    }
}

fn entries(log: &AuditLog) -> Vec<ReadEntry> {
    let read = log.recent(100).unwrap();
    assert_eq!(read.damaged, 0);
    read.entries
}

fn failed() -> ReadOutcome {
    ReadOutcome::Refused("busy".to_owned())
}

/// Walks every word. Fails if a change that fails leaves its first entry alone
/// (`begun.failed()` in `carry_out`), if one that was made gets a second
/// (`begun.succeeded()`), or if the second is about something else.
#[test]
fn every_change_that_fails_has_a_second_entry_and_no_other_has() {
    let mut words = std::collections::BTreeSet::new();
    for change in UsersChange::ALL.iter().copied() {
        assert!(words.insert(change.word()), "{change:?} stands twice");
        assert_eq!(UsersChange::of_word(change.word()), Some(change));

        let place = tempfile::tempdir().unwrap();
        let log = AuditLog::open(place.path()).unwrap();
        let made: Result<Result<u8, ()>, _> = intent(change).carry_out(&log, || Ok(7));
        assert_eq!(made.expect("the log takes it"), Ok(7));
        let after_one = entries(&log);
        assert_eq!(after_one.len(), 1, "{change:?}");
        assert_eq!(after_one[0].tool, change.word());
        assert_eq!(after_one[0].outcome, ReadOutcome::Done);

        // The entry stands before anything is changed.
        let not_made: Result<Result<(), &str>, _> = intent(change).carry_out(&log, || {
            assert_eq!(entries(&log).len(), 2, "{change:?}");
            Err("no")
        });
        assert_eq!(not_made.expect("the log takes it"), Err("no"));
        let all = entries(&log);
        assert_eq!(all.len(), 3, "{change:?}");
        let (first, second) = (&all[1], &all[2]);
        assert_eq!(
            (&first.outcome, &second.outcome),
            (&ReadOutcome::Done, &failed())
        );
        assert_eq!(second.tool, change.word());
        let beside = |entry: &ReadEntry| {
            (
                entry.role.clone(),
                entry.client.clone(),
                entry.pane,
                entry.profile.clone(),
                entry.ssh_key.clone(),
            )
        };
        assert_eq!(beside(first), beside(second), "{change:?}");
    }
}

/// The ordinary ways into the log refuse every one of these words, so that
/// nobody can write the first entry and forget the second. Fails without the
/// question for `UsersChange::of_word` in `encode_raw`.
#[test]
fn no_other_way_into_the_log_takes_one_of_these_words() {
    let place = tempfile::tempdir().unwrap();
    let log = AuditLog::open(place.path()).unwrap();
    for change in UsersChange::ALL.iter().copied() {
        let line = intent(change).0;
        assert!(log.record(line.entry()).is_err(), "{change:?}");
        assert!(!AuditLog::takes(line.entry()), "{change:?}");
        let with = log.record_with_keyring(line.entry(), "/usr/bin/keyring");
        assert!(with.is_err(), "{change:?}");
    }
    assert!(entries(&log).is_empty());
}

/// Fails if `Begun` can be dropped without a word: by an early return, or by a
/// panic while the change is made.
#[test]
fn where_nobody_says_what_came_of_it_the_log_says_that() {
    let place = tempfile::tempdir().unwrap();
    let log = AuditLog::open(place.path()).unwrap();
    drop(intent(UsersChange::VaultExported).begin(&log).unwrap());
    let broke_off = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        intent(UsersChange::VaultImported)
            .carry_out(&log, || -> Result<(), ()> { panic!("in the middle of it") })
    }));
    assert!(broke_off.is_err());
    let outcomes: Vec<ReadOutcome> = entries(&log)
        .into_iter()
        .map(|entry| entry.outcome)
        .collect();
    let (done, unknown) = (ReadOutcome::Done, ReadOutcome::Unknown);
    assert_eq!(outcomes, [done.clone(), unknown.clone(), done, unknown]);
}

/// Nothing can be written to the log in this directory any more.
fn block(directory: &Path) {
    let current = directory.join(CURRENT_FILE);
    if current.exists() {
        std::fs::rename(&current, directory.join("aside")).unwrap();
    }
    std::fs::create_dir(&current).unwrap();
}

/// Fails if a second entry that cannot be written is dropped without a word
/// (`self.log.missing()` in the `Drop` of `Begun`), if a log counts for itself
/// and nobody hears of it (`SecurityLog::counts_for`), or if the number does
/// not outlast the run.
#[test]
fn a_second_entry_that_cannot_be_written_is_counted_and_said() {
    let place = tempfile::tempdir().unwrap();
    let audit = place.path().join("audit");
    let own = SecurityLog::open(&audit);
    let logins = place.path().join("logins");
    let log = AuditLog::open(&logins).unwrap();
    let break_and_fail = |log: &AuditLog| {
        let done: Result<Result<(), ()>, _> =
            intent(UsersChange::SshKeyDeleted).carry_out(log, || {
                block(&logins);
                Err(())
            });
        assert_eq!(done.expect("the first entry stands"), Err(()));
    };
    let unwritten = own.watch_unwritten();
    break_and_fail(&log);
    // Counted by the log itself until somebody hears of it.
    assert_eq!(own.state().lost, 0);
    own.counts_for(&log);
    assert_eq!(own.state().lost, 1);
    assert_eq!(*unwritten.borrow(), 1);
    // From then on at once.
    log.missing();
    assert_eq!(own.state().lost, 2);
    let noted = std::fs::read_to_string(audit.join(UNWRITTEN_FILE)).unwrap();
    assert_eq!(noted, "2\n");
}

/// Fails if a change is made although its first entry could not be written.
#[test]
fn nothing_is_changed_that_the_log_could_not_be_told_of() {
    let place = tempfile::tempdir().unwrap();
    let log = AuditLog::open(place.path()).unwrap();
    block(place.path());
    let refused: Result<Result<(), ()>, _> =
        intent(UsersChange::RecordDeleted).carry_out(&log, || panic!("it was made"));
    assert!(refused.is_err());
}

/// The same for a change made on a task of the runtime. Fails if the entry
/// goes with a task that nobody waits for any more.
#[tokio::test]
async fn a_change_on_a_task_owes_its_second_entry_too() {
    let place = tempfile::tempdir().unwrap();
    let log = Arc::new(AuditLog::open(place.path()).unwrap());
    let given = || intent(UsersChange::LoginSecretGiven);
    BegunAside::begin(given(), &log).await.unwrap().succeeded();
    BegunAside::begin(given(), &log)
        .await
        .unwrap()
        .failed()
        .await;
    BegunAside::begin(given(), &log)
        .await
        .unwrap()
        .not_known()
        .await;
    let outcomes: Vec<ReadOutcome> = entries(&log)
        .into_iter()
        .map(|entry| entry.outcome)
        .collect();
    let (done, unknown) = (ReadOutcome::Done, ReadOutcome::Unknown);
    assert_eq!(
        outcomes,
        [done.clone(), done.clone(), failed(), done, unknown.clone()]
    );
    drop(BegunAside::begin(given(), &log).await.unwrap());
    let is_there = || entries(&log).len() == 7;
    for _ in 0..500 {
        if is_there() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    assert_eq!(
        entries(&log).last().map(|entry| entry.outcome.clone()),
        Some(unknown)
    );
}
