//! What the comparison of the hook's program tells apart since finding L9
//! of the review of the third pass of the judge (24 December 2026): a
//! record that cannot be read, a sum under a seal that is locked, a file
//! that was replaced and put back, a link that leads elsewhere, and one
//! state for each settings file.

use std::path::{Path, PathBuf};

use mimir_core::audit::{
    AuditEntry, AuditLog, AuditOutcome, AuditSink, CHECK_ACTIONS, HOOK_PROGRAM_EVENTS, USER,
};
use mimir_core::hook_program::{
    evidently_a_build, state_of, Checks, Entries, HookProgram, Looked, Record, Sight, Tracked,
    LOGGED_PUT_BACK, LOGGED_RECORD_UNREADABLE,
};

/// The SHA-256 of the three bytes `abc`.
const SUM_OF_ABC: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";

fn sum() -> Record {
    Record::Sum(SUM_OF_ABC.to_owned())
}

/// A directory with a program of the content `abc` in it.
fn installed() -> (tempfile::TempDir, PathBuf) {
    let place = tempfile::tempdir().unwrap();
    let program = place.path().join("mimir-hook");
    std::fs::write(&program, b"abc").unwrap();
    (place, program)
}

/// Writes a file anew through another one, so that it is another file. The
/// pause is longer than the step of the clock of a file system: the number
/// of a file that went may be given to the next one, and then only its
/// times tell the two apart.
fn replace(program: &Path, content: &[u8]) {
    std::thread::sleep(std::time::Duration::from_millis(30));
    let beside = program.with_extension("new");
    std::fs::write(&beside, content).unwrap();
    std::fs::rename(&beside, program).unwrap();
}

/// The scenario of the finding: the whole record deleted, or made
/// unreadable, before the next start. The program was "on, not compared",
/// with a sentence about a build directory.
///
/// Guards the arms of `state_of` for `Record::Unreadable` and
/// `Record::Absent { evidently_a_build: false }`: with either answered as
/// `NotRecorded`, the first two assertions fail; and `checks()` for
/// `RecordUnreadable`: with it counted as on, the third fails.
#[test]
fn a_record_that_cannot_be_read_is_not_no_record_and_does_not_check() {
    let (_place, program) = installed();
    assert_eq!(
        state_of(&program, &Record::Unreadable),
        HookProgram::RecordUnreadable
    );
    let gone = Record::Absent {
        evidently_a_build: false,
    };
    assert_eq!(state_of(&program, &gone), HookProgram::RecordUnreadable);
    assert_eq!(HookProgram::RecordUnreadable.checks(), Checks::No);
    // Only a Mimir that is evidently a build is believed that there never
    // was a record.
    let build = Record::Absent {
        evidently_a_build: true,
    };
    assert_eq!(state_of(&program, &build), HookProgram::NotRecorded);
    // A program that does not lie where the installer puts programs is a
    // build, whatever kind of build this test is.
    assert!(evidently_a_build(false));
    assert_eq!(evidently_a_build(true), cfg!(debug_assertions));
    // What was there before holds as before.
    assert_eq!(state_of(&program, &sum()), HookProgram::AsInstalled);
    let no_line = |mimir_is_recorded| Record::NoLine { mimir_is_recorded };
    assert_eq!(state_of(&program, &no_line(true)), HookProgram::Changed);
    assert_eq!(
        state_of(&program, &no_line(false)),
        HookProgram::NotRecorded
    );
    // A program that is gone is gone, whatever the record says.
    std::fs::remove_file(&program).unwrap();
    for record in [sum(), Record::Unreadable, Record::Locked, gone] {
        assert_eq!(state_of(&program, &record), HookProgram::Missing);
    }
}

/// Guards `Record::Locked` in `state_of` and `Tracked::learn`: a sum under a
/// seal of a locked vault is "not comparable yet" (on, not compared), never
/// "no installation recorded it", and it is compared once the vault opens.
/// With `learn` taking any record at any time, the last assertion fails: a
/// record read from the disk again could "confirm" a replaced program.
#[test]
fn a_sum_under_a_locked_seal_is_a_state_of_its_own_until_the_vault_opens() {
    let (_place, program) = installed();
    let mut tracked = Tracked::new(program.clone(), Record::Locked);
    assert_eq!(tracked.look().program, HookProgram::NotComparableYet);
    assert_eq!(HookProgram::NotComparableYet.checks(), Checks::NotCompared);
    assert_ne!(
        HookProgram::NotComparableYet.word(),
        HookProgram::NotRecorded.word()
    );
    tracked.learn(sum());
    assert_eq!(
        tracked.look(),
        Looked {
            program: HookProgram::AsInstalled,
            put_back: false
        }
    );
    // Only a record that was locked is replaced.
    replace(&program, b"abd");
    tracked.learn(Record::Sum(
        // The SHA-256 of nothing: any sum but the one read at the start.
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855".to_owned(),
    ));
    assert_eq!(tracked.look().program, HookProgram::Changed);
}

/// Guards `put_back` in `Tracked::look`: a file that is another one than at
/// the last look and has the recorded sum both times is an event. With the
/// flag never set (as a look that only compares the sum would have it), the
/// assertion after the second `replace` fails.
#[test]
fn a_program_replaced_and_put_back_between_two_looks_is_an_event() {
    let (_place, program) = installed();
    let mut tracked = Tracked::new(program.clone(), sum());
    let fine = Looked {
        program: HookProgram::AsInstalled,
        put_back: false,
    };
    assert_eq!(tracked.look(), fine, "the first look is no event");
    assert_eq!(tracked.look(), fine, "nor is a look at the same file");
    // Replaced by a program that lets everything through, and put back
    // before the next look.
    replace(&program, b"abd");
    replace(&program, b"abc");
    assert_eq!(
        tracked.look(),
        Looked {
            program: HookProgram::AsInstalled,
            put_back: true
        }
    );
    assert_eq!(tracked.look(), fine, "said once");
    // Seen while it was replaced: that is "changed", and coming back from
    // it is what the state itself says, not "put back".
    replace(&program, b"abd");
    assert_eq!(tracked.look().program, HookProgram::Changed);
    replace(&program, b"abc");
    assert_eq!(tracked.look(), fine);
}

/// Guards `Sight::of`: the look is at the link itself and at what it leads
/// to. With only the target looked at (`std::fs::metadata`), a link turned
/// to another file of the same content and back is not seen; with only the
/// link looked at, a target that is written is not seen.
#[test]
fn the_cheap_look_sees_the_link_and_what_it_leads_to() {
    let place = tempfile::tempdir().unwrap();
    let (real, other) = (place.path().join("real"), place.path().join("other"));
    std::fs::write(&real, b"abc").unwrap();
    std::fs::write(&other, b"abc").unwrap();
    let program = place.path().join("mimir-hook");
    std::os::unix::fs::symlink(&real, &program).unwrap();

    let first = Sight::of(&program);
    assert!(first.is_whole());
    assert_eq!(first, Sight::of(&program));
    // The link leads elsewhere now.
    std::fs::remove_file(&program).unwrap();
    std::os::unix::fs::symlink(&other, &program).unwrap();
    let elsewhere = Sight::of(&program);
    assert_ne!(first, elsewhere);
    // The target is written anew, the link is as it was.
    replace(&other, b"abd");
    assert_ne!(elsewhere, Sight::of(&program));
    // A link to nothing, and nothing: neither is taken for unchanged.
    std::fs::remove_file(&other).unwrap();
    assert!(!Sight::of(&program).is_whole());
    std::fs::remove_file(&program).unwrap();
    assert!(!Sight::of(&program).is_whole());

    // And a tracked link to the right program that is turned to a wrong
    // one is found by the next look.
    std::os::unix::fs::symlink(&real, &program).unwrap();
    let mut tracked = Tracked::new(program.clone(), sum());
    assert_eq!(tracked.look().program, HookProgram::AsInstalled);
    std::fs::write(&other, b"abd").unwrap();
    std::fs::remove_file(&program).unwrap();
    std::os::unix::fs::symlink(&other, &program).unwrap();
    assert_eq!(tracked.look().program, HookProgram::Changed);
}

/// Guards `Entries`: each settings file has the state of the program its
/// own entry names. With one state for the machine, the file whose entry
/// names the replaced program and the one whose entry names the right one
/// could not both be said.
#[test]
fn each_settings_file_has_the_state_of_the_program_its_entry_names() {
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum File {
        Mimir,
        User,
    }
    let (_place, program) = installed();
    let (_elsewhere, other) = installed();
    replace(&other, b"abd");

    let entries = Entries::default();
    assert!(entries.look().is_empty());
    entries.name(File::Mimir, Some(&program), sum);
    entries.name(File::User, Some(&other), sum);
    let found = entries.look();
    assert_eq!(found.len(), 2);
    let of = |found: &[(File, Looked)], file: File| {
        found
            .iter()
            .find(|(known, _)| *known == file)
            .map(|(_, looked)| looked.program)
    };
    assert_eq!(of(&found, File::Mimir), Some(HookProgram::AsInstalled));
    assert_eq!(of(&found, File::User), Some(HookProgram::Changed));

    // The same program named again keeps what was seen: the record is not
    // asked for a second time.
    entries.name(File::Mimir, Some(&program), || {
        panic!("the record is read once")
    });
    // Another program for the file is looked at anew; no entry, no state.
    entries.name(File::User, Some(&program), sum);
    entries.name(File::Mimir, None, sum);
    let found = entries.look();
    assert_eq!(of(&found, File::Mimir), None);
    assert_eq!(of(&found, File::User), Some(HookProgram::AsInstalled));
}

/// Guards the two words of `audit::HOOK_PROGRAM_EVENTS` and their place in
/// what the log takes from the window: without the list in `encode`, the
/// entries are refused and "replaced and put back" leaves no line.
#[test]
fn the_log_takes_the_two_words_of_the_comparison_from_the_window_alone() {
    let place = tempfile::tempdir().unwrap();
    let log = AuditLog::open(place.path()).unwrap();
    let entry = |role: &'static str, tool: &'static str| AuditEntry {
        time: 1,
        role,
        client: mimir_core::access::WINDOW.to_owned(),
        tool,
        level: None,
        pane: None,
        profile: None,
        key: None,
        size: None,
        address: None,
        allowed_by: None,
        named: false,
        outcome: AuditOutcome::Done,
        local_port: None,
        remote_port: None,
        ssh_key: None,
    };
    assert_eq!(
        HOOK_PROGRAM_EVENTS,
        [LOGGED_PUT_BACK, LOGGED_RECORD_UNREADABLE]
    );
    for word in HOOK_PROGRAM_EVENTS {
        assert!(log.record(&entry(USER, word)).is_ok(), "{word}");
        assert!(!CHECK_ACTIONS.contains(&word), "{word} is in one list");
    }
    // No client of the control interface may write them.
    assert!(log
        .record(&entry(mimir_core::audit::ROLES[0], LOGGED_PUT_BACK))
        .is_err());
}
