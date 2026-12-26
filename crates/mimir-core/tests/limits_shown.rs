//! What the user restricted stays where they can see and lift it, and is not
//! lost where the disk refuses a write (`docs/SPEC.md`, "Eine Einschränkung
//! endet nur durch deinen Klick"; findings M-1, M-2 and M-4 of the review of
//! 26 December 2026).

mod takings;

use std::fs::{create_dir, set_permissions, write, Permissions};
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;

use mimir_core::access::{Gate, PaneSession, SealedKind, Unconfirmed, LIMITS_LIFTED};
use mimir_core::seal::PROFILE_KIND;
use mimir_core::sets::{PANE_SETS_KIND, REVIEW};
use mimir_proto::control::Level;
use mimir_proto::ssh::{SshProfile, SshPurpose};

use takings::{set_is_on, Setup, Vault, EVERY_VAULT, MADE, PLANTED};

const PROFILE: &str = "aa11aa11aa11aa11aa11aa11aa11aa11";
const ON_HOST: &str = "mimir-work";
const PANE_LEVEL_KIND: &str = "pane_level";

/// A profile of an agent host whose panes have the set that comes with Mimir.
fn agent_host(setup: &Setup) {
    let profile = SshProfile {
        id: PROFILE.to_owned(),
        host: "10.0.0.5".to_owned(),
        user: "dev".to_owned(),
        purpose: Some(SshPurpose::AgentHost),
        agent_host: true,
        approval_sets: vec![REVIEW.to_owned()],
        ..SshProfile::default()
    };
    setup.store.put(PROFILE_KIND, PROFILE, &profile).unwrap();
    let content = serde_json::to_value(&profile).unwrap();
    assert!(setup.seals.seal_written(PROFILE_KIND, PROFILE, &content));
}

fn show(gate: &Gate, pane: u64, profile: Option<&str>, session: &str) {
    if let Some(profile) = profile {
        gate.set_pane_profile(pane, profile.to_owned());
    }
    let session = PaneSession {
        profile: profile.map(str::to_owned),
        session: session.to_owned(),
        created: MADE,
    };
    gate.set_pane_session(pane, session);
}

/// What the window does when a pane goes whose session runs on.
fn let_go(gate: &Gate, pane: u64, profile: Option<&str>, session: &str) {
    gate.forget_pane(pane);
    gate.end_switch(pane, profile, session);
}

fn mode(path: &PathBuf, bits: u32) {
    set_permissions(path, Permissions::from_mode(bits)).unwrap();
}

/// Finding M-1: the store takes no entry while the user lowers the level of a
/// pane. It held in memory alone, and a client that detaches the pane and
/// opens its session again had level 4.
///
/// Fails if `Gate::level_at_most` gives up where the store refuses, although
/// the open vault could keep the level.
#[test]
fn a_level_the_store_refuses_outlives_its_pane_and_a_restart() {
    for had_one in [false, true] {
        let mut setup = Setup::new(Vault::Open);
        agent_host(&setup);
        let gate = setup.start_without_session();
        show(&gate, 1, None, takings::SESSION);
        show(&gate, 2, Some(PROFILE), ON_HOST);
        // The directory of the kind has to be there to be shut.
        assert!(gate.set_pane_level_unticketed(1, Level::Write));
        if had_one {
            assert!(gate.set_pane_level_unticketed(2, Level::Write));
        }
        let kind = setup.directory.path().join(PANE_LEVEL_KIND);
        mode(&kind, 0o500);
        assert!(gate.set_pane_level_unticketed(2, Level::Navigate));

        let_go(&gate, 2, Some(PROFILE), ON_HOST);
        show(&gate, 3, Some(PROFILE), ON_HOST);
        assert_eq!(gate.pane_level(3), Level::Navigate, "opened again");
        mode(&kind, 0o700);

        let gate = setup.restart_whole();
        show(&gate, 2, Some(PROFILE), ON_HOST);
        assert_eq!(gate.pane_level(2), Level::Navigate, "had one: {had_one}");
        assert_eq!(gate.pane_level(1), Level::Run, "not shown yet");
        // Nobody is locked out: the user raises it, and that holds.
        assert!(gate.set_pane_level_unticketed(2, Level::Run));
        let gate = setup.restart_whole();
        show(&gate, 2, Some(PROFILE), ON_HOST);
        assert_eq!(gate.pane_level(2), Level::Run);
    }
}

fn unread(gate: &Gate) -> Vec<Unconfirmed> {
    let mut listed = gate.unconfirmed();
    listed.retain(|entry| entry.kind == SealedKind::PaneSetsUnread);
    listed
}

/// Finding M-2: a file of a choice that cannot be read switches every set
/// off, and "delete" on the page did nothing and said nothing.
///
/// Fails if `Gate::discard` deletes it with `Store::delete`, which refuses
/// what it cannot read.
#[test]
fn a_choice_that_cannot_be_read_can_be_taken_away() {
    for a_directory in [false, true] {
        let mut setup = Setup::new(Vault::Open);
        let gate = setup.start();
        let own = gate.add_set(gate.clicked(), "own").expect("a set");
        assert!(gate.set_pane_set_unticketed(1, &own, true));
        let kind = setup.directory.path().join(PANE_SETS_KIND);
        let file = kind.join(format!("{PLANTED}.json"));
        if a_directory {
            create_dir(&file).unwrap();
        } else {
            write(&file, b"{}").unwrap();
            mode(&file, 0o000);
        }
        assert!(!set_is_on(&gate, 1, &own));
        let listed = unread(&gate);
        assert_eq!(listed.len(), 1, "a directory: {a_directory}");

        assert!(gate.discard(gate.clicked_away(&listed[0]), &listed[0]));
        assert!(gate.unread_stays(&listed[0]).is_none());
        assert!(set_is_on(&gate, 1, &own), "a directory: {a_directory}");
        let gate = setup.restart_whole();
        show(&gate, 1, None, takings::SESSION);
        assert!(set_is_on(&gate, 1, &own), "a directory: {a_directory}");
    }
}

/// What Mimir cannot take away it names, so that the user can.
///
/// Fails if a directory with something in it is deleted, or if the page says
/// nothing where not one choice can be listed.
#[test]
fn what_cannot_be_taken_away_is_named() {
    let setup = Setup::new(Vault::Open);
    let gate = setup.start();
    let own = gate.add_set(gate.clicked(), "own").expect("a set");
    assert!(gate.set_pane_set_unticketed(1, &own, true));
    let kind = setup.directory.path().join(PANE_SETS_KIND);
    let file = kind.join(format!("{PLANTED}.json"));
    create_dir(&file).unwrap();
    write(file.join("of the user"), b"kept").unwrap();
    let listed = unread(&gate).remove(0);
    assert!(!gate.discard(gate.clicked_away(&listed), &listed));
    let (named, reason) = gate.unread_stays(&listed).expect("it is there still");
    assert_eq!(named, file);
    assert!(!reason.is_empty());
    assert!(file.join("of the user").exists());

    std::fs::remove_dir_all(&file).unwrap();
    mode(&kind, 0o000);
    let listed = unread(&gate);
    let stays = listed.first().and_then(|entry| {
        assert!(!gate.discard(gate.clicked_away(entry), entry));
        gate.unread_stays(entry)
    });
    mode(&kind, 0o700);
    assert_eq!(listed.len(), 1);
    let (named, reason) = stays.expect("the directory is named");
    assert_eq!(named, kind);
    assert!(!reason.is_empty());
    assert!(set_is_on(&gate, 1, &own));
}

/// Finding M-4: what the user restricted in a session on a host stayed for
/// good once the session was gone, shown nowhere, and took places for seals.
///
/// Fails if a restriction without a pane is not listed, if lifting it leaves
/// an entry or a seal, or if it touches another session.
#[test]
fn what_is_kept_for_a_session_without_a_pane_is_listed_and_can_be_lifted() {
    for vault in EVERY_VAULT {
        let mut setup = Setup::new(vault);
        agent_host(&setup);
        let gate = setup.start_without_session();
        for (pane, session) in [(2, ON_HOST), (3, "mimir-other")] {
            show(&gate, pane, Some(PROFILE), session);
            assert!(gate.set_pane_level_unticketed(pane, Level::Navigate));
            assert!(!gate.set_pane_set_unticketed(pane, REVIEW, false));
        }
        assert!(gate.kept_limits().is_empty(), "both have their pane");
        let_go(&gate, 2, Some(PROFILE), ON_HOST);
        setup.lock_if_locked();
        if vault == Vault::Locked {
            assert!(gate.kept_limits().is_empty(), "nothing can be lifted");
        }
        setup.open_again();

        let gate = setup.restart_whole();
        show(&gate, 3, Some(PROFILE), "mimir-other");
        let listed = gate.kept_limits();
        assert_eq!(listed.len(), 1, "{vault:?}: {listed:?}");
        let limit = listed[0].clone();
        assert_eq!(limit.session, ON_HOST);
        assert_eq!(limit.host.as_deref(), Some("10.0.0.5"));
        assert_eq!(limit.highest, Some(Level::Navigate));
        assert_eq!(limit.sets, Some(Vec::new()));

        // It gives: not after a later no of the user's, and not where the
        // page showed something else.
        let older = gate.clicked();
        assert!(gate.add_rule(&mimir_core::access::Allows::Tool("focus_pane".to_owned())));
        let rule = gate.rules()[0].id.clone();
        gate.remove_rule(&rule);
        assert!(!gate.lift_kept_limit(older, &limit), "{vault:?}");
        let mut other = limit.clone();
        other.highest = Some(Level::Write);
        assert!(!gate.lift_kept_limit(gate.clicked(), &other), "{vault:?}");
        assert_eq!(gate.kept_limits(), listed, "{vault:?}");

        assert!(gate.lift_kept_limit(gate.clicked(), &limit), "{vault:?}");
        assert!(setup.said().contains(&LIMITS_LIFTED));
        assert!(gate.kept_limits().is_empty());
        let gate = setup.restart_whole();
        assert_eq!(gate.kept_limits().len(), 1, "the other one stays");
        show(&gate, 2, Some(PROFILE), ON_HOST);
        show(&gate, 3, Some(PROFILE), "mimir-other");
        assert_eq!(gate.pane_level(2), Level::Run, "{vault:?}");
        // By its profile, which counts. Where a vault ended, what gives a
        // right holds for the run it was given in, and no longer.
        let by_profile = vault != Vault::Ended;
        assert_eq!(set_is_on(&gate, 2, REVIEW), by_profile, "{vault:?}");
        assert_eq!(gate.pane_level(3), Level::Navigate, "{vault:?}");
        assert!(!set_is_on(&gate, 3, REVIEW), "{vault:?}");
        assert_eq!(setup.live(PANE_LEVEL_KIND).len(), 1, "{vault:?}");
        assert_eq!(setup.live(PANE_SETS_KIND).len(), 1, "{vault:?}");
    }
}

/// Two choices stand for a session, and the vault does not seal the empty one
/// that is to take their place.
///
/// Fails if `Gate::lower_pane_sets` ends the two although the empty one does
/// not count.
#[test]
fn two_choices_stay_where_the_empty_one_gets_no_seal() {
    let setup = Setup::new(Vault::Open);
    agent_host(&setup);
    let gate = setup.start_without_session();
    show(&gate, 2, Some(PROFILE), ON_HOST);
    let own = gate.add_set(gate.clicked(), "own").expect("a set");
    assert!(gate.set_pane_set_unticketed(2, &own, true));
    let id = setup.live(PANE_SETS_KIND).remove(0);
    let said = setup.on_disk(PANE_SETS_KIND, &id).unwrap();
    setup.plant(PANE_SETS_KIND, PLANTED, &said);

    setup.place.set_refuse_writes(true);
    gate.set_pane_set_unticketed(2, &own, false);
    setup.place.set_refuse_writes(false);
    let live = setup.live(PANE_SETS_KIND);
    assert!(live.contains(&id) && live.iter().any(|known| known == PLANTED));
    assert!(!set_is_on(&gate, 2, &own));
}
