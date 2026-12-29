//! Something on this machine keeps every yes from being written (`docs/SPEC.md`,
//! "Hält etwas auf diesem Rechner jedes Ja auf"; finding M4 of the review of 29
//! December 2026). It needs nothing but the user's rights and cannot be
//! prevented; the gate hands the window what it is and where, and the log has it
//! once.

use mimir_core::access::{HeldUp, HeldUpBy, YES_HELD_UP};

use super::*;

/// The file of the mark of a "no".
const MARK: &str = "11a1750be51de07e11a1750be51de092";

/// Says yes three times and has the reason said each time.
fn three_times(two: &Two, yes: impl Fn() -> bool) -> Vec<HeldUp> {
    let said = (0..3).map(|_| {
        assert!(!yes());
        two.one.take_turn_missed().expect("a reason")
    });
    said.collect()
}

/// Another program holds one of the two locks. Fails if the window hears the
/// same as for a yes that a "no" voided, if it hears of another place, or if the
/// log says it each time.
#[test]
fn a_lock_that_is_held_is_named_from_the_second_time_on() {
    let two = Two::new(true);
    assert!(two.one.add_rule(&a_tool()));
    let data = two.directory.path().to_owned();
    let marks = data.join(HELD_KIND);
    let host = Allows::Host("example.org".to_owned());
    for (nth, (place, by)) in [
        (data, HeldUpBy::DataLock),
        (marks, HeldUpBy::MarksLock),
    ]
    .into_iter()
    .enumerate()
    {
        let held = File::open(&place).unwrap();
        held.lock_shared().unwrap();
        let said = three_times(&two, || two.one.add_rule(&host));
        let again: Vec<bool> = said.iter().map(|held_up| held_up.again).collect();
        assert_eq!(again, [false, true, true], "{by:?}");
        assert!(said.iter().all(|held_up| held_up.by == by), "{said:?}");
        let there = std::fs::canonicalize(&place).unwrap();
        for held_up in &said {
            assert_eq!(std::fs::canonicalize(&held_up.place).unwrap(), there);
        }
        assert_eq!(two.times_said(YES_HELD_UP), nth + 1, "once for each");
        held.unlock().unwrap();
        // One that is written ends the row, and nothing was given meanwhile.
        assert_eq!(two.one.rules().len(), 1);
        let first = Allows::Host(format!("example{nth}.org"));
        assert!(two.one.add_rule(&first));
        assert!(two.one.take_turn_missed().is_none());
        assert!(two.one.remove_rule(
            &two.one
                .rules()
                .iter()
                .find(|rule| rule.allows == first)
                .expect("written")
                .id
        ));
    }
}

/// Another program writes the mark of a "no" at every yes. Once or twice it may
/// be the user in another window. Fails if the window never hears that it is not,
/// or if the yes is written all the same.
#[test]
fn a_mark_that_changes_at_every_yes_is_named() {
    let two = Two::new(true);
    let set = two.one.add_set(two.one.clicked(), "Mine").expect("a set");
    let yes = || {
        let store = two.store.clone();
        let step: Step = Box::new(move || {
            let mark = json!({"kind": "later_no", "entry": Store::new_id().unwrap()});
            store.put(HELD_KIND, MARK, &mark).unwrap();
        });
        *two.log.step.lock().unwrap() = Some((SET_SAVED, step));
        two.one.add_set_rule(&set, &words("git diff"))
    };
    let said = three_times(&two, yes);
    two.the_no_came();
    let again: Vec<bool> = said.iter().map(|held_up| held_up.again).collect();
    assert_eq!(again, [false, false, true]);
    assert_eq!(said[2].by, HeldUpBy::MarksChange);
    assert!(said[2].place.ends_with(format!("{MARK}.json")));
    assert_eq!(two.times_said(YES_HELD_UP), 1);
    assert!(two.one.add_set_rule(&set, &words("git diff")));
}

/// The user takes something away in this window while a yes waits. Fails if that
/// counts as something that is in the way of every yes.
#[test]
fn a_no_of_this_window_is_nothing_that_holds_a_yes_up() {
    let two = Two::new(true);
    for pane in 1..=4 {
        let yes = two.one.clicked();
        two.one.finish(two.one.begin(isolated(pane)));
        assert!(!two.one.add_rule_at(yes, &a_tool()));
        assert_eq!(two.one.take_turn_missed(), None);
    }
    assert_eq!(two.times_said(YES_HELD_UP), 0);
}
