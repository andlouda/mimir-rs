//! The program of the checking hook held against what was installed
//! (finding J5 of the review of 24 December 2026; `docs/SPEC.md`, "Hooks
//! prüfen (PreToolUse)", "Das Programm des Hooks").

use std::os::unix::fs::PermissionsExt;

use mimir_core::hook_program::{state, Checks, HookProgram};

/// The SHA-256 of the three bytes `abc`.
const SUM_OF_ABC: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";

/// Finding J5: a `mimir-hook` that was replaced by a program that prints
/// `none` switched every check on this machine off, and nothing in Mimir
/// said so.
///
/// The production change this fails for: taking a program for what was
/// installed without reading it, counting one that differs, is gone or
/// cannot be read as checking, or calling a program of a build without a
/// record changed. And, since finding K6 of the review of the second
/// pass: counting a program nobody could compare as compared
/// (`HookProgram::checks` has three answers), believing "no record" where
/// the running `mimir` has one, or raising an alarm for a link to the
/// right program.
#[test]
fn a_program_that_is_not_what_was_installed_is_said_and_does_not_check() {
    let place = tempfile::tempdir().unwrap();
    let program = place.path().join("mimir-hook");
    std::fs::write(&program, b"abc").unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();

    for mimir_is_recorded in [false, true] {
        assert_eq!(
            state(&program, Some(SUM_OF_ABC), mimir_is_recorded),
            HookProgram::AsInstalled
        );
        assert_eq!(
            state(
                &program,
                Some(&SUM_OF_ABC.to_uppercase()),
                mimir_is_recorded
            ),
            HookProgram::AsInstalled
        );
    }
    assert_eq!(HookProgram::AsInstalled.checks(), Checks::Compared);
    // No record, for the running Mimir neither: a build from its own
    // directory. Nothing to hold it against, and that is what is said:
    // on, and not compared.
    assert_eq!(state(&program, None, false), HookProgram::NotRecorded);
    assert_eq!(HookProgram::NotRecorded.checks(), Checks::NotCompared);
    assert!(Checks::NotCompared.is_on() && Checks::Compared.is_on());
    // No record for the hook where the running Mimir has one: a line was
    // taken out of the record. That is no "not compared".
    assert_eq!(state(&program, None, true), HookProgram::Changed);

    // Replaced by a program of the same length.
    std::fs::write(&program, b"abd").unwrap();
    assert_eq!(
        state(&program, Some(SUM_OF_ABC), true),
        HookProgram::Changed
    );
    // A sum that is none is no match either.
    std::fs::write(&program, b"abc").unwrap();
    assert_eq!(state(&program, Some(""), true), HookProgram::Changed);
    assert_eq!(
        state(&program, Some("ba7816bf"), true),
        HookProgram::Changed
    );

    // A link in its place is followed: the sum is over what is read. To
    // the right content it is the right program, to another it is not,
    // and one that leads nowhere is nothing.
    let real = place.path().join("real");
    std::fs::rename(&program, &real).unwrap();
    std::os::unix::fs::symlink(&real, &program).unwrap();
    assert_eq!(
        state(&program, Some(SUM_OF_ABC), true),
        HookProgram::AsInstalled
    );
    assert_eq!(state(&program, None, false), HookProgram::NotRecorded);
    std::fs::write(&real, b"abd").unwrap();
    assert_eq!(
        state(&program, Some(SUM_OF_ABC), true),
        HookProgram::Changed
    );
    std::fs::remove_file(&real).unwrap();
    assert_eq!(
        state(&program, Some(SUM_OF_ABC), true),
        HookProgram::Missing
    );
    // A directory, and nothing at all.
    std::fs::remove_file(&program).unwrap();
    std::fs::create_dir(&program).unwrap();
    assert_eq!(
        state(&program, Some(SUM_OF_ABC), true),
        HookProgram::Unreadable
    );
    std::fs::remove_dir(&program).unwrap();
    assert_eq!(
        state(&program, Some(SUM_OF_ABC), true),
        HookProgram::Missing
    );
    assert_eq!(state(&program, None, false), HookProgram::Missing);

    for other in [
        HookProgram::Changed,
        HookProgram::Missing,
        HookProgram::Unreadable,
    ] {
        assert_eq!(other.checks(), Checks::No, "{other:?}");
        assert!(!other.checks().is_on(), "{other:?}");
    }
    // Each state has a word of its own for the page and the log.
    let words: std::collections::BTreeSet<&str> = [
        HookProgram::AsInstalled,
        HookProgram::Changed,
        HookProgram::NotRecorded,
        HookProgram::Missing,
        HookProgram::Unreadable,
    ]
    .into_iter()
    .map(HookProgram::word)
    .collect();
    assert_eq!(words.len(), 5);
}
