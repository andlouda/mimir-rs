//! Two windows of Mimir over one directory, and both have what the user gave
//! already. They take it away in one of them: the other one runs on and must
//! not answer from what it remembers (`docs/SPEC.md`, the row "Zwei Fenster";
//! finding H1 of the review of 29 December 2026). `two_windows_yes.rs` has the
//! other side, a yes that is on its way when the no comes.

mod takings;

use std::sync::Arc;

use mimir_core::access::{DeveloperMode, Gate, PaneSite, UserChange};
use mimir_core::seal::Seals;
use mimir_core::store::Store;

use takings::{assert_all_taken, give_everything, holds_everything, takings, Given};
use takings::{Setup, Vault, DEVELOPER_ON};

/// What says whether an entry counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Counts {
    /// The seals of an open vault.
    Sealed,
    /// The notes of a run without one.
    Noted,
    /// Nothing: a run without a place for a vault.
    AsStored,
}

const EVERY: [Counts; 3] = [Counts::Sealed, Counts::Noted, Counts::AsStored];

struct Two {
    /// The second window's.
    setup: Setup,
    one: Gate,
    other: Gate,
    given: Given,
}

/// The first window gave everything, and the second one started after that: so
/// both hold it, the one by its clicks and the other by what it read.
fn two(counts: Counts) -> Two {
    let vault = match counts {
        Counts::Sealed => Vault::Open,
        Counts::Noted | Counts::AsStored => Vault::Absent,
    };
    let mut setup = Setup::new(vault);
    if counts == Counts::AsStored {
        setup.seals = Seals::none();
    }
    let one = setup.start();
    let given = give_everything(&one);

    setup.place = setup.place.another_window();
    if counts == Counts::Sealed {
        setup.place.unlock();
    }
    setup.store = Arc::new(Store::open(setup.directory.path()).unwrap());
    setup.seals = if counts == Counts::AsStored {
        Seals::none()
    } else {
        Setup::seals_of(vault, &setup.place, &setup.store)
    };
    let other = setup.start();
    assert!(holds_everything(&other, &given.set), "{counts:?}");
    Two {
        setup,
        one,
        other,
        given,
    }
}

/// Fails if a window goes on with what it remembers of a right the user took
/// away in the other one: `Gate::developer_as_sealed` answered from memory where
/// nothing is sealed or noted.
#[test]
fn what_is_taken_in_one_window_is_gone_in_the_other_at_once() {
    for counts in EVERY {
        for taken_in_the_first in [false, true] {
            let two = two(counts);
            let (takes, watches) = if taken_in_the_first {
                (&two.one, &two.other)
            } else {
                (&two.other, &two.one)
            };
            for change in takings(&two.given) {
                takes.finish(takes.begin(change));
            }
            let when = format!("{counts:?}, in the first: {taken_in_the_first}");
            assert_all_taken(watches, &two.given, &when);
            assert!(!watches.developer_switches().on, "{when}: the page");
            assert_all_taken(takes, &two.given, &when);
        }
    }
}

/// The same with the click alone, before the thread that writes the log has
/// done anything: what the other window sees is what the click wrote.
#[test]
fn the_click_is_enough_for_the_other_window() {
    for counts in EVERY {
        let two = two(counts);
        let mut begun = Vec::new();
        for change in takings(&two.given) {
            begun.push(two.other.begin(change));
        }
        assert_all_taken(&two.one, &two.given, &format!("{counts:?}"));
        for begun in begun {
            two.other.finish(begun);
        }
    }
}

/// Only the switch SSH goes off. Fails if the other window keeps it because the
/// mode itself is still on.
#[test]
fn the_switch_ssh_alone_goes_off_in_the_other_window() {
    for counts in EVERY {
        let two = two(counts);
        two.other.set_developer(DeveloperMode {
            ssh: false,
            ..DEVELOPER_ON
        });
        assert!(!two.one.developer().ssh_free(), "{counts:?}");
    }
}

/// A pane on a host whose session is not known has its switch in the memory of
/// its window alone. The developer mode goes off in the other window and comes
/// back there. Fails if the pane runs simple commands unasked again: the end of
/// the mode ends that switch for good.
#[test]
fn a_switch_in_memory_does_not_come_back_with_the_mode_of_another_window() {
    for counts in EVERY {
        let two = two(counts);
        let on = |pane, site| two.one.set_simple_commands_unticketed(pane, site, true);
        assert!(on(5, PaneSite::Ssh) && on(6, PaneSite::Local), "{counts:?}");
        let off = UserChange::Developer(DeveloperMode::default());
        two.other.finish(two.other.begin(off));
        assert!(!two.one.simple_commands_unasked(5), "{counts:?}");
        assert!(two.other.set_developer_unticketed(DEVELOPER_ON));
        assert!(!two.one.simple_commands_unasked(5), "{counts:?}");
        assert!(two.one.simple_commands_unasked(6), "not on a host");
    }
}

/// The entry of the mode is gone altogether. Fails if a window without seals
/// takes its memory for the entry, in what holds or on the page.
#[test]
fn a_mode_whose_entry_is_gone_is_off() {
    for counts in EVERY {
        let two = two(counts);
        let kind = mimir_core::access::DEVELOPER_KIND;
        for id in two.setup.live(kind) {
            two.setup.store.delete(kind, &id).unwrap();
        }
        assert!(!two.one.developer().on, "{counts:?}");
        assert!(!two.one.developer_switches().on, "{counts:?}");
    }
}
