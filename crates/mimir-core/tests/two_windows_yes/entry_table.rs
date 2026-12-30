//! What an entry holds, over every moment of a yes: the table for the kinds that
//! `limits_table.rs` cannot carry, for its model knows levels and the machine and
//! no entry (`docs/SPEC.md`, "Ein Ja schreibt nie an Ort und Stelle"; the review
//! of 29 December 2026, missing test 7).
//!
//! The first window writes a yes. At one of its writes, or right after the vault
//! took one of its seals, something happens: the user says no to this very thing
//! in the other window, or to another one, or the first window is ended there, or
//! both. Whatever the moment is:
//!
//! 1. A "no" wins. What it took away holds in no window and after no start.
//! 2. Nothing is wider than the user's last word: a yes that says it came to
//!    nothing gave nothing, and one that says it did is whole.
//! 3. A run that is ended leaves what stood there or what the yes said, and never
//!    less than both; and no "no" is lost with it. But for the hook of this
//!    machine: where it leaves two lists to choose from, the hook asks
//!    (`two_entries.rs`).
//! 4. A "no" about something else takes nothing of what stood there, and nothing
//!    is said to be lost.
//!
//! A kind that gives something by an entry belongs in [`ROWS`].

use std::sync::atomic::{AtomicBool, Ordering};

use mimir_core::access::{DeveloperMode, OwnStanding, YES_NOT_TAKEN_BACK};

use super::takings::{counting_rules, set_is_on};
use super::*;

/// The one kind of which a yes that broke off can leave two that count.
const A_SET_OF_A_PANE: &str = "a set of a pane";

struct Row {
    name: &'static str,
    /// What the user gave before; what the others are about.
    given: fn(&Two) -> String,
    yes: fn(&Gate, &str) -> bool,
    /// The "no" to the same thing.
    no: fn(&Gate, &str),
    /// What that "no" takes away still holds.
    holds: fn(&Gate, &str) -> bool,
    /// What the user gave before stands.
    stands: fn(&Gate, &str) -> bool,
    /// What the yes gives holds.
    gained: fn(&Gate, &str) -> bool,
}

const LEVEL: fn(Level) -> UserChange = |highest| UserChange::PaneLevel { pane: 1, highest };
const SIMPLE: fn(bool) -> UserChange = |on| UserChange::SimpleCommands {
    pane: 1,
    site: PaneSite::Local,
    on,
};

fn does(gate: &Gate, change: UserChange) -> bool {
    gate.finish(gate.begin_unticketed(change))
}

fn own_names(gate: &Gate) -> Vec<String> {
    let listed = gate.own_presets().into_iter();
    listed
        .filter_map(|listed| match listed.standing {
            OwnStanding::Counts(own) => Some(own.name),
            _ => None,
        })
        .collect()
}

fn bars(gate: &Gate, list: &str, rule: &str) -> bool {
    let lists = gate.bar_lists();
    let kept = lists.iter().find(|kept| kept.id == list);
    kept.is_some_and(|kept| kept.rules.contains(&words(rule)))
}

/// Two sets, the first one on in the pane.
fn two_sets(id: &str) -> (&str, &str) {
    id.split_once(' ').expect("two sets")
}

static ROWS: [Row; 10] = [
    Row {
        name: "a rule",
        given: |two| {
            let host = Allows::Host("example.org".to_owned());
            assert!(two.one.add_rule(&host));
            let rules = two.one.rules();
            let given = rules.iter().find(|rule| rule.allows == host);
            given.expect("given").id.clone()
        },
        yes: |gate, _| gate.add_rule(&a_tool()),
        no: |gate, id| {
            gate.remove_rule(id);
        },
        holds: |gate, id| gate.rules().iter().any(|rule| rule.id == id),
        stands: |gate, id| gate.rules().iter().any(|rule| rule.id == id),
        gained: |gate, _| gate.rules().iter().any(|rule| rule.allows == a_tool()),
    },
    Row {
        name: "the developer mode",
        given: |two| {
            let mode = DeveloperMode {
                ssh: false,
                ..DEVELOPER_ON
            };
            assert!(two.one.set_developer_unticketed(mode));
            String::new()
        },
        yes: |gate, _| gate.set_developer_unticketed(DEVELOPER_ON),
        no: |gate, _| {
            does(gate, UserChange::Developer(DeveloperMode::default()));
        },
        holds: |gate, _| gate.developer().on,
        stands: |gate, _| gate.developer().on,
        gained: |gate, _| gate.developer().ssh_free(),
    },
    Row {
        name: "simple commands",
        given: |_| String::new(),
        yes: |gate, _| does(gate, SIMPLE(true)),
        no: |gate, _| {
            does(gate, SIMPLE(false));
        },
        holds: |gate, _| gate.simple_commands_unasked(1),
        stands: |_, _| true,
        gained: |gate, _| gate.simple_commands_unasked(1),
    },
    Row {
        name: "a rule more in a set",
        given: |two| {
            let set = two.one.add_set(two.one.clicked(), "Mine").expect("a set");
            assert!(two.one.add_set_rule(&set, &words("git diff")));
            set
        },
        yes: |gate, set| gate.add_set_rule(set, &words("git status")),
        no: |gate, set| {
            gate.remove_set_rule(set, "git_diff");
        },
        holds: |gate, set| counting_rules(gate, set).contains(&"git_diff".to_owned()),
        stands: |gate, set| counting_rules(gate, set).contains(&"git_diff".to_owned()),
        gained: |gate, set| counting_rules(gate, set).contains(&"git_status".to_owned()),
    },
    Row {
        name: A_SET_OF_A_PANE,
        given: |two| {
            let set = |name, rule| {
                let set = two.one.add_set(two.one.clicked(), name).expect("a set");
                assert!(two.one.add_set_rule(&set, &words(rule)));
                set
            };
            let (first, second) = (set("One", "git diff"), set("Two", "git status"));
            assert!(two.one.set_pane_set_unticketed(1, &first, true));
            format!("{first} {second}")
        },
        yes: |gate, sets| gate.set_pane_set_unticketed(1, two_sets(sets).1, true),
        no: |gate, sets| {
            gate.set_pane_set_unticketed(1, two_sets(sets).0, false);
        },
        holds: |gate, sets| set_is_on(gate, 1, two_sets(sets).0),
        stands: |gate, sets| set_is_on(gate, 1, two_sets(sets).0),
        gained: |gate, sets| set_is_on(gate, 1, two_sets(sets).1),
    },
    Row {
        name: "a preset",
        given: |two| {
            let fits = HookEntry::Fits;
            let shown = two.one.posture(fits).as_preset().expect("known").preset;
            let clicked = two.one.clicked();
            let saved = two.one.save_preset(clicked, "Mine", "", fits, &shown);
            saved.expect("saved")
        },
        yes: |gate, id| gate.rename_preset(gate.clicked(), id, "Other", "").is_ok(),
        no: |gate, id| {
            gate.remove_preset(id);
        },
        holds: |gate, _| !own_names(gate).is_empty(),
        stands: |gate, _| own_names(gate).len() == 1,
        gained: |gate, _| own_names(gate) == ["Other"],
    },
    Row {
        name: "the end of a pattern",
        given: |two| {
            assert!(two.one.add_own_pattern(&words("terraform destroy")));
            two.one.own_patterns()[0].id.clone()
        },
        yes: |gate, id| gate.remove_own_pattern(id),
        no: |gate, _| {
            assert!(gate.add_own_pattern(&words("terraform destroy")));
        },
        holds: |gate, _| gate.own_patterns().is_empty(),
        stands: |_, _| true,
        gained: |gate, _| gate.own_patterns().is_empty(),
    },
    Row {
        name: "a rule less in a bar list",
        given: |two| {
            let list = two.one.add_bar_list("Mine").expect("a list");
            assert!(two.one.add_bar_rule(&list, &words("make clean")));
            list
        },
        yes: |gate, list| gate.remove_bar_rule(gate.clicked(), list, &words("make clean")),
        no: |gate, list| {
            gate.add_bar_rule(list, &words("make distclean"));
        },
        holds: |gate, list| !bars(gate, list, "make distclean"),
        stands: |gate, list| gate.bar_lists().iter().any(|kept| kept.id == list),
        gained: |gate, list| !bars(gate, list, "make clean"),
    },
    Row {
        name: "a higher level",
        given: |two| {
            does(&two.one, LEVEL(Level::Write));
            String::new()
        },
        yes: |gate, _| does(gate, LEVEL(Level::Run)),
        no: |gate, _| {
            does(gate, LEVEL(Level::Read));
        },
        holds: |gate, _| gate.pane_level(1) > Level::Read,
        stands: |gate, _| gate.pane_level(1) >= Level::Write,
        gained: |gate, _| gate.pane_level(1) == Level::Run,
    },
    Row {
        name: "only bar, by another list",
        given: |two| {
            let list = two.one.add_bar_list("Mine").expect("a list");
            assert!(two.one.local_hook_only_bar(two.one.clicked(), None));
            list
        },
        yes: |gate, list| gate.local_hook_only_bar(gate.clicked(), Some(list)),
        no: |gate, _| {
            let _ = gate.local_hook_asks();
        },
        holds: |gate, _| gate.local_hook_mode().counts,
        stands: |gate, _| gate.local_hook_mode().counts,
        gained: |gate, list| {
            let mode = gate.local_hook_mode();
            let says = mode.says.filter(|_| mode.counts);
            says.is_some_and(|says| says.bar_set.as_deref() == Some(list))
        },
    },
];

/// When it happens.
#[derive(Debug, Clone, Copy)]
enum At {
    /// The first window is about to write, after this many writes.
    Write(usize),
    /// The vault has just taken a seal, or the end of one, after this many.
    Seal(usize),
}

/// What happens there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Happens {
    TheNo,
    AnotherNo,
    TheNoAndTheEnd,
    TheEnd,
}

const HAPPENS: [Happens; 4] = [
    Happens::TheNo,
    Happens::AnotherNo,
    Happens::TheNoAndTheEnd,
    Happens::TheEnd,
];

impl Happens {
    fn ends_the_run(self) -> bool {
        matches!(self, Happens::TheNoAndTheEnd | Happens::TheEnd)
    }
}

impl Two {
    /// Puts it there. Whether it came is told by what this returns.
    fn has(&self, row: &'static Row, id: &str, happens: Happens, at: At) -> Arc<AtomicBool> {
        let came = Arc::new(AtomicBool::new(false));
        let (comes, other, id) = (came.clone(), self.other.clone(), id.to_owned());
        let step: Step = Box::new(move || {
            comes.store(true, Ordering::SeqCst);
            match happens {
                Happens::TheNo | Happens::TheNoAndTheEnd => (row.no)(&other, &id),
                Happens::AnotherNo => {
                    does(&other, isolated(9));
                }
                Happens::TheEnd => {}
            }
            assert!(!happens.ends_the_run(), "the run ends here, as it should");
        });
        match at {
            At::Write(writes) => *self.at_write.lock().unwrap() = Some((writes, step)),
            At::Seal(seals) => after_seal(self.place.clone(), seals, step),
        }
        came
    }
}

fn after_seal(place: Arc<MemorySeals>, seals: usize, step: Step) {
    let next = place.clone();
    place.after_put(INDEX_NAME, move || match seals {
        0 => step(),
        _ => after_seal(next, seals - 1, step),
    });
}

/// One row at one moment. `false` if the yes has no such moment.
fn holds_at(row: &'static Row, counts: Counts, happens: Happens, at: At) -> bool {
    let case = format!("{}, {counts:?}, {happens:?} at {at:?}", row.name);
    let two = Two::counting(counts);
    // The mark and the index are made by the first yes.
    let first = Allows::Host("first.example".to_owned());
    assert!(two.one.add_rule(&first), "{case}");
    if happens == Happens::TheEnd && row.name == A_SET_OF_A_PANE {
        // The start of every run makes the register, and only with it are two
        // choices of sets settled. Not where the user says no: the register
        // would hold that word as well, and here the entries hold it alone.
        two.one.settle_seals();
    }
    let id = (row.given)(&two);
    assert!((row.stands)(&two.one, &id), "{case}: given");

    let came = two.has(row, &id, happens, at);
    let done = two.may_break_off(|one| (row.yes)(one, &id));
    if !came.load(Ordering::SeqCst) {
        return false;
    }
    assert_eq!(done.is_none(), happens.ends_the_run(), "{case}: the end");

    // One that was ended is gone; the other window and every later run are not.
    let next = two.starts_anew();
    let mut windows = vec![two.other.clone(), next.clone()];
    if done.is_some() {
        windows.push(two.one.clone());
    }
    let the_no = matches!(happens, Happens::TheNo | Happens::TheNoAndTheEnd);
    let taken = |windows: &[Arc<Gate>], when: &str| {
        for (at, window) in windows.iter().enumerate() {
            let holds = (row.holds)(window, &id);
            assert!(!(the_no && holds), "{case}: the no, {when}, in {at}");
        }
    };
    taken(&windows, "at once");
    if done == Some(false) {
        for window in [&two.one, &next] {
            assert!(!(row.gained)(window, &id), "{case}: said to be nothing");
        }
    }
    let is_disputed = two.live(LOCAL_MODE_KIND).len() > 1;
    next.settle_seals();
    windows.push(two.starts_anew());
    taken(&windows, "settled");
    if is_disputed {
        assert_eq!(happens, Happens::TheEnd, "{case}: two words are left");
        for window in &windows {
            assert!(!(row.holds)(window, &id), "{case}: it asks");
        }
    } else if !the_no {
        let last = windows.last().expect("one");
        assert!((row.stands)(last, &id), "{case}: what stood there");
        if let Some(done) = done {
            assert!((row.stands)(&two.one, &id), "{case}: here as well");
            for window in [&two.one, last] {
                assert_eq!((row.gained)(window, &id), done, "{case}: as it said");
            }
        }
    }
    assert_eq!(two.times_said(YES_NOT_TAKEN_BACK), 0, "{case}");
    true
}

fn holds_at_every_moment(counts: Counts) {
    for row in &ROWS {
        for happens in HAPPENS {
            let mut came = 0;
            for writes in 0..8 {
                if !holds_at(row, counts, happens, At::Write(writes)) {
                    break;
                }
                came += 1;
            }
            // The mark is tried, and the entry is written.
            assert!(came >= 2, "{}, {counts:?}, {happens:?}: {came}", row.name);
            if counts == Counts::Sealed {
                let came = (0..3).filter(|seals| {
                    let at = At::Seal(*seals);
                    holds_at(row, counts, happens, at)
                });
                assert!(came.count() > 0, "{}, {happens:?}: no seal", row.name);
            }
        }
    }
}

/// Fails if the draft of a yes outlives a "no" (`Store::withdraw_prepared`), if
/// a yes that is void leaves its seal or takes the one of before
/// (`Gate::seal_as_before`), or if one that broke off after its seal is not
/// settled (`Gate::settle_drafts`).
#[test]
fn with_a_vault_a_no_wins_at_every_moment_of_a_yes() {
    holds_at_every_moment(Counts::Sealed);
}

/// The same where a note stands for the seal. Fails for the same, and if a yes
/// writes its entry in place: the note of a "no" was written over by it.
#[test]
fn with_notes_a_no_wins_at_every_moment_of_a_yes() {
    holds_at_every_moment(Counts::Noted);
}

/// The same where the entry is all there is, so its rename is the whole yes.
#[test]
fn without_either_a_no_wins_at_every_moment_of_a_yes() {
    holds_at_every_moment(Counts::AsStored);
}
