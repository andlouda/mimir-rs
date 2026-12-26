//! The end of a log that was cut off while Mimir did not look is said
//! (`docs/SPEC.md`, "Das Ende der Protokolle"; survey of 26 December 2026,
//! S1 7).

use std::path::{Path, PathBuf};

use mimir_core::audit::{AuditLog, Limits};
use mimir_core::log_ends::{keep, missing, ENDS_NAME, LOG_CUT};
use mimir_core::seal::MemorySeals;

fn outer() -> tempfile::TempDir {
    let base = Path::new(env!("CARGO_TARGET_TMPDIR"));
    std::fs::create_dir_all(base).unwrap();
    tempfile::tempdir_in(base).unwrap()
}

/// A log of small files, with `count` entries.
fn log(place: &Path, count: usize) -> AuditLog {
    let limits = Limits {
        file_bytes: 1024,
        old_files: 2,
    };
    let log = AuditLog::open_with(&place.join("hooks"), limits).unwrap();
    write(&log, count);
    log
}

fn write(log: &AuditLog, count: usize) {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    for _ in 0..count {
        // Each entry later than the one before.
        let time = NEXT.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        log.record_dropped(time, Some(1), 1).unwrap();
    }
}

fn current(place: &Path) -> PathBuf {
    place.join("hooks").join("audit.log")
}

/// Takes the last `count` lines off a file.
fn cut(file: &Path, count: usize) {
    let text = std::fs::read_to_string(file).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    let left = lines[..lines.len() - count].join("\n");
    std::fs::write(file, format!("{left}\n")).unwrap();
}

/// Fails if the end is not looked for, or if a log that goes on, or turns
/// over, is taken for one that was cut.
#[test]
fn a_log_whose_last_lines_are_gone_is_named_and_one_that_goes_on_is_not() {
    let place = outer();
    let log = log(place.path(), 4);
    let vault = MemorySeals::open();
    let says = || missing(vault.as_ref(), &[("hooks", &log)], None);
    assert!(says().is_empty(), "nothing is kept yet");
    keep(vault.as_ref(), &[("hooks", &log)], None);
    assert!(says().is_empty());
    write(&log, 2);
    assert!(says().is_empty(), "it goes on");
    cut(&current(place.path()), 2);
    assert!(says().is_empty(), "what stood last is there");
    cut(&current(place.path()), 1);
    assert_eq!(says(), [LOG_CUT]);
    // New entries behind the gap do not hide it.
    write(&log, 1);
    assert_eq!(says(), [LOG_CUT]);
    keep(vault.as_ref(), &[("hooks", &log)], None);
    assert!(says().is_empty(), "said once, and kept anew");
}

/// Fails if an entry that went with the oldest file counts as cut off, or if
/// a log that was taken away whole does not.
#[test]
fn an_end_that_left_with_the_oldest_file_is_not_missing_and_a_log_taken_away_is() {
    let place = outer();
    let log = log(place.path(), 2);
    let vault = MemorySeals::open();
    keep(vault.as_ref(), &[("hooks", &log)], None);
    write(&log, 60);
    assert!(place.path().join("hooks/audit.2.log").exists());
    assert!(missing(vault.as_ref(), &[("hooks", &log)], None).is_empty());

    keep(vault.as_ref(), &[("hooks", &log)], None);
    // Every file is there, and older entries with them: only the end is not.
    cut(&current(place.path()), 1);
    assert_eq!(missing(vault.as_ref(), &[("hooks", &log)], None), [LOG_CUT]);
    for name in ["audit.log", "audit.1.log", "audit.2.log"] {
        std::fs::remove_file(place.path().join("hooks").join(name)).unwrap();
    }
    assert_eq!(
        missing(vault.as_ref(), &[("hooks", &log)], None),
        [LOG_CUT],
        "nothing is left"
    );
    write(&log, 2);
    assert_eq!(missing(vault.as_ref(), &[("hooks", &log)], None), [LOG_CUT]);
}

/// Fails if a locked vault is written to or says anything, or if ends that do
/// not read pass for "nothing is missing".
#[test]
fn only_an_open_vault_says_it_and_ends_that_do_not_read_vouch_for_nothing() {
    let place = outer();
    let log = log(place.path(), 2);
    let vault = MemorySeals::locked();
    keep(vault.as_ref(), &[("hooks", &log)], None);
    assert_eq!(vault.writes(), 0);
    assert!(missing(vault.as_ref(), &[("hooks", &log)], None).is_empty());
    vault.unlock();
    keep(vault.as_ref(), &[("hooks", &log)], None);
    let written = vault.writes();
    keep(vault.as_ref(), &[("hooks", &log)], None);
    assert_eq!(vault.writes(), written, "nothing changed");
    vault.put_raw(ENDS_NAME, b"nonsense");
    assert_eq!(missing(vault.as_ref(), &[("hooks", &log)], None), [LOG_CUT]);
    keep(vault.as_ref(), &[("hooks", &log)], None);
    assert!(missing(vault.as_ref(), &[("hooks", &log)], None).is_empty());
}
