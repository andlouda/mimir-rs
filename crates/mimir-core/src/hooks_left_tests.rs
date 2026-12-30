//! A profile that goes says in the log what stays of Mimir's hooks on its
//! host, in every case and once. The same against a real host is in
//! `tests/hooks_ssh/left.rs`.

use std::path::Path;

use mimir_proto::ssh::SshPurpose;
use serde_json::json;

use super::*;
use crate::audit::{ReadEntry, ReadOutcome, CURRENT_FILE};
use crate::profiles::{Profiles, KIND};

const ID: &str = "0123456789abcdef0123456789abcdef";
/// SHA-256 of nothing: what is noted of a file with nothing of Mimir's.
const OF_NOTHING: &str = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";

struct World {
    _place: tempfile::TempDir,
    store: Store,
    profiles: Profiles,
    log: Arc<AuditLog>,
    logs: std::path::PathBuf,
}

fn world() -> World {
    let place = tempfile::tempdir().unwrap();
    let data = place.path().join("data");
    let logs = place.path().join("log");
    World {
        store: Store::open(&data).unwrap(),
        profiles: Profiles::open(Some(&data)),
        log: Arc::new(AuditLog::open(&logs).unwrap()),
        logs,
        _place: place,
    }
}

fn profile(hooks: bool) -> SshProfile {
    SshProfile {
        id: ID.to_owned(),
        host: "runner.invalid".to_owned(),
        user: "agent".to_owned(),
        purpose: Some(SshPurpose::AgentHost),
        hooks,
        ..SshProfile::default()
    }
}

impl World {
    fn with(hooks: bool, noted: Option<&str>) -> Self {
        let world = world();
        world.store.put(KIND, ID, &profile(hooks)).unwrap();
        if let Some(digest) = noted {
            let seen = json!({"digests": {"claude": digest}});
            world.store.put("host_hooks_seen", ID, &seen).unwrap();
        }
        world
    }

    fn left(&self, known: KnownThere) -> HooksLeft {
        HooksLeft::of(known, Some(Arc::clone(&self.log)), &SecurityLog::default())
    }

    fn entries(&self) -> Vec<ReadEntry> {
        let read = self.log.recent(10).unwrap();
        assert_eq!(read.damaged, 0);
        read.entries
    }

    fn is_there(&self) -> bool {
        let entry = self.store.get::<serde_json::Value>(KIND, ID).unwrap();
        entry.is_some_and(|entry| entry.value.is_some())
    }
}

/// The table of `stay`, through the deletion itself. Fails if a host that was
/// not reached or a switch that is off says nothing (`KnownThere::NotKnown` or
/// `noted` false in `stay`), if a host that was read as empty gets a line, or if
/// `Profiles::delete` deletes without asking.
#[test]
fn a_deleted_profile_says_what_stays_on_its_host_in_every_case() {
    use KnownThere::{MayStand, NotKnown, Nothing};
    let something = "a".repeat(64);
    let something = Some(something.as_str());
    let cases = [
        // Read there, or cut off in a write: whatever the switch says.
        (MayStand, true, None, true),
        (MayStand, false, None, true),
        (MayStand, false, Some(OF_NOTHING), true),
        // Read, and nothing of Mimir's stands there.
        (Nothing, true, None, false),
        (Nothing, false, something, false),
        // Not reached in this run: the switch, or what an earlier run saw.
        (NotKnown, true, None, true),
        (NotKnown, true, Some(OF_NOTHING), true),
        (NotKnown, false, something, true),
        (NotKnown, false, Some("no digest"), true),
        (NotKnown, false, Some(OF_NOTHING), false),
        (NotKnown, false, None, false),
    ];
    for (known, hooks, noted, stays) in cases {
        let case = format!("{known:?}, switch {hooks}, noted {noted:?}");
        let world = World::with(hooks, noted);
        let deleted = world.profiles.delete(ID, &world.left(known));
        assert_eq!(deleted, Response::Done, "{case}");
        assert!(!world.is_there(), "{case}");
        let entries = world.entries();
        assert_eq!(entries.len(), usize::from(stays), "{case}");
        for entry in &entries {
            assert_eq!(entry.tool, "hooks_host_left", "{case}");
            assert_eq!(entry.outcome, ReadOutcome::Done, "{case}");
            assert_eq!(entry.profile.as_deref(), Some(ID), "{case}");
        }
        // Gone already: nothing is deleted, and nothing is said again.
        let again = world.profiles.delete(ID, &world.left(known));
        assert_eq!(again, Response::Done, "{case}");
        assert_eq!(world.entries().len(), entries.len(), "{case}");
    }
}

/// Fails if a profile whose entry does not read counts as one without hooks.
#[test]
fn a_profile_that_does_not_read_counts_as_one_with_hooks() {
    let world = World::with(false, None);
    world
        .store
        .put(KIND, ID, &json!({"no": "profile"}))
        .unwrap();
    let deleted = world.profiles.delete(ID, &world.left(KnownThere::NotKnown));
    assert_eq!(deleted, Response::Done);
    assert_eq!(world.entries().len(), 1);
}

/// Fails if a deletion that failed leaves its line alone, so that the log
/// speaks of a profile that is still there as deleted.
#[test]
fn a_deletion_that_failed_is_said_to_have_failed() {
    let world = World::with(true, None);
    let refused = Response::Error {
        code: ErrorCode::Unavailable,
        message: "for a test".to_owned(),
    };
    let left = world.left(KnownThere::MayStand);
    let on = Stored::Switch { on: true };
    let deleted = left.deleting(&world.store, ID, on, || refused.clone());
    assert_eq!(deleted, refused);
    let outcomes: Vec<ReadOutcome> = world
        .entries()
        .into_iter()
        .map(|entry| entry.outcome)
        .collect();
    let failed = ReadOutcome::Refused("busy".to_owned());
    assert_eq!(outcomes, [ReadOutcome::Done, failed]);
}

/// Nothing can be written to the log in this directory any more.
fn block(logs: &Path) {
    let current = logs.join(CURRENT_FILE);
    if current.exists() {
        std::fs::rename(&current, logs.join("aside")).unwrap();
    }
    std::fs::create_dir(&current).unwrap();
}

/// Fails if a profile goes whose hooks stay while the log cannot say so, or if
/// such a log holds up a profile that leaves nothing behind.
#[test]
fn without_the_line_no_profile_goes_whose_hooks_stay() {
    for (known, goes) in [(KnownThere::MayStand, false), (KnownThere::Nothing, true)] {
        let world = World::with(true, None);
        block(&world.logs);
        let deleted = world.profiles.delete(ID, &world.left(known));
        let is_refused = matches!(
            deleted,
            Response::Error {
                code: ErrorCode::LogNotWritten,
                ..
            }
        );
        assert_eq!(is_refused, !goes, "{deleted:?}");
        assert_eq!(world.is_there(), !goes);
    }
}

/// A run that was started with no log at all has none to wait for. One whose
/// log could not be opened has. Fails if the two are taken for the same.
#[test]
fn a_log_that_does_not_open_is_not_the_same_as_none() {
    let world = World::with(true, None);
    let blocked = world.logs.join("no-directory");
    std::fs::write(&blocked, "a file").unwrap();
    let unopened = HooksLeft::of(KnownThere::MayStand, None, &SecurityLog::open(&blocked));
    let deleted = world.profiles.delete(ID, &unopened);
    assert!(matches!(deleted, Response::Error { .. }), "{deleted:?}");
    assert!(world.is_there());
    let none = HooksLeft::of(KnownThere::MayStand, None, &SecurityLog::default());
    assert_eq!(world.profiles.delete(ID, &none), Response::Done);
    assert!(!world.is_there());
}

/// A save that switches the hooks off on a host this run never reached. Fails
/// if `switched_off` says nothing, or says it of a save that switches nothing.
#[test]
fn a_save_that_switches_the_hooks_off_says_that_they_stay() {
    let server = SshProfile {
        purpose: Some(SshPurpose::Server),
        ..profile(true)
    };
    let cases = [
        (profile(true), profile(false), 1),
        (profile(true), server.clone(), 1),
        (profile(true), profile(true), 0),
        (profile(false), profile(false), 0),
        (server.clone(), server, 0),
    ];
    for (before, saved, lines) in cases {
        let world = World::with(true, None);
        let left = world.left(KnownThere::NotKnown);
        world.profiles.hooks_switched_off(&before, &saved, &left);
        assert_eq!(world.entries().len(), lines, "{before:?} {saved:?}");
    }
}
