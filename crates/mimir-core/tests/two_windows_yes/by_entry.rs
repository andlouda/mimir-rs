//! Without a vault no register holds a lower level, a set that is off and a new
//! rule of a bar list: the entry does, and beside it, where the turn of all
//! windows did not come, the register beside the vault.

use super::*;

/// The yes of the first window is in the middle of writing the entry when the no
/// comes: the other window waited for the turn in vain. Tried at each of its
/// writes, for the no has to hold at all of them. Fails if a draft of that yes
/// goes in its place all the same (`Store::withdraw_prepared`), or, for the steps
/// after it, if `Gate::restrict` keeps the word in the entry alone where the turn
/// did not come (`goes_without_the_turn`).
#[test]
fn without_a_vault_a_no_outlives_a_yes_that_is_being_written() {
    let mut came = [0; 2];
    for writes in 1..=3 {
        let two = Two::new(false);
        let (mine, later) = (words("make clean"), words("make distclean"));
        let list = two.one.add_bar_list("Mine").expect("a list");
        assert!(two.one.add_bar_rule(&list, &mine));
        two.no_at_write(
            writes,
            UserChange::BarRuleAdded {
                list: list.clone(),
                rule: later.clone(),
            },
        );
        let _ = two.one.remove_bar_rule(two.one.clicked(), &list, &mine);
        if two.came_at_write() {
            came[0] += 1;
            for window in [&two.one, &two.other] {
                let lists = window.bar_lists();
                let kept = lists.iter().find(|kept| kept.id == list).expect("it");
                assert!(kept.rules.contains(&later), "at write {writes}");
            }
            // It can be taken out like every other.
            let clicked = two.one.clicked();
            assert!(two.one.remove_bar_rule(clicked, &list, &later));
            let lists = two.other.bar_lists();
            assert!(lists.iter().all(|kept| !kept.rules.contains(&later)));
        }

        let two = Two::new(false);
        let level = |highest| UserChange::PaneLevel { pane: 1, highest };
        two.one.finish(two.one.begin(level(Level::Write)));
        two.no_at_write(writes, level(Level::Read));
        let raised = two.one.finish(two.one.begin_unticketed(level(Level::Run)));
        if two.came_at_write() {
            came[1] += 1;
            assert!(!raised, "at write {writes}");
            for window in [&two.one, &two.other] {
                assert_eq!(window.pane_level(1), Level::Read, "at write {writes}");
            }
            assert!(two
                .one
                .finish(two.one.begin_unticketed(level(Level::Run))));
            assert_eq!(two.other.pane_level(1), Level::Run);
        }
    }
    assert!(came.iter().all(|came| *came > 0), "{came:?}");
}

/// The same for a set that is switched off while the first window switches
/// another one on, which ends the choice of before last of all.
#[test]
fn without_a_vault_a_set_stays_off_while_another_one_goes_on() {
    let mut came = 0;
    for writes in 1..=5 {
        let two = Two::new(false);
        let set = |name| two.one.add_set(two.one.clicked(), name).expect("a set");
        let (off, on) = (set("Off"), set("On"));
        assert!(two.one.add_set_rule(&off, &words("git diff")));
        assert!(two.one.add_set_rule(&on, &words("git status")));
        assert!(two.one.set_pane_set_unticketed(1, &off, true));
        two.no_at_write(
            writes,
            UserChange::PaneSet {
                pane: 1,
                set: off.clone(),
                on: false,
            },
        );
        let _ = two.one.set_pane_set_unticketed(1, &on, true);
        if two.came_at_write() {
            came += 1;
            for window in [&two.one, &two.other] {
                let sets = window.pane_sets();
                let is_on = sets.get(&1).is_some_and(|sets| sets.on.contains(&off));
                assert!(!is_on, "at write {writes}");
            }
        }
    }
    assert!(came > 0);
}

/// Another program holds the turn all the time, and there is no vault. Until 29
/// December 2026 the window stood still for three seconds here, so that a yes
/// could not write over the entry; none can any more. Fails if it still waits for
/// more than a moment (`Gate::all_windows_for`), or if the word is in the entry
/// alone, where the "no" of another window could write over it
/// (`Waits::OnceBriefly`).
#[test]
fn without_a_vault_a_no_waits_a_moment_and_is_kept_beside_the_entry() {
    let level = |_: &Two| UserChange::PaneLevel {
        pane: 1,
        highest: Level::Read,
    };
    let rule = |two: &Two| UserChange::BarRuleAdded {
        list: two.one.add_bar_list("Mine").expect("a list"),
        rule: words("make clean"),
    };
    let changes: [&dyn Fn(&Two) -> UserChange; 2] = [&level, &rule];
    for change in changes {
        let two = Two::new(false);
        let change = change(&two);
        let held = File::open(two.directory.path()).unwrap();
        held.lock().unwrap();
        let began = Instant::now();
        let begun = two.one.begin(change.clone());
        assert!(began.elapsed() < Duration::from_secs(1), "{change:?}");
        two.one.finish(begun);
        held.unlock().unwrap();
        assert!(two.directory.path().join(BESIDE_KIND).exists());
        match change {
            UserChange::BarRuleAdded { list, rule } => {
                let lists = two.other.bar_lists();
                let kept = lists.iter().find(|kept| kept.id == list).expect("it");
                assert!(kept.rules.contains(&rule));
            }
            _ => assert_eq!(two.other.pane_level(1), Level::Read),
        }
    }

    // With the turn the entry says it, and nothing is kept beside it.
    let two = Two::new(false);
    two.one.finish(two.one.begin(level(&two)));
    assert_eq!(two.other.pane_level(1), Level::Read);
    assert!(!two.directory.path().join(BESIDE_KIND).exists());
}
