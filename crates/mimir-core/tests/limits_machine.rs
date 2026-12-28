//! What the user takes away on this machine as a whole (`docs/SPEC.md`, "Der
//! ganze Rechner im Register"): a level switched off by hand and the standing
//! approvals, through every state of the vault and a real restart. The steps of
//! somebody who can write the user's files are in `limits_table.rs`.

mod takings;

use std::os::unix::fs::PermissionsExt;

use mimir_core::access::Gate;
use mimir_core::limits::register::{Kept, Register, LIMITS_NAME};
use mimir_core::limits::{machine_levels, MachineItem, Standing};
use mimir_core::seal::{HowKept, Seals, BESIDE_KIND, HELD_KIND};
use mimir_proto::control::Level;
use serde_json::json;
use takings::{Setup, Vault, EVERY_VAULT};

const LEVEL_4: MachineItem = MachineItem::Level(Level::Run);
const LEVEL_2: MachineItem = MachineItem::Level(Level::Navigate);

fn taken(gate: &Gate) -> Vec<MachineItem> {
    let now = gate.machine_in_force();
    let all = MachineItem::ALL.into_iter();
    all.filter(|item| now.is_taken(*item)).collect()
}

fn count(gate: &Gate, item: MachineItem) -> u64 {
    gate.machine_in_force().taken[item.at()]
}

fn give(gate: &Gate, items: &[MachineItem]) -> bool {
    gate.give_on_machine_unticketed(items, gate.clicked())
}

fn settled(setup: &Setup) -> Gate {
    let gate = setup.start();
    if matches!(setup.vault, Vault::Open | Vault::Locked) {
        gate.settle_seals();
    }
    gate
}

/// Everything there is where nothing was read, or nothing is known.
fn strictest() -> Vec<MachineItem> {
    let all = MachineItem::ALL.into_iter();
    all.filter(|item| *item != MachineItem::Level(Level::Read))
        .collect()
}

/// Fails for a state of the vault in which a taking is refused, is forgotten by
/// a restart, or cannot be given back; and if one item takes another along.
#[test]
fn what_is_taken_stays_taken_until_the_user_gives_it_back() {
    for vault in EVERY_VAULT {
        let mut setup = Setup::new(vault);
        let gate = settled(&setup);
        assert_eq!(taken(&gate), [], "{vault:?}: nothing was ever taken");
        setup.lock_if_locked();
        let kept = gate.take_on_machine(&[LEVEL_4, MachineItem::Standing]);
        let wanted = match vault {
            Vault::Open => HowKept::Sealed,
            Vault::Locked | Vault::Absent | Vault::Ended => HowKept::Noted,
        };
        assert_eq!(kept, wanted, "{vault:?}");
        let both = [LEVEL_4, MachineItem::Standing];
        assert_eq!(taken(&gate), both, "{vault:?}: at once");
        assert!(!setup.seals.limits_not_kept(), "{vault:?}");
        drop(gate);

        let gate = setup.restart_whole();
        if vault == Vault::Locked {
            assert_eq!(taken(&gate), strictest(), "locked since the start");
            assert!(!give(&gate, &[LEVEL_4]), "nothing is given while locked");
        }
        setup.open_again();
        assert_eq!(taken(&gate), both, "{vault:?}: restarted");
        gate.settle_seals();
        assert_eq!(taken(&gate), both, "{vault:?}: settled");

        assert!(give(&gate, &[LEVEL_4]), "{vault:?}");
        assert_eq!(
            taken(&gate),
            [MachineItem::Standing],
            "{vault:?}: that alone"
        );
        let gate = setup.restart_whole();
        assert_eq!(taken(&gate), [MachineItem::Standing], "{vault:?}: for good");
        assert!(give(&gate, &[MachineItem::Standing]), "{vault:?}");
        assert_eq!(taken(&setup.restart_whole()), [], "{vault:?}");
        assert!(
            !setup.seals.take_limits_lost(),
            "{vault:?}: nothing was lost"
        );
    }
}

/// A yes that waits loses against a taking since, in this window and in another
/// one. Fails if `Gate::give_on_machine` does not ask `Gate::gives`.
#[test]
fn an_older_yes_gives_nothing_back() {
    let setup = Setup::new(Vault::Open);
    let gate = settled(&setup);
    gate.take_on_machine(&[LEVEL_4]);
    let older = gate.clicked();
    gate.take_on_machine(&[LEVEL_2]);
    assert!(!gate.give_on_machine_unticketed(&[LEVEL_4], older));

    let place = setup.place.another_window();
    place.unlock();
    let other = setup.start();
    other.use_seals(Seals::new(place));
    let older = gate.clicked();
    other.take_on_machine(&[MachineItem::Standing]);
    assert!(!gate.give_on_machine_unticketed(&[LEVEL_4], older));
    assert_eq!(taken(&gate), [LEVEL_2, LEVEL_4, MachineItem::Standing]);
    assert!(give(&gate, &[LEVEL_4]), "seen by now");
    assert_eq!(taken(&other), [LEVEL_2, MachineItem::Standing]);
}

/// Taken in one window and given back there: another one that looks only now
/// sees by the count that something happened. Fails if the count is lost on the
/// way from beside the vault into it, out of it at its end, or into the next.
#[test]
fn a_count_only_grows_wherever_it_is_kept() {
    let mut setup = Setup::new(Vault::Locked);
    let gate = settled(&setup);
    let mut last = count(&gate, LEVEL_4);
    let mut grows = |gate: &Gate, when: &str| {
        let now = count(gate, LEVEL_4);
        assert!(now > last, "{when}: {now}, after {last}");
        last = now;
    };
    gate.take_on_machine(&[LEVEL_4]);
    grows(&gate, "in the vault");
    assert!(give(&gate, &[LEVEL_4]));
    setup.place.lock();
    gate.take_on_machine(&[LEVEL_4]);
    grows(&gate, "beside it");
    setup.place.unlock();
    gate.settle_seals();
    let absorbed = count(&gate, LEVEL_4);
    assert!(setup.live(BESIDE_KIND).is_empty());
    assert!(give(&gate, &[LEVEL_4]));
    assert_eq!(count(&gate, LEVEL_4), absorbed, "a gift counts nothing");
    gate.take_on_machine(&[LEVEL_4]);
    grows(&gate, "taken in, given and taken");
    assert!(give(&gate, &[LEVEL_4]));

    assert!(setup.seals.note_end(&setup.store));
    setup.place.remove();
    setup.seals.vault_ended();
    setup.vault = Vault::Ended;
    let gate = setup.restart_whole();
    assert_eq!(taken(&gate), []);
    gate.take_on_machine(&[LEVEL_4]);
    grows(&gate, "without a vault");
    setup.place.unlock();
    setup.vault = Vault::Open;
    gate.settle_seals();
    assert!(give(&gate, &[LEVEL_4]));
    gate.take_on_machine(&[LEVEL_4]);
    grows(&gate, "in the next vault");
}

/// A register from before says nothing of it, and nothing is taken; the one of
/// a Mimir that wrote nonsense there does not read. Fails if a missing part is
/// a loss, or if a count nobody reaches gets into the arithmetic.
#[test]
fn a_register_from_before_has_nothing_taken_and_one_with_nonsense_does_not_read() {
    let kept = |machine: serde_json::Value| {
        let setup = Setup::new(Vault::Open);
        let _ = settled(&setup);
        let bytes = setup.place.get_raw(LIMITS_NAME).unwrap();
        let mut value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert!(value.get("machine").is_none(), "as a Mimir before wrote it");
        if !machine.is_null() {
            value["machine"] = machine;
        }
        setup
            .place
            .put_raw(LIMITS_NAME, value.to_string().as_bytes());
        Register::new(setup.place.clone()).read(true)
    };
    let Kept::Is(before) = kept(json!(null)) else {
        panic!("it reads");
    };
    assert!(machine_levels(Some(&before), &[]).run);
    let one = json!([{"level": 4, "taken": true, "takings": 1}]);
    assert!(matches!(kept(one), Kept::Is(_)));
    for nonsense in [
        json!([{"level": 5, "taken": true, "takings": 1}]),
        json!([{"level": 4, "taken": true, "takings": u64::MAX}]),
        json!([{"level": 4, "takings": 1}, {"level": 4, "takings": 2}]),
        json!([{"what": "level 4", "takings": 1}]),
    ] {
        assert_eq!(kept(nonsense.clone()), Kept::Unreadable, "{nonsense}");
    }
}

/// Somebody writes the pair beside the vault anew, whole and fitting, with the
/// highest count that reads. It holds there, never gets into the register of
/// the vault, and stops no later click. Fails if `Seals::limits_absorb` takes
/// what this run did not take itself.
#[test]
fn a_planted_item_holds_beside_the_vault_and_never_gets_into_it() {
    let mut setup = Setup::new(Vault::Open);
    let gate = settled(&setup);
    drop(gate);
    let planted = json!({"v": 1, "revision": 1, "takes": 0, "rebuilt": false,
        "sessions": [], "machine": [{"level": 4, "taken": true, "takings": 1_u64 << 52}]});
    setup.plant(BESIDE_KIND, "11a1750be51de07e11a1750be51de07e", &planted);
    let note = json!({"kind": "limits", "entry": format!("9 {}", digest_of(&planted))});
    setup.plant(HELD_KIND, "11a1750be51de07e11a1750be51de07f", &note);
    let gate = setup.restart_whole();
    gate.settle_seals();
    assert_eq!(taken(&gate), [LEVEL_4], "beside");
    let Kept::Is(in_vault) = Register::new(setup.place.clone()).read(true) else {
        panic!("it reads");
    };
    assert!(machine_levels(Some(&in_vault), &[]).run, "not in the vault");
    assert!(give(&gate, &[LEVEL_4]));
    assert_eq!(gate.take_on_machine(&[LEVEL_4]), HowKept::Sealed);
    assert_eq!(taken(&setup.restart_whole()), [LEVEL_4]);
}

fn digest_of(value: &serde_json::Value) -> String {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(value.to_string().as_bytes());
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// The file beside the vault goes. Fails if what was taken counts as given, if
/// level 1 goes with the rest, or if the user cannot give each back.
#[test]
fn after_a_loss_level_1_alone_is_left_and_each_is_given_back_by_itself() {
    let mut setup = Setup::new(Vault::Absent);
    let gate = settled(&setup);
    gate.take_on_machine(&[LEVEL_2]);
    let before = count(&gate, LEVEL_2);
    drop(gate);
    let _ = std::fs::remove_dir_all(setup.directory.path().join(BESIDE_KIND));
    let gate = setup.restart_whole();
    assert_eq!(taken(&gate), strictest());
    assert!(setup.seals.take_limits_lost());
    assert!(!setup.seals.take_limits_lost(), "once");
    assert!(
        count(&gate, LEVEL_2) > before,
        "nobody knows how many there were"
    );
    for (given, item) in strictest().into_iter().enumerate() {
        assert_eq!(taken(&gate).len(), strictest().len() - given);
        assert!(give(&gate, &[item]));
    }
    let gate = setup.restart_whole();
    assert_eq!(taken(&gate), []);
    assert_eq!(gate.machine_in_force().standing, Standing::Counts);
}

/// Neither the vault nor the disk takes it. Fails if it is not in force, if it
/// is called kept, if the window is not told, or if it is not written once
/// something can be.
#[test]
fn what_cannot_be_written_holds_in_this_run_and_is_tried_again() {
    for vault in [Vault::Open, Vault::Absent] {
        let mut setup = Setup::new(vault);
        let gate = settled(&setup);
        let _ = setup.seals.take_limits_lost();
        let places = [BESIDE_KIND, HELD_KIND].map(|kind| setup.directory.path().join(kind));
        let mode = |mode| {
            for place in &places {
                std::fs::create_dir_all(place).unwrap();
                std::fs::set_permissions(place, std::fs::Permissions::from_mode(mode)).unwrap();
            }
        };
        mode(0o500);
        setup.place.set_refuse_writes(true);
        let kept = gate.take_on_machine(&[LEVEL_4]);
        assert_eq!(kept, HowKept::ThisRunOnly, "{vault:?}");
        assert_eq!(taken(&gate), [LEVEL_4], "{vault:?}: in force");
        assert!(gate.limits_not_kept(), "{vault:?}");
        let _ = setup.seals.take_limits_lost();
        assert!(gate.limits_not_kept(), "{vault:?}: still");

        mode(0o700);
        setup.place.set_refuse_writes(false);
        let _ = setup.seals.take_limits_lost();
        assert!(!gate.limits_not_kept(), "{vault:?}: written");
        assert_eq!(taken(&setup.restart_whole()), [LEVEL_4], "{vault:?}");
    }
}

/// The same, and the user gives it back before it could be written. Fails if
/// what waits is written after that.
#[test]
fn what_is_given_back_before_it_was_written_is_never_written() {
    let mut setup = Setup::new(Vault::Open);
    let gate = settled(&setup);
    setup.place.set_refuse_writes(true);
    let place = setup.directory.path().join(HELD_KIND);
    std::fs::create_dir_all(&place).unwrap();
    let mode = |mode| std::fs::set_permissions(&place, std::fs::Permissions::from_mode(mode));
    mode(0o500).unwrap();
    assert_eq!(gate.take_on_machine(&[LEVEL_4]), HowKept::ThisRunOnly);
    mode(0o700).unwrap();
    setup.place.set_refuse_writes(false);
    assert!(give(&gate, &[LEVEL_4]));
    assert_eq!(taken(&gate), []);
    assert!(!gate.limits_not_kept(), "nothing is held back any more");
    let _ = setup.seals.take_limits_lost();
    assert_eq!(taken(&gate), []);
    assert_eq!(taken(&setup.restart_whole()), []);
}
