//! The lock of an instance (`docs/SPEC.md`, "Zwei Mimir nebeneinander").
//! `flock` belongs to the open file and not to the process, so two runs can
//! be tried in one program.

use std::os::unix::fs::PermissionsExt;
use std::process::Command;
use std::time::{Duration, Instant};

use mimir_core::run_lock::{RunLock, LOCK_FILE, START_WAIT};

const AT_ONCE: Duration = Duration::ZERO;

#[test]
fn one_run_holds_the_lock_and_the_next_gets_it_when_that_run_is_over() {
    let place = tempfile::tempdir().unwrap();
    let state = place.path().join("state").join("mimir");

    let first = RunLock::take(&state, AT_ONCE).unwrap();
    assert!(first.is_some());
    assert!(RunLock::take(&state, AT_ONCE).unwrap().is_none());

    drop(first);
    // As a start waits: a program another test starts at this moment has the
    // file until it takes over.
    assert!(RunLock::take(&state, START_WAIT).unwrap().is_some());
}

#[test]
fn the_file_is_the_users_alone_and_stays_when_the_run_is_over() {
    let place = tempfile::tempdir().unwrap();
    let file = place.path().join(LOCK_FILE);
    std::fs::write(&file, b"").unwrap();
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o644)).unwrap();

    drop(RunLock::take(place.path(), AT_ONCE).unwrap());

    let left = std::fs::metadata(&file).unwrap();
    assert_eq!(left.permissions().mode() & 0o777, 0o600);
    assert_eq!(left.len(), 0);
}

#[test]
fn a_start_waits_a_moment_for_a_run_that_is_ending() {
    let place = tempfile::tempdir().unwrap();
    let ending = RunLock::take(place.path(), AT_ONCE).unwrap();
    let leaves = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(200));
        drop(ending);
    });

    let next = RunLock::take(place.path(), Duration::from_secs(20)).unwrap();

    assert!(next.is_some());
    leaves.join().unwrap();
}

#[test]
fn a_program_started_meanwhile_does_not_keep_the_lock() {
    let place = tempfile::tempdir().unwrap();
    let run = RunLock::take(place.path(), AT_ONCE).unwrap();
    let mut started = Command::new("sleep").arg("60").spawn().unwrap();

    drop(run);
    let started_at = Instant::now();
    // As a start waits: the system lets go of the file as the program takes
    // over, a moment after `spawn` has come back. The program itself stays
    // for a minute.
    let next = RunLock::take(place.path(), START_WAIT);

    let _ = started.kill();
    let _ = started.wait();
    assert!(next.unwrap().is_some(), "after {:?}", started_at.elapsed());
}

#[test]
fn a_link_in_the_place_of_the_lock_is_not_followed() {
    let place = tempfile::tempdir().unwrap();
    let elsewhere = place.path().join("elsewhere");
    std::os::unix::fs::symlink(&elsewhere, place.path().join(LOCK_FILE)).unwrap();

    assert!(RunLock::take(place.path(), AT_ONCE).is_err());
    assert!(!elsewhere.exists());
}

/// The installer holds the lock while it deletes the state directory. Fails
/// if the run that waited keeps the lock on the deleted file: the next one
/// then makes a new file and holds "the" lock as well.
#[test]
fn a_run_that_waited_while_the_directory_was_deleted_holds_the_lock_others_see() {
    let place = tempfile::tempdir().unwrap();
    let state = place.path().join("state");
    let deleting = RunLock::take(&state, AT_ONCE).unwrap();
    let waits = {
        let state = state.clone();
        std::thread::spawn(move || RunLock::take(&state, Duration::from_secs(20)))
    };
    // Long enough for it to have opened the file and wait for it.
    std::thread::sleep(Duration::from_millis(300));
    std::fs::remove_dir_all(&state).unwrap();
    drop(deleting);

    let held = waits.join().unwrap().unwrap();
    assert!(held.is_some());
    assert!(state.join(LOCK_FILE).exists());
    assert!(
        RunLock::take(&state, AT_ONCE).unwrap().is_none(),
        "two runs hold the lock"
    );
}
