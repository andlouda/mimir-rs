//! A yes that makes something new from an entry, and a "no" whose mark was there
//! at the click but which changes that entry only after the yes has read it
//! (finding A1 of the review of `w-gv4`): nothing about marks tells of it, so
//! the yes has to look at the entry once more (`Gate::still_says`).

use mimir_core::access::BAR_SAVED;
use mimir_core::bar_sets::BAR_KIND;
use mimir_core::sets::SET_KIND;

use super::takings::counting_rules;
use super::*;

/// The second half of a "no": the entry, without the mark.
type Write = fn(&Store, &Seals, &str);

struct Row {
    name: &'static str,
    given: fn(&Two) -> String,
    /// The word of the log the yes writes after it has read the entry.
    logs: &'static str,
    yes: fn(&Gate, &str) -> bool,
    no: Write,
    /// What that "no" said holds.
    holds: fn(&Gate, &str) -> bool,
}

/// Writes an entry anew as this changes it, with its seal.
fn written_anew(store: &Store, seals: &Seals, kind: &str, id: &str, change: fn(&mut Value)) {
    let entry = store.raw_get::<Value>(kind, id).unwrap();
    let mut value = entry.and_then(|entry| entry.value).expect("it is there");
    change(&mut value);
    store.put(kind, id, &value).unwrap();
    assert!(seals.seal_written(kind, id, &value));
}

static ROWS: [Row; 3] = [
    // `Gate::change_set`.
    Row {
        name: "a set",
        given: |two| {
            let set = two.one.add_set(two.one.clicked(), "Mine").expect("a set");
            for rule in ["git diff", "git log"] {
                assert!(two.one.add_set_rule(&set, &words(rule)));
            }
            set
        },
        logs: SET_SAVED,
        yes: |gate, set| gate.add_set_rule(set, &words("git status")),
        no: |store, seals, set| {
            written_anew(store, seals, SET_KIND, set, |value| {
                let rules = value["rules"].as_array_mut().expect("rules");
                rules.retain(|rule| rule["id"] != "git_diff");
                assert_eq!(rules.len(), 1);
            });
        },
        holds: |gate, set| counting_rules(gate, set) == ["git_log"],
    },
    // `Gate::change_bar`.
    Row {
        name: "a bar list",
        given: |two| {
            let list = two.one.add_bar_list("Mine").expect("a list");
            assert!(two.one.add_bar_rule(&list, &words("make clean")));
            list
        },
        logs: BAR_SAVED,
        yes: |gate, list| gate.remove_bar_rule(gate.clicked(), list, &words("make clean")),
        no: |store, seals, list| {
            written_anew(store, seals, BAR_KIND, list, |value| {
                let rules = value["rules"].as_array_mut().expect("rules");
                rules.push(json!(["make", "distclean"]));
            });
        },
        holds: |gate, list| {
            let lists = gate.bar_lists();
            let kept = lists.iter().find(|kept| kept.id == list);
            kept.is_some_and(|kept| {
                let bars = |rule: &str| kept.rules.contains(&words(rule));
                bars("make clean") && bars("make distclean")
            })
        },
    },
    // `Gate::rename_preset`.
    Row {
        name: "a preset",
        given: |two| {
            let fits = HookEntry::Fits;
            let shown = two.one.posture(fits).as_preset().expect("known").preset;
            let clicked = two.one.clicked();
            let saved = two.one.save_preset(clicked, "Mine", "", fits, &shown);
            saved.expect("saved")
        },
        logs: PRESET_SAVED,
        yes: |gate, id| gate.rename_preset(gate.clicked(), id, "Other", "").is_ok(),
        no: |store, seals, id| {
            assert!(store.delete(PRESET_KIND, id).unwrap());
            assert!(seals.unseal(PRESET_KIND, id));
        },
        holds: |gate, _| gate.own_presets().is_empty(),
    },
];

/// Fails if the yes writes what it made from the entry of before: without
/// `Gate::still_says` in the function named at the row.
#[test]
fn a_yes_made_from_what_is_not_there_any_more_comes_to_nothing() {
    for row in &ROWS {
        for vault in [true, false] {
            let case = format!("{}, vault {vault}", row.name);
            let two = Two::new(vault);
            let id = (row.given)(&two);
            assert!(!(row.holds)(&two.one, &id), "{case}: not yet");
            let (store, seals, no) = (two.store.clone(), two.seals(), row.no);
            let entry = id.clone();
            let step: Step = Box::new(move || no(&store, &seals, &entry));
            *two.log.step.lock().unwrap() = Some((row.logs, step));

            assert!(!(row.yes)(&two.one, &id), "{case}");
            two.the_no_came();
            for window in [&two.one, &two.starts_anew()] {
                assert!((row.holds)(window, &id), "{case}");
            }
        }
    }
}
