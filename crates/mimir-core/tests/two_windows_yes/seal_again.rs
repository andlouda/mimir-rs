//! What is left of a seal where a "no" comes in the middle of a yes: a seal that
//! holds back is made again (finding B3 of the review of `w-gv4`), and one that
//! was made for an entry the "no" was about does not fit it any more.

use std::sync::atomic::{AtomicBool, Ordering};

use mimir_core::access::{DANGER_KIND, RULE_KIND};
use mimir_core::bar_sets::BAR_KIND;
use mimir_core::sets::SET_KIND;

use super::takings::counting_rules;
use super::*;

/// Something that only holds back, and the yes that ends it.
struct HoldsBack {
    name: &'static str,
    given: fn(&Two) -> String,
    ends: fn(&Gate, &str) -> bool,
    holds: fn(&Gate, &str) -> bool,
}

const LEVEL: fn(Level) -> UserChange = |highest| UserChange::PaneLevel { pane: 1, highest };

static ROWS: [HoldsBack; 3] = [
    HoldsBack {
        name: "a pattern",
        given: |two| {
            assert!(two.one.add_own_pattern(&words("terraform destroy")));
            two.one.own_patterns()[0].id.clone()
        },
        ends: |gate, id| gate.remove_own_pattern(id),
        holds: |gate, _| !gate.own_patterns().is_empty(),
    },
    HoldsBack {
        name: "a level",
        given: |two| {
            assert!(two.one.finish(two.one.begin(LEVEL(Level::Write))));
            String::new()
        },
        ends: |gate, _| gate.finish(gate.begin_unticketed(LEVEL(Level::Run))),
        holds: |gate, _| gate.pane_level(1) == Level::Write,
    },
    HoldsBack {
        name: "a bar list",
        given: |two| {
            let list = two.one.add_bar_list("Mine").expect("a list");
            assert!(two.one.add_bar_rule(&list, &words("make clean")));
            list
        },
        ends: |gate, list| gate.remove_bar_list(gate.clicked(), list),
        holds: |gate, list| gate.bar_lists().iter().any(|kept| kept.id == list),
    },
];

/// When the other window says no to something else.
#[derive(Debug, Clone, Copy)]
enum At {
    Write(usize),
    /// Right after the vault took this change of a seal, counted from 0.
    Seal(usize),
}

fn after_seal(place: Arc<MemorySeals>, seals: usize, step: Step) {
    let next = place.clone();
    place.after_put(INDEX_NAME, move || match seals {
        0 => step(),
        _ => after_seal(next, seals - 1, step),
    });
}

/// `None` if the yes has no such moment; else whether it was one.
fn no_at(row: &'static HoldsBack, vault: bool, at: At) -> Option<bool> {
    let case = format!("{}, vault {vault}, at {at:?}", row.name);
    let two = Two::new(vault);
    // The mark and the index are made by the first yes.
    assert!(two.one.add_rule(&a_tool()), "{case}");
    let id = (row.given)(&two);
    assert!((row.holds)(&two.one, &id), "{case}: given");
    assert!(two.one.unconfirmed().is_empty(), "{case}: given");

    let came = Arc::new(AtomicBool::new(false));
    let (comes, other) = (came.clone(), two.other.clone());
    let step: Step = Box::new(move || {
        comes.store(true, Ordering::SeqCst);
        other.finish(other.begin(isolated(9)));
    });
    match at {
        At::Write(writes) => *two.at_write.lock().unwrap() = Some((writes, step)),
        At::Seal(seals) => after_seal(two.place.clone(), seals, step),
    }
    let done = (row.ends)(&two.one, &id);
    if !came.load(Ordering::SeqCst) {
        return None;
    }
    for window in [&two.one, &two.starts_anew()] {
        assert_eq!((row.holds)(window, &id), !done, "{case}: as it said");
        let waits = window.unconfirmed();
        assert!(waits.is_empty(), "{case}: {waits:?}");
    }
    Some(done)
}

/// What a yes that ends the entry left of a bar list nobody sealed.
fn list_after_a_no_at(writes: usize) -> Option<bool> {
    let case = format!("at write {writes}");
    let two = Two::new(true);
    // The mark and the index are made by the first yes.
    assert!(two.one.add_rule(&a_tool()), "{case}");
    let planted = json!({"name": "Theirs", "rules": [["shred"]]});
    two.store.put(BAR_KIND, PLANTED, &planted).unwrap();
    let listed = two.one.unconfirmed();
    assert_eq!(listed.len(), 1, "{case}: {listed:?}");
    two.at_write(writes);
    let clicked = two.one.clicked_away(&listed[0]);
    let done = two.one.discard(clicked, &listed[0]);
    if !two.came_at_write() {
        return None;
    }
    for window in [&two.one, &two.starts_anew()] {
        let lists = window.bar_lists();
        let is_there = lists.iter().any(|kept| kept.id == PLANTED);
        assert_eq!(is_there, !done, "{case}: as it said");
        assert_eq!(window.unconfirmed().len(), usize::from(!done), "{case}");
    }
    Some(done)
}

/// The one way a bar list goes through `Gate::is_gone_with_seal`: the user
/// discards one nobody sealed on the page "AI", which only a vault lists. (One
/// that carries its seal goes entry first, by `Gate::remove_bar_list`; the row
/// above has that.) Fails if the list goes although a "no" came right before its
/// draft was written: without the look at the mark before the seal goes.
#[test]
fn a_bar_list_nobody_sealed_stays_after_a_yes_that_was_none() {
    let done: Vec<bool> = (0..12).map_while(list_after_a_no_at).collect();
    // The mark is tried, then the draft is written.
    assert!(done.len() >= 2, "{done:?}");
    assert_eq!(done[..2], [false, false], "{done:?}");
}

/// Without a vault something that holds back can wait for the user's word by a
/// note of its own, as after the end of a vault. A yes ends it, and the no comes
/// when that note has just been about to go: after the look at the mark, before
/// the draft is in its place. That is the one moment without a vault in which an
/// entry of these kinds could lose something. Fails if the note is not written
/// again (`waited` in `Gate::is_gone_with_seal`).
#[test]
fn what_waited_by_a_note_waits_again_after_a_yes_that_was_none() {
    let mut void = Vec::new();
    for writes in 0..12 {
        let case = format!("at write {writes}");
        let mut two = Two::new(false);
        // The mark is made by the first yes.
        assert!(two.one.add_rule(&a_tool()), "{case}");
        assert!(two.one.add_own_pattern(&words("terraform destroy")));
        let id = two.one.own_patterns()[0].id.clone();
        let waits = vec![(DANGER_KIND.to_owned(), id.clone())];
        assert!(two.seals().hold(&two.store, waits));
        two.first_starts_again();
        let has_its_note = |two: &Two| {
            let notes = two.live(HELD_KIND);
            let mut about = notes.iter().filter(|note| note["kind"] == DANGER_KIND);
            about.any(|note| note["entry"] == id.as_str())
        };
        assert!(has_its_note(&two), "{case}: given");

        two.at_write(writes);
        let done = two.one.remove_own_pattern(&id);
        if !two.came_at_write() {
            break;
        }
        assert_eq!(has_its_note(&two), !done, "{case}");
        for window in [&two.one, &two.starts_anew()] {
            assert_eq!(window.own_patterns().is_empty(), done, "{case}");
        }
        if !done {
            void.push(writes);
        }
    }
    // The mark is tried, the draft is written, and the note goes.
    assert!(void.contains(&2), "{void:?}");
}

/// A yes that ends something that holds back comes to nothing. Fails if the
/// entry stays without its seal, so that it waits on the page "AI"
/// (`Gate::is_gone_with_seal`, for a level through `Gate::raise_level`).
///
/// Of these rows only the first two, with a vault, have a moment between the end
/// of the seal and the last step. The others say that nothing else is lost; what
/// they do not reach is in the two tests above.
#[test]
fn what_holds_back_has_its_seal_again_after_a_yes_that_was_none() {
    for row in &ROWS {
        for vault in [true, false] {
            let mut void = 0;
            for writes in 0..12 {
                match no_at(row, vault, At::Write(writes)) {
                    Some(done) => void += usize::from(!done),
                    None => break,
                }
            }
            assert!(void > 0, "{}, vault {vault}: never void", row.name);
        }
        let came = (0..3).filter(|seals| no_at(row, true, At::Seal(*seals)).is_some());
        assert!(came.count() > 0, "{}: no seal", row.name);
    }
}

/// What the "no" does to the very entry that is being confirmed.
#[derive(Debug, Clone, Copy)]
enum No {
    Deletes,
    Changes,
}

/// Decided on 29 December 2026: a yes that is only a seal keeps it if the run
/// ends between the seal and the look after it. That is harmless only because a
/// "no" about this very entry deletes or changes it. Here it does, and the
/// take-back never runs. Fails if the entry counts after a start, before the
/// seals are settled or after that: if a click makes the seal of what it lowered
/// although the entry had none (`Seals::after_write`), or if `Gate::seal_yes`
/// seals what the store says and not what the user saw.
#[test]
fn a_seal_without_its_take_back_does_not_fit_what_a_no_left() {
    for vault in [true, false] {
        for no in [No::Deletes, No::Changes] {
            let case = format!("vault {vault}, {no:?}");
            let two = Two::new(vault);
            let kind = match no {
                No::Deletes => RULE_KIND,
                No::Changes => SET_KIND,
            };
            let content = match no {
                No::Deletes => json!({"tool": "focus_pane"}),
                No::Changes => {
                    let set = two.one.add_set(two.one.clicked(), "Mine").expect("a set");
                    for rule in ["git diff", "git status"] {
                        assert!(two.one.add_set_rule(&set, &words(rule)));
                    }
                    let entry = two.store.raw_get::<Value>(SET_KIND, &set).unwrap();
                    entry.and_then(|entry| entry.value).expect("the set")
                }
            };
            // The mark and the index are made by the first yes.
            let host = Allows::Host("example.org".to_owned());
            assert!(two.one.add_rule(&host), "{case}");
            two.store.put(kind, PLANTED, &content).unwrap();
            let listed = two.one.unconfirmed();
            assert_eq!(listed.len(), 1, "{case}: {listed:?}");

            let ends = || panic!("the run ends here, as it should");
            let says = move |gate: &Gate| {
                let _ = match no {
                    No::Deletes => gate.remove_rule(PLANTED),
                    No::Changes => gate.remove_set_rule(PLANTED, "git_diff"),
                };
            };
            if vault {
                // Its vault is locked, so it cannot touch the seal either.
                let store = Store::open(two.directory.path()).unwrap();
                let locked = window(
                    two.directory.path(),
                    store,
                    &two.place.another_window(),
                    Counts::Sealed,
                    &Arc::default(),
                );
                two.place.after_put(INDEX_NAME, move || {
                    says(&locked);
                    ends();
                });
            } else {
                // The mark is tried, then the note that stands for the seal is
                // written: the no comes there, and the next write is the
                // take-back.
                let (other, next) = (two.other.clone(), two.at_write.clone());
                let step: Step = Box::new(move || {
                    says(&other);
                    *next.lock().unwrap() = Some((0, Box::new(ends)));
                });
                *two.at_write.lock().unwrap() = Some((1, step));
            }
            let done = two.may_break_off(|one| one.confirm(one.clicked(), &listed[0]));
            assert!(done.is_none(), "{case}: the run ended");
            let left = two.store.raw_get::<Value>(kind, PLANTED).unwrap();
            let left = left.and_then(|entry| entry.value);
            assert_ne!(left.as_ref(), Some(&content), "{case}: the no came");

            for settled in [false, true] {
                let next = two.starts_anew();
                let rules = next.rules();
                assert!(rules.iter().all(|rule| rule.id != PLANTED), "{case}");
                let counting = counting_rules(&next, PLANTED);
                assert!(counting.is_empty(), "{case}, {settled}: {counting:?}");
                next.settle_seals();
            }
        }
    }
}
