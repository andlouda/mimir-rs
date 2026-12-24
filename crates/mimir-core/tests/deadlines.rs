//! The deadlines of the log and of the end fit each other, and a log that
//! somebody keeps costs one whole patience, not one for every entry
//! (`mimir_core::deadlines`; finding C9 of the review of 24 December 2026).

use std::fs::File;
use std::time::Instant;

use mimir_core::access::WINDOW;
use mimir_core::audit::{AuditEntry, AuditLog, AuditOutcome, AuditSink, RECORD_PATIENCE, USER};
use mimir_core::deadlines::{
    END_CHANGES, END_CLIENTS, END_CORE, END_HOSTS, END_NOTE, END_PANES, END_TEST, END_THREADS,
    END_WHOLE, LOG_ENTRY, LOG_ENTRY_BEHIND,
};

fn entry() -> AuditEntry {
    AuditEntry {
        time: 1,
        role: USER,
        client: WINDOW.to_owned(),
        tool: "developer_mode_off",
        level: None,
        pane: None,
        profile: None,
        key: None,
        ssh_key: None,
        size: None,
        address: None,
        allowed_by: None,
        named: false,
        outcome: AuditOutcome::Done,
        local_port: None,
        remote_port: None,
    }
}

/// The finding itself: the log waited three seconds, the steps of the end
/// that write into it had two. Fails if the patience of the log is set
/// anywhere but in `deadlines`, or if a step that writes entries is given
/// less than one entry that waits its whole patience.
#[test]
fn a_step_of_the_end_that_writes_entries_outlasts_an_entry_that_waits() {
    assert_eq!(RECORD_PATIENCE, LOG_ENTRY);
    for step in [END_CHANGES, END_CLIENTS] {
        assert!(step >= LOG_ENTRY + LOG_ENTRY_BEHIND * 3, "{step:?}");
    }
    assert!(END_CORE > END_PANES + END_HOSTS);
    assert_eq!(
        END_WHOLE,
        END_CHANGES + END_CLIENTS + END_TEST + END_CORE + END_THREADS + END_NOTE
    );
}

/// With the log kept by a Mimir that was stopped, the changes of the user
/// and the closing entries of the clients are written one after the other.
/// Fails if every one of them waits the whole patience (`AuditLog::append`
/// without its memory of an entry that gave up): three entries behind the
/// first took nine seconds, and no step of the end has that long.
#[test]
fn entries_behind_one_that_gave_up_try_the_log_and_do_not_wait_for_it() {
    let place = tempfile::tempdir().unwrap();
    let directory = place.path().join("audit");
    let log = AuditLog::open(&directory).unwrap();
    // As the other program holds it: by a handle of its own.
    let other = File::open(&directory).unwrap();
    other.lock().unwrap();

    let began = Instant::now();
    assert!(
        log.record(&entry()).is_err(),
        "the first waits and gives up"
    );
    let first = began.elapsed();
    assert!(first >= LOG_ENTRY, "its whole patience: {first:?}");

    let behind = Instant::now();
    for _ in 0..3 {
        assert!(log.record(&entry()).is_err());
    }
    let behind = behind.elapsed();
    assert!(
        behind < LOG_ENTRY,
        "three behind it took {behind:?}; with the first they have to fit into {END_CHANGES:?}"
    );

    // Free again: used at once, and nothing of the wait is left.
    other.unlock().unwrap();
    log.record(&entry()).expect("the log is free");
    assert_eq!(log.recent(9).unwrap().entries.len(), 1);
}
