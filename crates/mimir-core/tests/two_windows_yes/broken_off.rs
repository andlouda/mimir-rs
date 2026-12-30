//! A yes that breaks off or is taken back (`docs/SPEC.md`, "Ein Ja schreibt nie
//! an Ort und Stelle"; findings M1 to M3 of the review of 29 December 2026), one
//! test for each finding. `entry_table.rs` has every kind at every moment.

use mimir_core::access::{DeveloperMode, DeveloperSwitch, RULE_KIND, YES_NOT_TAKEN_BACK};

use super::takings::counting_rules;
use super::*;

/// As the page "AI" sends it: one switch, put to the others as they count.
fn off() -> UserChange {
    UserChange::DeveloperSwitch(DeveloperSwitch::Mode, false)
}

/// Finding M1: the user switches the developer mode off while the first window
/// is writing "on", and that window is ended before it looks again. Fails if the
/// next start has the mode on: if a yes writes its entry in place, or if a draft
/// of it outlives the "no".
#[test]
fn a_no_outlives_a_yes_whose_run_was_ended() {
    for counts in [Counts::Sealed, Counts::Noted, Counts::AsStored] {
        let mut came = 0;
        for writes in 1..=3 {
            let two = Two::counting(counts);
            let careful = DeveloperMode {
                ssh: false,
                ..DEVELOPER_ON
            };
            assert!(two.one.set_developer_unticketed(careful));
            let other = two.other.clone();
            let no = move || {
                other.finish(other.begin(off()));
                panic!("the run ends here, as it should");
            };
            *two.at_write.lock().unwrap() = Some((writes, Box::new(no)));
            let done = two.may_break_off(|one| one.set_developer_unticketed(DEVELOPER_ON));
            if done.is_some() {
                continue;
            }
            came += 1;
            for settled in [false, true] {
                let next = two.starts_anew();
                assert!(!next.developer().on, "{counts:?}, {writes}, {settled}");
                assert!(!next.developer_switches().on, "{counts:?}, {writes}");
                next.settle_seals();
            }
        }
        assert!(came > 0, "{counts:?}");
    }
}

/// Finding M2: a rule is written, the user says no in the other window right
/// after its seal was made, and the vault takes nothing any more, so the seal
/// stays. Fails if the rule holds, in this run or after a start, if the page does
/// not hear of it, or if the log says it not at all or more than once.
#[test]
fn a_seal_that_cannot_be_taken_back_gives_nothing_and_is_said_once() {
    let two = Two::new(true);
    assert!(two.one.rules().is_empty());
    let (other, place) = (two.other.clone(), two.place.clone());
    two.place.after_put(INDEX_NAME, move || {
        other.finish(other.begin(isolated(9)));
        place.set_refuse_writes(true);
    });
    assert!(!two.one.add_rule(&a_tool()));
    assert!(two.one.rules().is_empty());
    assert!(two.live(RULE_KIND).is_empty());
    assert!(two.one.limits_not_kept(), "the page says it");
    assert_eq!(two.times_said(YES_NOT_TAKEN_BACK), 1);
    assert!(two.starts_anew().rules().is_empty());

    two.place.set_refuse_writes(false);
    two.one.settle_seals();
    assert!(!two.one.limits_not_kept(), "it is gone by now");
    assert!(two.one.add_rule(&a_tool()));
    assert_eq!(two.one.rules().len(), 1);
    assert_eq!(two.times_said(YES_NOT_TAKEN_BACK), 1, "once");
}

/// The same for an entry the user confirms: it is there already, so its seal is
/// all of the yes. Fails if it counts in this run although the yes is void
/// (`Seals::take_back`), or if the user cannot confirm it afterwards.
#[test]
fn an_entry_whose_void_seal_stays_does_not_count() {
    let two = Two::new(true);
    let planted = json!({"tool": "focus_pane"});
    two.store.put(RULE_KIND, PLANTED, &planted).unwrap();
    let listed = two.one.unconfirmed();
    assert_eq!(listed.len(), 1, "{listed:?}");
    let (other, place) = (two.other.clone(), two.place.clone());
    two.place.after_put(INDEX_NAME, move || {
        other.finish(other.begin(isolated(9)));
        place.set_refuse_writes(true);
    });
    assert!(!two.one.confirm(two.one.clicked(), &listed[0]));
    assert!(two.one.rules().is_empty());
    assert!(two.one.limits_not_kept());
    assert_eq!(two.times_said(YES_NOT_TAKEN_BACK), 1);

    two.place.set_refuse_writes(false);
    two.one.settle_seals();
    assert!(two.one.rules().is_empty(), "the seal is gone");
    assert!(!two.one.limits_not_kept());
    assert!(two.one.confirm(two.one.clicked(), &listed[0]));
    assert_eq!(two.one.rules().len(), 1);
}

/// Finding M3: a third rule goes into a set, and the user says no to something
/// else in that very moment. Fails if the take-back takes the set with it
/// (without seals the entry was deleted), or leaves it waiting for a yes.
#[test]
fn a_rule_that_is_taken_back_leaves_the_set_as_it_was() {
    for counts in [Counts::Sealed, Counts::Noted, Counts::AsStored] {
        let two = Two::counting(counts);
        let set = two.one.add_set(two.one.clicked(), "Mine").expect("a set");
        for rule in ["git diff", "git status"] {
            assert!(two.one.add_set_rule(&set, &words(rule)));
        }
        if counts == Counts::Sealed {
            let other = two.other.clone();
            two.place.after_put(INDEX_NAME, move || {
                other.finish(other.begin(isolated(9)));
            });
        } else {
            two.at_write(1);
        }
        assert!(!two.one.add_set_rule(&set, &words("git log")), "{counts:?}");
        // A click looks at the seals anew: the other window still has the list
        // in which the seal of the yes was.
        two.other.finish(two.other.begin(isolated(9)));
        for window in [&two.one, &two.other, &two.starts_anew()] {
            let rules = counting_rules(window, &set);
            assert_eq!(rules, ["git_diff", "git_status"], "{counts:?}");
            assert!(window.unconfirmed().is_empty(), "{counts:?}");
        }
        assert!(two.one.add_set_rule(&set, &words("git log")), "{counts:?}");
        assert_eq!(counting_rules(&two.one, &set).len(), 3);
    }
}

/// A yes breaks off after its seal was made and before its entry is in its
/// place. Fails if the set of before counts for nothing from then on
/// (`Gate::settle_drafts`), or if a draft stays.
#[test]
fn a_yes_that_broke_off_after_its_seal_is_finished_at_the_next_start() {
    let two = Two::new(true);
    let set = two.one.add_set(two.one.clicked(), "Mine").expect("a set");
    assert!(two.one.add_set_rule(&set, &words("git diff")));
    two.place
        .after_put(INDEX_NAME, || panic!("the run ends here, as it should"));
    let done = two.may_break_off(|one| one.add_set_rule(&set, &words("git status")));
    assert!(done.is_none());

    let next = two.starts_anew();
    next.settle_seals();
    assert_eq!(counting_rules(&next, &set), ["git_diff", "git_status"]);
    let notes = std::fs::read_dir(two.directory.path().join(HELD_KIND)).unwrap();
    let drafts = notes.filter(|note| {
        let name = note.as_ref().unwrap().file_name();
        name.to_string_lossy().ends_with(".yes")
    });
    assert_eq!(drafts.count(), 0);
}
