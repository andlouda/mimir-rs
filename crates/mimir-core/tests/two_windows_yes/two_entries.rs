//! Two entries about one thing. A yes to another bar list for the hook of this
//! machine writes the new one first and ends the older one after it (finding C1
//! of the review of `w-gv4`, C-1 of that of `w-gv4b`); `broken_off.rs` has what
//! breaks off before that. And two choices of sets that say the same.

use std::sync::atomic::{AtomicUsize, Ordering};

use mimir_core::access::{LOCAL_ASKS, LOCAL_ONLY_BAR};
use mimir_core::sets::PANE_SETS_KIND;
use mimir_core::store::Entry;

use super::takings::set_is_on;
use super::*;

/// The one entry about the hook there is.
fn the_word(two: &Two) -> Entry<Value> {
    let mut listing = two.store.raw_list::<Value>(LOCAL_MODE_KIND).unwrap();
    assert_eq!(listing.entries.len(), 1);
    listing.entries.remove(0)
}

/// Somebody puts an entry back as it was, and has its seal or its note.
fn put_back(two: &Two, kind: &str, id: &str, value: &Value) {
    two.store.put(kind, id, value).unwrap();
    assert!(two.seals().seal_written(kind, id, value));
}

/// The hook asks for good, whatever is put back, until the user chooses anew.
fn asks_until_the_next_choice(two: &Two, gate: &Gate, old: &Entry<Value>, case: &str) {
    if two.counts != Counts::AsStored {
        put_back(two, LOCAL_MODE_KIND, &old.id, old.value.as_ref().unwrap());
        gate.finish(gate.begin(isolated(9)));
        for window in [gate, &two.starts_anew()] {
            assert!(!window.local_hook_mode().counts, "{case}: put back");
        }
    }
    let chooses = || gate.local_hook_only_bar(gate.clicked(), None);
    assert!(chooses() || chooses(), "{case}");
    assert_eq!(two.live(LOCAL_MODE_KIND).len(), 1, "{case}");
    for window in [gate, &two.starts_anew()] {
        assert!(window.local_hook_mode().counts, "{case}: chosen anew");
    }
}

/// The first run is ended at each write of the yes. Where both entries stand
/// then, the hook asks, in every window and after a start; and it goes on asking
/// once the seals were settled, which the log says once. Fails if the newest of
/// the two holds (`read_local`), if the settling leaves one of them
/// (`Gate::settle_local_modes`), or if an old one that is put back holds because
/// no register says that the hook asks.
#[test]
fn of_two_words_about_the_hook_neither_holds_and_both_go() {
    for counts in [Counts::Sealed, Counts::Noted, Counts::AsStored] {
        let mut both = 0;
        for writes in 0..12 {
            let case = format!("{counts:?}, at write {writes}");
            let two = Two::counting(counts);
            let list = two.one.add_bar_list("Mine").expect("a list");
            assert!(two.one.local_hook_only_bar(two.one.clicked(), None));
            let old = the_word(&two);
            let stood = Arc::new(AtomicUsize::new(0));
            let (counted, store) = (stood.clone(), two.store.clone());
            let step: Step = Box::new(move || {
                let listing = store.raw_list::<Value>(LOCAL_MODE_KIND).unwrap();
                counted.store(listing.live().count(), Ordering::SeqCst);
                panic!("the run ends here, as it should");
            });
            *two.at_write.lock().unwrap() = Some((writes, step));
            let yes = |one: &Gate| one.local_hook_only_bar(one.clicked(), Some(&list));
            if two.may_break_off(yes).is_some() {
                break;
            }
            if stood.load(Ordering::SeqCst) != 2 {
                continue;
            }
            both += 1;

            let log = Arc::new(Log::default());
            let next = two.starts_anew_with(&log);
            assert!(!next.local_hook_mode().counts, "{case}: started");
            // It had not heard of the yes: a click looks at the seals anew.
            two.other.finish(two.other.begin(isolated(9)));
            assert!(!two.other.local_hook_mode().counts, "{case}: here");

            next.settle_seals();
            next.settle_seals();
            assert!(two.live(LOCAL_MODE_KIND).is_empty(), "{case}");
            assert_eq!(log.times_said(LOCAL_ASKS), 1, "{case}");
            assert_eq!(log.times_said(LOCAL_ONLY_BAR), 0, "{case}");
            asks_until_the_next_choice(&two, &next, &old, &case);
        }
        assert!(both > 0, "{counts:?}: never both");
    }
}

/// The same where the vault has a register: it is lifted last, so it still names
/// the list of before. Fails if the entry it allows stays, or the newest one: the
/// user's last click was the other list. And if the register goes on allowing the
/// older one: put back with its seal it would hold.
#[test]
fn of_two_words_about_the_hook_the_register_does_not_choose_one() {
    let two = Two::new(true);
    let list = two.one.add_bar_list("Mine").expect("a list");
    two.one.settle_seals();
    assert!(two.one.local_hook_only_bar(two.one.clicked(), None));
    let old = the_word(&two);
    // The seal of the new entry is there: the next write ends the older one.
    let at_write = two.at_write.clone();
    two.place.after_put(INDEX_NAME, move || {
        let ends: Step = Box::new(|| panic!("the run ends here, as it should"));
        *at_write.lock().unwrap() = Some((0, ends));
    });
    let yes = |one: &Gate| one.local_hook_only_bar(one.clicked(), Some(&list));
    assert!(two.may_break_off(yes).is_none());
    assert_eq!(two.live(LOCAL_MODE_KIND).len(), 2);

    let next = two.starts_anew();
    assert!(!next.local_hook_mode().counts);
    next.settle_seals();
    assert!(two.live(LOCAL_MODE_KIND).is_empty(), "neither stays");
    for window in [&next, &two.starts_anew()] {
        assert_eq!(window.local_hook_mode().says, None);
    }
    asks_until_the_next_choice(&two, &next, &old, "with a register");
}

/// Two choices of sets for one session that say the very same, as a run leaves
/// them that broke off, or somebody who copies one. Fails if both stay
/// (`Gate::second_choices`): while two stand nothing is on there; or if both go.
#[test]
fn of_two_choices_that_say_the_same_one_stays() {
    for vault in [true, false] {
        let two = Two::new(vault);
        // As at the start of every run: the register is there. Without one
        // nothing is on from then on (`limits_moved.rs`).
        two.one.settle_seals();
        let set = two.one.add_set(two.one.clicked(), "Mine").expect("a set");
        assert!(two.one.add_set_rule(&set, &words("git diff")));
        assert!(two.one.set_pane_set_unticketed(1, &set, true));
        let said = two.live(PANE_SETS_KIND).remove(0);
        put_back(&two, PANE_SETS_KIND, PLANTED, &said);

        let next = two.starts_anew();
        assert!(!set_is_on(&next, 1, &set), "vault {vault}: two stand");
        next.settle_seals();
        assert_eq!(two.live(PANE_SETS_KIND).len(), 1, "vault {vault}");
        for window in [&next, &two.starts_anew()] {
            assert!(set_is_on(window, 1, &set), "vault {vault}");
        }
    }
}
