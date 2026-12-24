//! An entry of the audit log never waits for good (finding R6 of the
//! seventh review): another Mimir that was stopped with the lock of the log
//! in its hands kept every thread here that writes one.

use std::fs::File;
use std::sync::mpsc;
use std::time::Duration;

use mimir_core::access::WINDOW;
use mimir_core::audit::{AuditEntry, AuditLog, AuditOutcome, AuditSink, RECORD_PATIENCE, USER};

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

/// Fails (by its own time limit) where a lock is waited for without an end.
#[test]
fn an_entry_is_given_up_when_somebody_keeps_the_log() {
    let place = tempfile::tempdir().unwrap();
    let directory = place.path().join("audit");
    let log = AuditLog::open(&directory).unwrap();
    // As the other program holds it: by a handle of its own.
    let other = File::open(&directory).unwrap();
    other.lock().unwrap();

    let (tell, told) = mpsc::channel();
    std::thread::scope(|scope| {
        let (log, directory) = (&log, &directory);
        scope.spawn(move || {
            let written = log.record(&entry()).is_ok();
            let read = log.recent(1).is_ok();
            let opened = AuditLog::open(directory).is_ok();
            let _ = tell.send((written, read, opened));
        });
        let came = told.recv_timeout(RECORD_PATIENCE * 3 + Duration::from_secs(10));
        // Let go before the threads are waited for.
        other.unlock().unwrap();
        assert_eq!(came, Ok((false, false, false)));
    });

    assert!(
        log.recent(9).unwrap().entries.is_empty(),
        "nothing by halves"
    );
    log.record(&entry()).expect("and from here on as before");
    assert_eq!(log.recent(9).unwrap().entries.len(), 1);
}
