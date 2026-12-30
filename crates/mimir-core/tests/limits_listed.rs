//! Everything that is restricted can be seen and lifted, and is lifted nowhere
//! but by a click of the user's (`docs/SPEC.md`, "Eine Liste von allem, was
//! eingeschränkt ist"; step 12 of the register).

mod takings;

use mimir_core::access::{Gate, Restrictions, TakenOnMachine, BAR_REMOVED};
use mimir_core::bar_sets::{read_bar, BAR_KIND};
use mimir_core::limits::MachineItem;
use mimir_core::seal::BESIDE_KIND;
use mimir_proto::control::Level;
use takings::{words, Setup, Vault};

const LEVEL_4: MachineItem = MachineItem::Level(Level::Run);

fn give(gate: &Gate, item: MachineItem) -> bool {
    gate.give_on_machine_unticketed(&[item], gate.clicked())
}

/// Fails if an item is missing, if a file beside the vault passes for the
/// user's own word, or if taking it on does not make it that.
#[test]
fn what_is_taken_on_the_machine_is_listed_with_whose_word_it_is() {
    let mut setup = Setup::new(Vault::Locked);
    let gate = setup.start();
    gate.settle_seals();
    assert_eq!(gate.restrictions(), Restrictions::default());
    gate.take_on_machine(&[MachineItem::Standing]);
    setup.place.lock();
    gate.take_on_machine(&[LEVEL_4]);
    drop(gate);

    // Another run cannot know who wrote the file.
    let gate = setup.restart();
    setup.place.unlock();
    gate.settle_seals();
    let row = |item, confirmed| TakenOnMachine { item, confirmed };
    let listed = gate.restrictions();
    assert_eq!(
        listed.on_machine,
        [row(LEVEL_4, false), row(MachineItem::Standing, true)]
    );
    assert!(!listed.lost && !listed.this_run_only);
    gate.take_on_machine(&[LEVEL_4]);
    assert_eq!(gate.restrictions().on_machine[0], row(LEVEL_4, true));
    assert!(give(&gate, LEVEL_4) && give(&gate, MachineItem::Standing));
    assert_eq!(gate.restrictions(), Restrictions::default());
}

/// Fails if a loss is not said, or if what it holds back has no row.
#[test]
fn after_a_loss_everything_it_holds_back_is_listed() {
    let mut setup = Setup::new(Vault::Absent);
    let gate = setup.start();
    gate.take_on_machine(&[LEVEL_4]);
    drop(gate);
    let _ = std::fs::remove_dir_all(setup.directory.path().join(BESIDE_KIND));
    let gate = setup.restart();
    let listed = gate.restrictions();
    assert!(listed.lost);
    assert_eq!(listed.on_machine.len(), 4);
}

/// The entry and the seal of a list are gone, and a register still bars by a
/// rule of it. Fails if nothing shows that, or if it cannot be lifted.
#[test]
fn rules_only_a_register_has_are_listed_and_can_be_lifted() {
    let mut setup = Setup::new(Vault::Locked);
    let gate = setup.start();
    gate.settle_seals();
    let list = gate.add_bar_list("Mine").expect("a list");
    let old = setup.on_disk(BAR_KIND, &list).unwrap();
    setup.place.lock();
    assert!(gate.add_bar_rule(&list, &words("make clean")));
    drop(gate);
    setup.plant(BAR_KIND, &list, &old);
    let gate = setup.restart();
    setup.place.unlock();
    gate.settle_seals();

    let shown = gate.restrictions().bars;
    assert_eq!(shown.len(), 1, "{shown:?}");
    assert!(shown[0].listed);
    assert_eq!(shown[0].name, "Mine");
    assert_eq!(shown[0].rules, [words("make clean")]);
    assert!(!gate.lift_kept_bars(gate.clicked(), &shown[0]));

    // As somebody who can write the files and an older index would leave it.
    setup.store.delete(BAR_KIND, &list).unwrap();
    assert!(setup.seals.unseal(BAR_KIND, &list));
    let shown = gate.restrictions().bars;
    assert_eq!(shown.len(), 1);
    assert!(!shown[0].listed);
    let older = gate.clicked();
    gate.take_on_machine(&[LEVEL_4]);
    assert!(!gate.lift_kept_bars(older, &shown[0]), "a later no");
    let bars = |setup: &Setup| {
        read_bar(&setup.store, &setup.seals, Some(&list)).contains(&words("make clean"))
    };
    assert!(bars(&setup));
    assert!(gate.lift_kept_bars(gate.clicked(), &shown[0]));
    assert_eq!(setup.said().last(), Some(&BAR_REMOVED));
    assert!(!bars(&setup) && gate.restrictions().bars.is_empty());
    let _ = setup.restart();
    assert!(!bars(&setup));
}

/// A word that lifts is made in the gate, by a click, and nowhere else. Fails
/// if another file of the program makes one, or hands words to the registers.
#[test]
fn nothing_but_the_gate_says_a_word_that_lifts() {
    use mimir_testkit::sources::{production_sources, program_crates, AtLeast};
    let crates = program_crates();
    let crates: Vec<&str> = crates.iter().map(String::as_str).collect();
    let sources = production_sources(
        &crates,
        AtLeast {
            files: 190,
            bytes: 2_300_000,
        },
    );
    let naming = |text: &str| -> Vec<&str> {
        let found = sources.iter().filter(|source| source.code.contains(text));
        let mut names: Vec<&str> = found.map(|source| source.name.as_str()).collect();
        names.sort_unstable();
        names
    };
    // The model itself, the clicks, and what tells the kinds of words apart.
    assert_eq!(
        naming("Give::"),
        [
            "mimir-core/src/access/limits.rs",
            "mimir-core/src/limits.rs",
            "mimir-core/src/limits/machine.rs",
            "mimir-core/src/limits/moved.rs",
            "mimir-core/src/limits/words.rs",
            "mimir-core/src/seal/limits/how_kept.rs",
        ]
    );
    // Three ways in: without asking what came of it, with why it was not said,
    // and the gate's own over that one, for a yes.
    assert_eq!(naming(".limits_say("), ["mimir-core/src/access/limits.rs"]);
    assert_eq!(
        naming(".limits_lift("),
        [
            "mimir-core/src/access/why_void.rs",
            "mimir-core/src/seal/limits.rs",
        ]
    );
    assert_eq!(
        naming(".yes_lifts("),
        [
            "mimir-core/src/access/limits.rs",
            "mimir-core/src/access/machine.rs"
        ]
    );
}
