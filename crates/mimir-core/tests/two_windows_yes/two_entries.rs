//! Two entries about the hook of this machine: a yes to another bar list writes
//! the new one first and ends the older one after it (finding C1 of the review of
//! `w-gv4`). `broken_off.rs` has what breaks off before that.

use std::sync::atomic::{AtomicUsize, Ordering};

use mimir_core::access::{LOCAL_ASKS, LOCAL_ONLY_BAR};

use super::*;

/// The first run is ended at each write of the yes. Where both entries stand
/// then, the hook asks, in every window and after a start; once the seals were
/// settled one is left and holds, and the log says which, once. Fails if the
/// newest of the two holds (`read_local`), or if nothing ends one
/// (`Gate::settle_local_modes`).
#[test]
fn of_two_words_about_the_hook_neither_holds_until_one_is_gone() {
    for counts in [Counts::Sealed, Counts::Noted, Counts::AsStored] {
        let mut both = 0;
        for writes in 0..12 {
            let case = format!("{counts:?}, at write {writes}");
            let two = Two::counting(counts);
            let list = two.one.add_bar_list("Mine").expect("a list");
            assert!(two.one.local_hook_only_bar(two.one.clicked(), None));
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
            assert_eq!(two.live(LOCAL_MODE_KIND).len(), 1, "{case}");
            assert!(next.local_hook_mode().counts, "{case}: settled");
            assert!(two.starts_anew().local_hook_mode().counts, "{case}");
            assert_eq!(log.times_said(LOCAL_ONLY_BAR), 1, "{case}");
            assert_eq!(log.times_said(LOCAL_ASKS), 0, "{case}");
        }
        assert!(both > 0, "{counts:?}: never both");
    }
}

/// The same where the vault has a register: it is lifted last, so it still names
/// the list of before. Fails if the entry it allows is the one that goes: the
/// hook asked then, although the user had chosen "only bar" both times.
#[test]
fn of_two_words_about_the_hook_the_one_the_register_allows_stays() {
    let two = Two::new(true);
    let list = two.one.add_bar_list("Mine").expect("a list");
    two.one.settle_seals();
    assert!(two.one.local_hook_only_bar(two.one.clicked(), None));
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
    let mode = next.local_hook_mode();
    assert!(mode.counts);
    assert_eq!(mode.says.expect("one").bar_set, None, "as before that yes");
}
