//! The program of the checking hook held against what was installed
//! (finding J5 of the review of 24 December 2026; `docs/SPEC.md`, "Hooks
//! prüfen (PreToolUse)", "Das Programm des Hooks").

use std::os::unix::fs::PermissionsExt;

use mimir_core::hook_program::{state, HookProgram};

/// The SHA-256 of the three bytes `abc`.
const SUM_OF_ABC: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";

/// Finding J5: a `mimir-hook` that was replaced by a program that prints
/// `none` switched every check on this machine off, and nothing in Mimir
/// said so.
///
/// The production change this fails for: taking a program for what was
/// installed without reading it, counting one that differs, is gone or
/// cannot be read as checking, following a link at the end of the path, or
/// calling a program without a record changed.
#[test]
fn a_program_that_is_not_what_was_installed_is_said_and_does_not_check() {
    let place = tempfile::tempdir().unwrap();
    let program = place.path().join("mimir-hook");
    std::fs::write(&program, b"abc").unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();

    assert_eq!(state(&program, Some(SUM_OF_ABC)), HookProgram::AsInstalled);
    assert_eq!(
        state(&program, Some(&SUM_OF_ABC.to_uppercase())),
        HookProgram::AsInstalled
    );
    assert!(HookProgram::AsInstalled.checks());
    // No record: nothing to hold it against, and that is what is said.
    assert_eq!(state(&program, None), HookProgram::NotRecorded);
    assert!(HookProgram::NotRecorded.checks());

    // Replaced by a program of the same length.
    std::fs::write(&program, b"abd").unwrap();
    assert_eq!(state(&program, Some(SUM_OF_ABC)), HookProgram::Changed);
    // A sum that is none is no match either.
    std::fs::write(&program, b"abc").unwrap();
    assert_eq!(state(&program, Some("")), HookProgram::Changed);
    assert_eq!(state(&program, Some("ba7816bf")), HookProgram::Changed);

    // A link in its place is not followed, even to the right content.
    let real = place.path().join("real");
    std::fs::rename(&program, &real).unwrap();
    std::os::unix::fs::symlink(&real, &program).unwrap();
    assert_eq!(state(&program, Some(SUM_OF_ABC)), HookProgram::Unreadable);
    // A directory, and nothing at all.
    std::fs::remove_file(&program).unwrap();
    std::fs::create_dir(&program).unwrap();
    assert_eq!(state(&program, Some(SUM_OF_ABC)), HookProgram::Unreadable);
    std::fs::remove_dir(&program).unwrap();
    assert_eq!(state(&program, Some(SUM_OF_ABC)), HookProgram::Missing);
    assert_eq!(state(&program, None), HookProgram::Missing);

    for other in [
        HookProgram::Changed,
        HookProgram::Missing,
        HookProgram::Unreadable,
    ] {
        assert!(!other.checks(), "{other:?}");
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
