//! What the user restricted where the vault cannot keep it (`docs/SPEC.md`,
//! "Das Register neben dem Tresor"; decided on 27 December 2026): lowered
//! while it is locked, and since it ended. Nothing here may come back higher
//! than the user chose, whatever became of the files.

mod takings;

use mimir_core::access::{Gate, PaneSession, SealedKind, PANE_LEVEL_KIND};
use mimir_core::limits::register::{Kept, Register, LIMITS_NAME};
use mimir_core::limits::{Place, Shown, Take};
use mimir_core::seal::{Seals, BESIDE_KIND, HELD_KIND, PROFILE_KIND};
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
    let harms: [(&str, Harm); 5] = [
        ("without its note", |setup| wipe(setup, HELD_KIND)),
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

/// Another window over the same vault and the same files, with pane 1 in the
/// same session.
fn window(setup: &Setup) -> (Seals, Gate) {
    let seals = Seals::new(setup.place.clone());
    let gate = setup.start_without_session();
    gate.use_seals(seals.clone());
    show(&gate, 1, takings::SESSION);
    show(&gate, 2, "pane-2");
    (seals, gate)
}

/// Review of `0ff8ebee`, H1. Fails if a register that does not read holds
/// only until the vault locks: "nothing was read" is not "there is nothing".
#[test]
fn a_register_that_does_not_read_holds_on_when_the_vault_locks_and_when_it_ends() {
    for ends in [false, true] {
        let (mut setup, gate) = at_write(true);
        drop(gate);
        setup.place.put_raw(LIMITS_NAME, b"nonsense");
        let gate = restart(&mut setup);
        gate.settle_seals();
        let levels = |gate: &Gate| (gate.pane_level(1), gate.pane_level(2));
        let strictest = (Level::Read, Level::Read);
        assert_eq!(levels(&gate), strictest);
        setup.place.lock();
        assert_eq!(levels(&gate), strictest, "locked");
        if ends {
            end_vault(&setup);
            setup.vault = Vault::Ended;
            assert_eq!(levels(&gate), strictest, "ended");
        }
        let gate = restart(&mut setup);
        assert_eq!(levels(&gate), strictest, "restarted, ended: {ends}");
    }
}

/// The same review, H2. Fails if a window goes by the copy it read before
/// another one lowered a level, open or locked.
#[test]
fn a_level_lowered_in_another_window_holds_in_this_one_at_once() {
    let (setup, gate) = at_write(true);
    let (_, other) = window(&setup);
    assert_eq!(gate.pane_level(1), Level::Write);
    assert!(other.set_pane_level_unticketed(1, Level::Read));
    assert_eq!(gate.pane_level(1), Level::Read);
    // Locked here, it cannot read what changed: the strictest.
    show(&gate, 2, "pane-2");
    assert_eq!(gate.pane_level(2), Level::Run);
    setup.place.lock();
    assert_eq!(gate.pane_level(2), Level::Run, "nothing changed");
    setup.place.unlock();
    assert!(other.set_pane_level_unticketed(1, Level::Navigate));
    setup.place.lock();
    assert_eq!(gate.pane_level(2), Level::Read);
    setup.place.unlock();
    assert_eq!(gate.pane_level(2), Level::Run);
    assert_eq!(gate.pane_level(1), Level::Navigate);
}

/// The same, for good: the window with the older copy ends the vault.
#[test]
fn the_end_of_the_vault_leaves_what_another_window_lowered() {
    for locked in [false, true] {
        let (mut setup, gate) = at_write(true);
        assert_eq!(gate.pane_level(1), Level::Write);
        let (_, other) = window(&setup);
        assert!(other.set_pane_level_unticketed(1, Level::Read));
        if locked {
            setup.place.lock();
        }
        end_vault(&setup);
        setup.vault = Vault::Ended;
        assert_eq!(gate.pane_level(1), Level::Read, "locked: {locked}");
        let gate = restart(&mut setup);
        assert_eq!(gate.pane_level(1), Level::Read, "locked: {locked}");
    }
}

/// The same review, M1. Somebody edits the one file and leaves its number.
/// Fails if a file is believed that the note beside it does not vouch for.
#[test]
fn an_edited_register_beside_the_vault_lifts_nothing() {
    let (mut setup, gate) = at_write(true);
    assert!(gate.set_pane_level_unticketed(1, Level::Navigate));
    let first = gate;
    end_vault(&setup);
    setup.vault = Vault::Ended;
    let (id, mut value) = beside(&setup, BESIDE_KIND);
    value["sessions"] = json!([]);
    setup.plant(BESIDE_KIND, &id, &value);
    wipe(&setup, PANE_LEVEL_KIND);
    assert_eq!(first.pane_level(1), Level::Navigate, "this run knows it");
    let gate = restart(&mut setup);
    assert_eq!(gate.pane_level(1), Level::Read);
    assert!(gate.limits_lost());
    // A new vault takes over no more than that.
    setup.place.unlock();
    setup.vault = Vault::Open;
    gate.settle_seals();
    assert_eq!(gate.pane_level(1), Level::Read);
    assert_eq!(restart(&mut setup).pane_level(1), Level::Read);
}

/// The same review, M2. Fails if a file nobody of Mimir's wrote gets into the
/// register of the vault: it could fill it, or set everything to "lost" for
/// good.
#[test]
fn a_planted_register_never_gets_into_the_one_of_the_vault() {
    let sessions: Vec<Value> = (0..mimir_core::limits::MAX_SESSIONS)
        .map(|number| json!({"session": format!("full-{number}"), "highest": 1}))
        .collect();
    let register = |rebuilt: bool, sessions: Value| json!({"v": 1, "revision": 9, "takes": 9, "rebuilt": rebuilt, "sessions": sessions});
    let one = json!([{"session": "one-more", "highest": 1}]);
    for planted in [
        register(false, json!(sessions)),
        register(false, one),
        register(true, json!([])),
    ] {
        let (mut setup, gate) = at_write(true);
        let before = in_vault(&setup);
        // With a true note as well: the worst that can be done.
        setup.place.lock();
        assert!(gate.set_pane_level_unticketed(1, Level::Navigate));
        setup.place.unlock();
        let (id, _) = beside(&setup, BESIDE_KIND);
        let (note, mut said) = beside(&setup, HELD_KIND);
        setup.plant(BESIDE_KIND, &id, &planted);
        said["entry"] = json!(format!("9 {}", digest_of(&planted)));
        setup.plant(HELD_KIND, &note, &said);
        wipe(&setup, PANE_LEVEL_KIND);
        let gate = restart(&mut setup);
        gate.settle_seals();
        assert_eq!(in_vault(&setup), before, "{planted}");
        // It restricts, beside.
        let strict = if planted["rebuilt"] == true {
            Level::Read
        } else {
            Level::Run
        };
        assert_eq!(gate.pane_level(2), strict);
    }
}

fn digest_of(value: &Value) -> String {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(value.to_string().as_bytes());
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn in_vault(setup: &Setup) -> mimir_core::limits::Limits {
    match Register::new(setup.place.clone()).read(true) {
        Kept::Is(limits) => limits,
        other => panic!("a register that reads: {other:?}"),
    }
}

/// The same review, M2: a level there is no room for in the vault. Fails if
/// its note is all that keeps it.
#[test]
fn a_level_a_full_register_does_not_take_is_kept_beside_it() {
    let (mut setup, gate) = at_write(true);
    let other = Register::new(setup.place.clone());
    for number in 0..mimir_core::limits::MAX_SESSIONS - 1 {
        let shown = Shown {
            place: Place {
                profile: None,
                session: format!("full-{number}"),
            },
            made: None,
            ours: false,
            by_profile: std::collections::BTreeSet::new(),
        };
        other.take(&Take::AtMost(shown, Level::Read)).unwrap();
    }
    show(&gate, 2, "pane-2");
    assert!(gate.set_pane_level_unticketed(2, Level::Navigate));
    wipe(&setup, PANE_LEVEL_KIND);
    let gate = restart(&mut setup);
    gate.settle_seals();
    assert_eq!(gate.pane_level(2), Level::Navigate);
    // And it can be raised again.
    assert!(gate.set_pane_level_unticketed(2, Level::Run));
    assert_eq!(restart(&mut setup).pane_level(2), Level::Run);
}

/// The same review, L1. The draft for the end of a vault that did not end is
/// there for a moment. Fails if another window goes by it, or takes it in.
#[test]
fn a_draft_for_the_end_says_nothing_while_there_is_a_vault() {
    let (mut setup, gate) = at_write(true);
    drop(gate);
    setup.place.lock();
    let gate = restart(&mut setup);
    // Never open in this run: the draft is the strictest.
    assert!(setup.seals.note_end(&setup.store));
    setup.place.unlock();
    let (_, other) = window(&setup);
    other.settle_seals();
    assert_eq!(other.pane_level(1), Level::Write);
    assert_eq!(other.pane_level(2), Level::Run);
    setup.seals.end_not_done();
    assert_eq!(gate.pane_level(2), Level::Run);
    // One that stays because Mimir broke off counts once the vault is gone.
    assert!(setup.seals.note_end(&setup.store));
    setup.place.remove();
    setup.vault = Vault::Ended;
    let gate = restart(&mut setup);
    assert_eq!(gate.pane_level(1), Level::Write);
    // Also between the set-up of the next vault and its first settling.
    setup.place.unlock();
    assert_eq!(gate.pane_level(1), Level::Write);
    setup.place.remove();
    setup.seals.vault_ended();
    let gate = restart(&mut setup);
    assert!(gate.set_pane_level_unticketed(1, Level::Run));
    assert_eq!(restart(&mut setup).pane_level(1), Level::Run);
}

/// The same review, L4: the vault is gone, and the disk takes nothing. Fails
/// if a level is raised for this run although that could not be written.
#[test]
fn a_raise_that_cannot_be_written_beside_the_vault_is_none() {
    use std::os::unix::fs::PermissionsExt;

    let (setup, gate) = at_write(true);
    assert!(gate.set_pane_level_unticketed(1, Level::Navigate));
    end_vault(&setup);
    let raised = |closed: &[&str]| {
        let mode = |mode| {
            for kind in closed {
                let place = setup.directory.path().join(kind);
                std::fs::set_permissions(place, std::fs::Permissions::from_mode(mode)).unwrap();
            }
        };
        mode(0o500);
        let raised = gate.set_pane_level_unticketed(1, Level::Run);
        let now = gate.pane_level(1);
        mode(0o700);
        (raised, now, gate.pane_level(1))
    };
    let held = (false, Level::Navigate, Level::Navigate);
    assert_eq!(raised(&[BESIDE_KIND]), held);
    assert_eq!(raised(&[BESIDE_KIND, HELD_KIND]), held);
    assert!(gate.set_pane_level_unticketed(1, Level::Run));
}

/// The same review, M3. Fails if a loss is said nowhere, or at every look.
#[test]
fn a_loss_is_found_once_and_shown_until_it_is_over() {
    let (mut setup, gate) = at_write(true);
    setup.place.lock();
    assert!(gate.set_pane_level_unticketed(1, Level::Read));
    assert!(!setup.seals.take_limits_lost());
    assert!(!gate.limits_lost());
    wipe(&setup, BESIDE_KIND);
    let gate = restart(&mut setup);
    assert!(gate.limits_lost());
    assert!(setup.seals.take_limits_lost());
    assert!(!setup.seals.take_limits_lost(), "once");
    setup.seals.give_back_limits_lost();
    assert!(setup.seals.take_limits_lost(), "the log took nothing");
    setup.place.unlock();
    gate.settle_seals();
    assert!(gate.limits_lost(), "until the user raised what they want");
}

/// What tells a window that another one wrote the register, over two real
/// vaults on one directory. Fails if a write of the other one, or a file that
/// is taken away, cannot be told, also while this one is locked.
#[test]
fn a_real_vault_tells_that_another_window_wrote_a_secret() {
    use mimir_core::seal::{SealVault, VaultSeals};
    use mimir_core::secrets::{Secret, Vault};
    use std::sync::Arc;

    let place = tempfile::tempdir().unwrap();
    let master = Secret::new(b"correct horse battery".to_vec());
    let ours = Arc::new(Vault::open(&place.path().join("vault")));
    ours.set_up(&master).unwrap();
    let theirs = Arc::new(Vault::open(&place.path().join("vault")));
    theirs.unlock(&master).unwrap();
    let (here, there) = (VaultSeals::new(ours.clone()), VaultSeals::new(theirs));
    assert_eq!(here.stamp(LIMITS_NAME), None);
    here.put(LIMITS_NAME, b"one").unwrap();
    let first = here.stamp(LIMITS_NAME);
    assert!(first.is_some());
    there.put("mimir-log-ends", b"another secret").unwrap();
    assert_eq!(here.stamp(LIMITS_NAME), first, "not this one");
    ours.lock();
    assert_eq!(here.stamp(LIMITS_NAME), first, "locked");
    there.put(LIMITS_NAME, b"two").unwrap();
    let second = here.stamp(LIMITS_NAME);
    assert!(second.is_some() && second != first);
}

/// A "no" the disk does not take, with the note of it there and the file not.
/// Fails if the older file is believed, in this run or in the next one.
#[test]
fn a_no_that_did_not_reach_the_file_is_not_forgotten() {
    use std::os::unix::fs::PermissionsExt;

    let (mut setup, gate) = at_write(true);
    end_vault(&setup);
    setup.vault = Vault::Ended;
    let place = setup.directory.path().join(BESIDE_KIND);
    let mode = |mode| std::fs::set_permissions(&place, std::fs::Permissions::from_mode(mode));
    mode(0o500).unwrap();
    let _ = gate.set_pane_level_unticketed(1, Level::Read);
    mode(0o700).unwrap();
    wipe(&setup, PANE_LEVEL_KIND);
    assert_eq!(gate.pane_level(1), Level::Read);
    assert_eq!(restart(&mut setup).pane_level(1), Level::Read);
}

/// Review of `0ff8ebee`, L3. Two windows without a vault; the older one wrote
/// more often. Fails if the numbers of the writes start anew with a run: the
/// older window took its own memory for the latest.
#[test]
fn the_latest_write_beside_the_vault_counts_whoever_made_it() {
    let (mut setup, gate) = at_write(true);
    end_vault(&setup);
    setup.vault = Vault::Ended;
    for highest in [Level::Navigate, Level::Write, Level::Navigate, Level::Write] {
        assert!(gate.set_pane_level_unticketed(1, highest));
    }
    let next = restart(&mut setup);
    assert!(next.set_pane_level_unticketed(1, Level::Read));
    wipe(&setup, PANE_LEVEL_KIND);
    assert_eq!(gate.pane_level(1), Level::Read);
}

/// The seals were read in this run and the register never was: that is not
/// "there is none" (finding H1). Fails if it is taken for that.
#[test]
fn a_register_nobody_asked_for_is_not_one_that_does_not_exist() {
    let (mut setup, gate) = at_write(true);
    drop(gate);
    let gate = restart(&mut setup);
    let _ = setup.seals.reading();
    setup.place.lock();
    assert_eq!(gate.pane_level(1), Level::Read);
    end_vault(&setup);
    setup.vault = Vault::Ended;
    assert_eq!(gate.pane_level(1), Level::Read);
    assert_eq!(restart(&mut setup).pane_level(1), Level::Read);
}
