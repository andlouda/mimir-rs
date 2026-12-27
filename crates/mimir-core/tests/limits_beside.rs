//! What the user restricted where the vault cannot keep it (`docs/SPEC.md`,
//! "Das Register neben dem Tresor"; decided on 27 December 2026): lowered
//! while it is locked, and since it ended. Nothing here may come back higher
//! than the user chose, whatever became of the files.

mod takings;

use mimir_core::access::{Gate, PaneSession, SealedKind, PANE_LEVEL_KIND};
use mimir_core::limits::register::{Kept, Register, LIMITS_NAME};
use mimir_core::seal::{BESIDE_KIND, HELD_KIND, PROFILE_KIND};
use mimir_core::sets::{PANE_SETS_KIND, REVIEW};
use mimir_proto::control::Level;
use mimir_proto::ssh::{SshProfile, SshPurpose};
use serde_json::{json, Value};

use takings::{set_is_on, Setup, Vault, MADE};

fn show(gate: &Gate, pane: u64, session: &str) {
    gate.set_pane_session(
        pane,
        PaneSession {
            profile: None,
            session: session.to_owned(),
            created: MADE,
        },
    );
}

/// An open vault, with a register or without, and pane 1 at level 3.
fn at_write(register: bool) -> (Setup, Gate) {
    let setup = Setup::new(Vault::Open);
    let gate = setup.start();
    if register {
        gate.settle_seals();
    }
    assert!(gate.set_pane_level_unticketed(1, Level::Write));
    (setup, gate)
}

/// The next run, with pane 1 in its session and pane 2 in another old one.
fn restart(setup: &mut Setup) -> Gate {
    let gate = setup.restart_whole();
    show(&gate, 1, takings::SESSION);
    show(&gate, 2, "pane-2");
    gate
}

fn wipe(setup: &Setup, kind: &str) {
    let _ = std::fs::remove_dir_all(setup.directory.path().join(kind));
}

/// The one live entry of a kind that is about the register beside the vault.
fn beside(setup: &Setup, kind: &str) -> (String, Value) {
    let mut found: Vec<(String, Value)> = setup
        .live(kind)
        .into_iter()
        .map(|id| (id.clone(), setup.on_disk(kind, &id).unwrap()))
        .filter(|(_, value)| kind != HELD_KIND || value["kind"] == "limits")
        .collect();
    assert_eq!(found.len(), 1, "{kind}: {found:?}");
    found.remove(0)
}

/// Decision 1. Fails if a level lowered while the vault was locked hangs on
/// one file: whoever took it away, or put the old one back, had the old level
/// after a restart.
#[test]
fn a_level_lowered_while_locked_survives_a_restart_without_its_file() {
    for register in [false, true] {
        for harm in ["whole", "gone", "put back"] {
            let case = format!("register: {register}, {harm}");
            let (mut setup, gate) = at_write(register);
            let before: Vec<(String, Value)> = setup
                .live(PANE_LEVEL_KIND)
                .into_iter()
                .map(|id| (id.clone(), setup.on_disk(PANE_LEVEL_KIND, &id).unwrap()))
                .collect();
            setup.place.lock();
            assert!(gate.set_pane_level_unticketed(1, Level::Read));
            drop(gate);
            if harm != "whole" {
                wipe(&setup, PANE_LEVEL_KIND);
            }
            if harm == "put back" {
                for (id, value) in &before {
                    setup.plant(PANE_LEVEL_KIND, id, value);
                }
            }
            let gate = restart(&mut setup);
            assert_eq!(gate.pane_level(1), Level::Read, "{case}: locked");
            setup.place.unlock();
            assert_eq!(gate.pane_level(1), Level::Read, "{case}: opened");
            gate.settle_seals();
            assert_eq!(gate.pane_level(1), Level::Read, "{case}: settled");
            assert_eq!(gate.pane_level(2), Level::Run, "{case}: the other one");
            assert!(setup.live(BESIDE_KIND).is_empty(), "{case}: taken in");
            let gate = restart(&mut setup);
            assert_eq!(gate.pane_level(1), Level::Read, "{case}: for good");
            // And the user can raise it, once.
            assert!(gate.set_pane_level_unticketed(1, Level::Run), "{case}");
            assert_eq!(restart(&mut setup).pane_level(1), Level::Run, "{case}");
        }
    }
}

/// Decision 1, "a missing or replaced file means the strictest level". Fails
/// if the register beside the vault is read as empty where the note says that
/// there has to be one.
#[test]
fn a_register_beside_the_vault_that_is_missing_or_replaced_is_the_strictest() {
    type Harm = fn(&Setup);
    let harms: [(&str, Harm); 4] = [
        ("missing", |setup| wipe(setup, BESIDE_KIND)),
        ("no register", |setup| {
            let (id, _) = beside(setup, BESIDE_KIND);
            setup.plant(BESIDE_KIND, &id, &json!({"v": 1}));
        }),
        ("older", |setup| {
            let (id, mut value) = beside(setup, BESIDE_KIND);
            value["revision"] = json!(1);
            value["sessions"] = json!([]);
            setup.plant(BESIDE_KIND, &id, &value);
        }),
        ("the note replaced", |setup| {
            let (id, _) = beside(setup, HELD_KIND);
            setup.plant(HELD_KIND, &id, &json!({"kind": "limits", "entry": "x"}));
        }),
    ];
    for (case, harm) in harms {
        let (mut setup, gate) = at_write(true);
        setup.place.lock();
        assert!(gate.set_pane_level_unticketed(1, Level::Navigate));
        drop(gate);
        wipe(&setup, PANE_LEVEL_KIND);
        harm(&setup);
        let gate = restart(&mut setup);
        setup.place.unlock();
        for when in ["opened", "settled", "restarted"] {
            assert_eq!(gate.pane_level(1), Level::Read, "{case}, {when}");
            assert_eq!(gate.pane_level(2), Level::Read, "{case}, {when}");
            if when == "opened" {
                gate.settle_seals();
            }
        }
        let gate = restart(&mut setup);
        assert_eq!(gate.pane_level(1), Level::Read, "{case}: for good");
        // Until the user raises one by a click, and that one alone.
        assert!(gate.set_pane_level_unticketed(1, Level::Write), "{case}");
        let gate = restart(&mut setup);
        assert_eq!(gate.pane_level(1), Level::Write, "{case}");
        assert_eq!(gate.pane_level(2), Level::Read, "{case}");
    }
}

/// Every file goes while Mimir runs. Fails if this run believes the disk over
/// what it wrote itself.
#[test]
fn the_run_that_lowered_a_level_remembers_it_without_any_file() {
    let (mut setup, gate) = at_write(true);
    show(&gate, 2, "pane-2");
    setup.place.lock();
    assert!(gate.set_pane_level_unticketed(1, Level::Navigate));
    for kind in [PANE_LEVEL_KIND, BESIDE_KIND, HELD_KIND] {
        wipe(&setup, kind);
    }
    let holds = |gate: &Gate| (gate.pane_level(1), gate.pane_level(2));
    let was = (Level::Navigate, Level::Run);
    assert_eq!(holds(&gate), was);
    setup.place.unlock();
    assert_eq!(holds(&gate), was);
    gate.settle_seals();
    drop(gate);
    assert_eq!(holds(&restart(&mut setup)), was);
}

/// Lowered by a run that never saw the vault open: it cannot know that there
/// is a register. Fails if the opening makes a seal beside that one, whose
/// entry then never goes.
#[test]
fn a_level_lowered_before_the_first_opening_ends_in_the_register_alone() {
    let (mut setup, gate) = at_write(true);
    drop(gate);
    setup.place.lock();
    let gate = restart(&mut setup);
    assert!(gate.set_pane_level_unticketed(1, Level::Read));
    setup.place.unlock();
    gate.settle_seals();
    assert!(setup.live(PANE_LEVEL_KIND).is_empty());
    assert_eq!(gate.pane_level(1), Level::Read);
    assert_eq!(restart(&mut setup).pane_level(1), Level::Read);
}

/// An entry from before the register whose file is gone. Fails if the page
/// "AI" offers to take that for the user's word although they lowered the
/// level since: a yes there would lift more than the page shows.
#[test]
fn an_old_entry_is_no_proposal_once_the_register_says_something_else() {
    let (setup, gate) = at_write(false);
    gate.settle_seals();
    let id = setup.live(PANE_LEVEL_KIND).remove(0);
    setup.store.delete(PANE_LEVEL_KIND, &id).unwrap();
    let removed = |gate: &Gate| {
        let waits = gate.unconfirmed();
        let kind = SealedKind::PaneLevelRemoved;
        waits.iter().filter(|entry| entry.kind == kind).count()
    };
    assert_eq!(removed(&gate), 1, "it is what holds");
    assert!(gate.set_pane_level_unticketed(1, Level::Read));
    assert_eq!(removed(&gate), 0);
    assert_eq!(gate.pane_level(1), Level::Read);
}

/// The vault is open and refuses the write. Fails if the click holds only by
/// its note then, or by nothing after a restart without it.
#[test]
fn a_level_the_vault_refuses_is_kept_beside_it() {
    let (mut setup, gate) = at_write(true);
    setup.place.set_refuse_writes(true);
    let _ = gate.set_pane_level_unticketed(1, Level::Read);
    wipe(&setup, PANE_LEVEL_KIND);
    let gate = restart(&mut setup);
    assert_eq!(gate.pane_level(1), Level::Read);
    setup.place.set_refuse_writes(false);
    // Raised before anything was settled: what waits goes with it.
    assert!(gate.set_pane_level_unticketed(1, Level::Navigate));
    assert_eq!(gate.pane_level(1), Level::Navigate);
    assert_eq!(restart(&mut setup).pane_level(1), Level::Navigate);
}

/// The user ends the vault as the core does it.
fn end_vault(setup: &Setup) {
    assert!(setup.seals.note_end(&setup.store));
    setup.place.remove();
    setup.seals.vault_ended();
}

/// Decision 2. Fails if the end of the vault takes a level or a set that is
/// off with it, in this run or after a restart, or if a new vault does not
/// take over what was kept without one.
#[test]
fn what_was_restricted_survives_the_end_of_the_vault_and_goes_into_the_next_one() {
    let (mut setup, gate) = at_write(true);
    assert!(gate.set_pane_set_unticketed(1, REVIEW, true));
    assert!(!gate.set_pane_set_unticketed(1, REVIEW, false));
    assert!(gate.set_pane_level_unticketed(1, Level::Navigate));
    wipe(&setup, PANE_SETS_KIND);
    end_vault(&setup);
    setup.vault = Vault::Ended;
    assert_eq!(gate.pane_level(1), Level::Navigate, "in this run");
    assert_eq!(gate.pane_level(2), Level::Run);
    let gate = restart(&mut setup);
    assert_eq!(gate.pane_level(1), Level::Navigate, "in the next");
    assert_eq!(gate.pane_level(2), Level::Run);
    let choice = json!({"profile": null, "session": takings::SESSION,
        "created": MADE, "sets": [REVIEW]});
    setup.plant(PANE_SETS_KIND, takings::PLANTED, &choice);
    assert!(!set_is_on(&gate, 1, REVIEW));
    // Confirmed on the page, it is the user's own click.
    let waits = gate.unconfirmed();
    let choice = waits
        .iter()
        .find(|entry| entry.kind == SealedKind::PaneSets);
    assert!(gate.confirm(gate.clicked(), choice.expect("listed")));
    assert!(set_is_on(&gate, 1, REVIEW));

    // Without a vault the clicks go on changing it, both ways.
    assert!(gate.set_pane_level_unticketed(1, Level::Read));
    assert!(gate.set_pane_level_unticketed(2, Level::Write));
    let gate = restart(&mut setup);
    assert_eq!(gate.pane_level(1), Level::Read);
    assert!(gate.set_pane_level_unticketed(1, Level::Write));
    let gate = restart(&mut setup);
    assert_eq!(gate.pane_level(1), Level::Write);
    assert_eq!(gate.pane_level(2), Level::Write);

    // A new vault.
    setup.place.unlock();
    setup.vault = Vault::Open;
    gate.settle_seals();
    assert_eq!(gate.pane_level(1), Level::Write);
    assert!(setup.live(BESIDE_KIND).is_empty(), "taken over");
    wipe(&setup, PANE_LEVEL_KIND);
    let gate = restart(&mut setup);
    assert_eq!(gate.pane_level(1), Level::Write);
    assert!(matches!(
        Register::new(setup.place.clone()).read(true),
        Kept::Is(_)
    ));
}

/// A set the profile of a host switches on and the user switched off in one
/// session there. Fails if the profile decides again once the vault is gone.
#[test]
fn a_set_switched_off_on_a_host_stays_off_when_the_vault_ends() {
    const PROFILE: &str = "aa11aa11aa11aa11aa11aa11aa11aa11";
    let setup = Setup::new(Vault::Open);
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
    let gate = setup.start_without_session();
    for (pane, session) in [(1, "mimir-work"), (2, "mimir-other")] {
        gate.set_pane_profile(pane, PROFILE.to_owned());
        let session = PaneSession {
            profile: Some(PROFILE.to_owned()),
            session: session.to_owned(),
            created: MADE,
        };
        gate.set_pane_session(pane, session);
    }
    gate.settle_seals();
    assert!(set_is_on(&gate, 1, REVIEW));
    assert!(!gate.set_pane_set_unticketed(1, REVIEW, false));
    wipe(&setup, PANE_SETS_KIND);
    let before = setup.seals.before_end(&setup.store).unwrap();
    end_vault(&setup);
    assert!(setup.seals.end_with(&setup.store, before));
    assert!(set_is_on(&gate, 2, REVIEW), "the profile still counts");
    assert!(!set_is_on(&gate, 1, REVIEW));
}

/// Decision 2, "if they cannot be kept, everything is at the strictest". Fails
/// if the end of a vault nobody read in this run, or whose register does not
/// read, is taken for one that restricted nothing.
#[test]
fn the_end_of_a_vault_nobody_could_read_leaves_the_strictest() {
    for lost in ["never opened", "does not read"] {
        let (mut setup, gate) = at_write(true);
        drop(gate);
        if lost == "never opened" {
            setup.place.lock();
        } else {
            setup.place.put_raw(LIMITS_NAME, b"nonsense");
        }
        let gate = restart(&mut setup);
        end_vault(&setup);
        setup.vault = Vault::Ended;
        assert_eq!(gate.pane_level(1), Level::Read, "{lost}");
        assert_eq!(gate.pane_level(2), Level::Read, "{lost}");
        let gate = restart(&mut setup);
        assert_eq!(gate.pane_level(2), Level::Read, "{lost}, restarted");
        assert!(gate.set_pane_level_unticketed(2, Level::Run), "{lost}");
        let gate = restart(&mut setup);
        assert_eq!(gate.pane_level(2), Level::Run, "{lost}, raised");
        assert_eq!(gate.pane_level(1), Level::Read, "{lost}, not this one");
        // The file goes: again nobody knows anything.
        wipe(&setup, BESIDE_KIND);
        wipe(&setup, PANE_LEVEL_KIND);
        assert_eq!(restart(&mut setup).pane_level(2), Level::Read, "{lost}");
    }
}

/// Fails if the vault may end although what it restricts could be written
/// nowhere: the core asks this first and changes nothing then.
#[test]
fn a_vault_does_not_end_while_its_restrictions_cannot_be_written() {
    use std::os::unix::fs::PermissionsExt;

    let (setup, gate) = at_write(true);
    // The other note of the end can be kept.
    assert!(setup.seals.note_end(&setup.store));
    assert!(gate.set_pane_level_unticketed(1, Level::Read));
    let place = setup.directory.path().join(BESIDE_KIND);
    std::fs::create_dir_all(&place).unwrap();
    let mode = |mode| std::fs::set_permissions(&place, std::fs::Permissions::from_mode(mode));
    mode(0o500).unwrap();
    let ends = setup.seals.note_end(&setup.store);
    mode(0o700).unwrap();
    assert!(!ends);
    assert_eq!(gate.pane_level(1), Level::Read);
    assert!(setup.seals.note_end(&setup.store));
}

/// Who never had a restriction finds nothing locked after the vault.
#[test]
fn a_vault_that_restricted_nothing_leaves_nothing_behind() {
    let mut setup = Setup::new(Vault::Open);
    let gate = setup.start();
    gate.settle_seals();
    end_vault(&setup);
    setup.vault = Vault::Ended;
    assert_eq!(gate.pane_level(1), Level::Run);
    assert!(setup.live(BESIDE_KIND).is_empty());
    let gate = restart(&mut setup);
    assert_eq!(gate.pane_level(1), Level::Run);
}

/// The user mistyped the proof: the vault is still there. Fails if what was
/// written for its end stays. One nobody had opened in this run would find
/// every session at the lowest level at the next opening.
#[test]
fn an_end_that_did_not_happen_changes_nothing() {
    let (mut setup, gate) = at_write(true);
    drop(gate);
    setup.place.lock();
    let gate = restart(&mut setup);
    assert!(setup.seals.note_end(&setup.store));
    assert_eq!(setup.live(BESIDE_KIND).len(), 1);
    setup.seals.end_not_done();
    assert!(setup.live(BESIDE_KIND).is_empty());
    setup.place.unlock();
    gate.settle_seals();
    assert_eq!(gate.pane_level(1), Level::Write);
    assert_eq!(gate.pane_level(2), Level::Run);
    // What waited there before goes on waiting.
    setup.place.lock();
    assert!(gate.set_pane_level_unticketed(1, Level::Read));
    assert!(setup.seals.note_end(&setup.store));
    setup.seals.end_not_done();
    wipe(&setup, PANE_LEVEL_KIND);
    let gate = restart(&mut setup);
    setup.place.unlock();
    assert_eq!(gate.pane_level(1), Level::Read);
    assert_eq!(gate.pane_level(2), Level::Run);
}

/// A raise the register does not take, or whose note cannot go, over a note
/// and a register that say different things. Fails if anything lower goes
/// although the raise did not happen.
#[test]
fn a_raise_that_fails_leaves_the_lower_of_the_two() {
    use std::os::unix::fs::PermissionsExt;

    let note =
        |highest: u8| json!({"profile": null, "session": takings::SESSION, "highest": highest});
    // The vault refuses the write: the note is the lower one and stays.
    let (setup, gate) = at_write(true);
    setup.plant(PANE_LEVEL_KIND, takings::PLANTED, &note(1));
    setup.place.set_refuse_writes(true);
    assert!(!gate.set_pane_level_unticketed(1, Level::Run));
    assert_eq!(gate.pane_level(1), Level::Read);
    assert_eq!(setup.live(PANE_LEVEL_KIND), [takings::PLANTED]);

    // The note cannot go, and the register is the lower one.
    let (setup, gate) = at_write(true);
    assert!(gate.set_pane_level_unticketed(1, Level::Navigate));
    setup.plant(PANE_LEVEL_KIND, takings::PLANTED, &note(3));
    let place = setup.directory.path().join(PANE_LEVEL_KIND);
    let mode = |mode| std::fs::set_permissions(&place, std::fs::Permissions::from_mode(mode));
    mode(0o500).unwrap();
    assert!(!gate.set_pane_level_unticketed(1, Level::Run));
    mode(0o700).unwrap();
    assert_eq!(gate.pane_level(1), Level::Navigate);
}
