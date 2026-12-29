//! What a yes leaves behind that is not the only one, or that breaks off: the
//! smaller of two raises, and the register, which is lifted last.

use mimir_core::limits::register::Register;

use super::*;

/// Finding L1: both windows show level 1, and the user raises it in each, to
/// level 4 and to level 3. Fails if the older raise goes past the smaller one
/// (`from` in `Gate::raise_level`), or if the smaller one, written last, leaves
/// the session above what the user chose there (`Gate::lowers_after_all`).
#[test]
fn of_two_raises_the_smaller_one_stands() {
    let level = |highest| UserChange::PaneLevel { pane: 1, highest };
    for vault in [true, false] {
        for settled in [true, false] {
            for smaller_first in [true, false] {
                let case = format!("vault {vault}, {settled}, smaller first {smaller_first}");
                let two = Two::new(vault);
                if settled {
                    two.one.settle_seals();
                    two.other.settle_seals();
                }
                two.one.finish(two.one.begin(level(Level::Read)));
                let most = two.one.begin_unticketed(level(Level::Run));
                let less = two.other.begin_unticketed(level(Level::Write));
                if smaller_first {
                    assert!(two.other.finish(less), "{case}");
                    assert!(!two.one.finish(most), "{case}");
                } else {
                    assert!(two.one.finish(most), "{case}");
                    assert!(two.other.finish(less), "{case}");
                }
                for window in [&two.one, &two.other] {
                    assert_eq!(window.pane_level(1), Level::Write, "{case}");
                }
                let again = two.one.begin_unticketed(level(Level::Run));
                assert!(two.one.finish(again), "{case}");
                assert_eq!(two.one.pane_level(1), Level::Run, "{case}");
            }
        }
    }
}

/// The run breaks off right before the word that lifts reaches the register:
/// the vault takes the write of the entry or its seal, and nothing after it. The
/// next run knows what is on the disk. Fails if the register is lifted first
/// (`Gate::change_bar`, `Gate::remove_bar_list`): the restriction would stand in
/// an entry or a seal of before alone.
#[test]
fn a_yes_that_breaks_off_leaves_the_register_as_it_was() {
    let two = Two::new(true);
    two.one.settle_seals();
    let own = words("make clean");
    let list = two.one.add_bar_list("Mine").expect("a list");
    assert!(two.one.add_bar_rule(&list, &own));
    let bars = || {
        let limits = Register::new(two.place.clone()).read(true).limits();
        let limits = limits.expect("it reads");
        mimir_core::limits::bar(Some(&limits), &[], &list).contains(&own)
    };
    let nothing_after_the_seal = || {
        let place = two.place.clone();
        two.place
            .after_put(INDEX_NAME, move || place.set_refuse_writes(true));
    };
    assert!(bars());

    nothing_after_the_seal();
    let clicked = two.one.clicked();
    assert!(!two.one.remove_bar_rule(clicked, &list, &own));
    assert!(bars(), "one rule");
    two.place.set_refuse_writes(false);
    // The page still offers it, and then it goes.
    let clicked = two.one.clicked();
    assert!(two.one.remove_bar_rule(clicked, &list, &own));
    assert!(!bars());

    assert!(two.one.add_bar_rule(&list, &own));
    nothing_after_the_seal();
    assert!(!two.one.remove_bar_list(two.one.clicked(), &list));
    assert!(bars(), "the whole list");
    two.place.set_refuse_writes(false);
}
