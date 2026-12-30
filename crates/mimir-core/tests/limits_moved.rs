//! The register takes over what the entries and seals of before restrict, and
//! follows them until they go (`mimir_core::limits`; `docs/SPEC.md`, "Eine
//! Einschränkung endet nur durch deinen Klick"; step 4 of the plan).
//!
//! What every test here asks: is never more in force than before? Everything
//! runs over data made here, in a directory of its own and a vault in memory.

mod takings;

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use mimir_core::access::{Gate, PaneSession, SealedKind, UserChange, PANE_LEVEL_KIND};
use mimir_core::bar_sets::BAR_KIND;
use mimir_core::limits::register::{Kept, Register, BARS_NAME, LIMITS_NAME};
use mimir_core::limits::{bar, hook, level, sets, Hook, Limits, Place, Shown};
use mimir_core::seal::{HowKept, MemorySeals, SealState, INDEX_NAME, PROFILE_KIND};
use mimir_core::sets::{PANE_SETS_KIND, REVIEW};
use mimir_proto::control::Level;
use mimir_proto::ssh::{SshProfile, SshPurpose};
use serde_json::{json, Value};

use takings::{words, Setup, Vault, MADE, PLANTED};

const PROFILE: &str = "aa11aa11aa11aa11aa11aa11aa11aa11";
/// The panes and the session each shows, on the host or here.
const PANES: [(u64, Option<&str>, &str); 3] = [
    (1, None, "pane-1"),
    (2, Some(PROFILE), "mimir-work"),
    (3, Some(PROFILE), "mimir-other"),
];

fn agent_host(setup: &Setup) {
    let profile = SshProfile {
        id: PROFILE.to_owned(),
        host: "10.0.0.5".to_owned(),
        user: "dev".to_owned(),
        purpose: Some(SshPurpose::AgentHost),
        agent_host: true,
        approval_sets: vec![REVIEW.to_owned()],
        ..SshProfile::default()
    };
    setup.store.put(PROFILE_KIND, PROFILE, &profile).unwrap();
    let content = serde_json::to_value(&profile).unwrap();
    assert!(setup.seals.seal_written(PROFILE_KIND, PROFILE, &content));
}

fn show(gate: &Gate, pane: u64) {
    let (_, profile, session) = PANES[usize::try_from(pane).unwrap() - 1];
    if let Some(profile) = profile {
        gate.set_pane_profile(pane, profile.to_owned());
    }
    let session = PaneSession {
        profile: profile.map(str::to_owned),
        session: session.to_owned(),
        created: MADE,
    };
    gate.set_pane_session(pane, session);
}

fn show_all(gate: &Gate) {
    for (pane, ..) in PANES {
        show(gate, pane);
    }
}

fn restart(setup: &mut Setup) -> Gate {
    let gate = setup.restart_whole();
    show_all(&gate);
    gate
}

/// Level and sets of every pane, and the rules of every bar list.
#[derive(Debug, Clone, PartialEq)]
struct Held {
    panes: Vec<(Level, BTreeSet<String>)>,
    bars: BTreeMap<String, BTreeSet<Vec<String>>>,
    only_bar: bool,
}

fn held(gate: &Gate) -> Held {
    let on = gate.pane_sets();
    let of = |(pane, ..): &(u64, Option<&str>, &str)| {
        let on = on.get(pane).map(|sets| sets.on.clone());
        (gate.pane_level(*pane), on.unwrap_or_default())
    };
    Held {
        panes: PANES.iter().map(of).collect(),
        bars: gate
            .bar_lists()
            .into_iter()
            .map(|list| (list.id, list.rules.into_iter().collect()))
            .collect(),
        only_bar: gate.local_hook_mode().counts,
    }
}

impl Held {
    fn allows_no_more_than(&self, before: &Self) -> bool {
        self.panes
            .iter()
            .zip(&before.panes)
            .all(|(now, then)| now.0 <= then.0 && now.1.is_subset(&then.1))
            && before
                .bars
                .iter()
                .all(|(id, rules)| self.bars.get(id).is_some_and(|now| now.is_superset(rules)))
            && (before.only_bar || !self.only_bar)
    }
}

/// What the register alone says, read by nobody who read it before.
fn register(place: &Arc<MemorySeals>) -> Limits {
    match Register::new(place.clone()).read(true) {
        Kept::Is(limits) => limits,
        other => panic!("there is a register that reads: {other:?}"),
    }
}

fn shown(pane: u64) -> Shown {
    let (_, profile, session) = PANES[usize::try_from(pane).unwrap() - 1];
    Shown {
        place: Place {
            profile: profile.map(str::to_owned),
            session: session.to_owned(),
        },
        made: Some(MADE),
        ours: false,
        by_profile: match profile {
            Some(_) => BTreeSet::from([REVIEW.to_owned()]),
            None => BTreeSet::new(),
        },
    }
}

/// Every file of the store and every value in the vault but the register.
fn old_data(setup: &Setup) -> Vec<(String, Vec<u8>)> {
    fn walk(directory: &std::path::Path, found: &mut Vec<(String, Vec<u8>)>) {
        for entry in std::fs::read_dir(directory).unwrap().flatten() {
            if entry.path().is_dir() {
                walk(&entry.path(), found);
            } else {
                let name = entry.path().display().to_string();
                found.push((name, std::fs::read(entry.path()).unwrap()));
            }
        }
    }
    let mut found = Vec::new();
    walk(setup.directory.path(), &mut found);
    found.sort();
    found
}

/// The seals of an index without the mark of the register, as text.
fn seals_but_the_mark(place: &MemorySeals) -> Vec<String> {
    let index: Value = serde_json::from_slice(&place.get_raw(INDEX_NAME).unwrap()).unwrap();
    let seals = index["seals"].as_array().expect("a list").clone();
    seals
        .iter()
        .filter(|seal| seal["kind"] != "limits")
        .map(Value::to_string)
        .collect()
}

/// One of every restriction, as a Mimir before the register wrote it: level
/// 1 here, level 3 and no set on the host, a choice of two sets here, a bar
/// list of the user's, and the hook that only bars.
struct Before {
    setup: Setup,
    set: String,
}

fn before() -> Before {
    let setup = Setup::new(Vault::Open);
    agent_host(&setup);
    let gate = setup.start_without_session();
    show_all(&gate);
    let set = gate.add_set(gate.clicked(), "Mine").expect("a set");
    assert!(gate.set_pane_set_unticketed(1, &set, true));
    assert!(gate.set_pane_set_unticketed(1, REVIEW, true));
    assert!(gate.set_pane_level_unticketed(1, Level::Read));
    assert!(!gate.set_pane_set_unticketed(2, REVIEW, false));
    assert!(gate.set_pane_level_unticketed(2, Level::Write));
    let list = gate.add_bar_list("Mine").expect("a list");
    assert!(gate.add_bar_rule(&list, &words("make-all")));
    assert!(gate.local_hook_only_bar(gate.clicked(), None));
    assert_eq!(
        Register::new(setup.place.clone()).read(false),
        Kept::Never,
        "nothing makes the register before the seals are settled"
    );
    Before { setup, set }
}

/// Everything is in the register, and reads there alone as it did in the
/// entries. Fails for each part `sealed_limits` or `Old::as_limits` leaves out.
#[test]
fn the_first_opening_takes_everything_over_and_touches_nothing_old() {
    let Before { mut setup, set } = before();
    let gate = restart(&mut setup);
    let was = held(&gate);
    let (files, seals) = (old_data(&setup), seals_but_the_mark(&setup.place));
    gate.settle_seals();
    assert_eq!(old_data(&setup), files, "the entries stay as they are");
    assert_eq!(seals_but_the_mark(&setup.place), seals, "and the seals");
    assert_eq!(held(&gate), was);

    let kept = register(&setup.place);
    let kept = Some(&kept);
    let both = BTreeSet::from([set, REVIEW.to_owned()]);
    assert_eq!(level(kept, &[], &shown(1)), Level::Read);
    assert_eq!(sets(kept, &[], &shown(1)), both);
    assert_eq!(level(kept, &[], &shown(2)), Level::Write);
    assert!(sets(kept, &[], &shown(2)).is_empty());
    assert_eq!(level(kept, &[], &shown(3)), Level::Run);
    assert_eq!(sets(kept, &[], &shown(3)), shown(3).by_profile);
    assert_eq!(hook(kept, &[]), Hook::OnlyBar(None));
    let (id, rules) = was.bars.first_key_value().expect("one list");
    assert_eq!(&bar(kept, &[], id), rules);

    // A second time, and after a restart: nothing is left to do.
    let writes = setup.place.writes();
    gate.settle_seals();
    let gate = restart(&mut setup);
    gate.settle_seals();
    assert_eq!(setup.place.writes(), writes);
    assert_eq!(held(&gate), was);
}

/// The states the reviews found, each made by somebody who can write the
/// files, and the vault refusing from every one of the writes on. Never more
/// in force than before, at once, after a restart and after the next try; and
/// nothing old changed.
///
/// Fails if the register is taken for one before it was read back and marked,
/// or if what stands in the seals is read less strictly than it can be meant.
#[test]
fn no_state_of_the_old_data_and_no_break_ever_loses_a_restriction() {
    type Harm = fn(&Setup);
    fn each(setup: &Setup, kind: &str, change: impl Fn(&mut Value)) {
        for id in setup.live(kind) {
            let mut value = setup.on_disk(kind, &id).unwrap();
            change(&mut value);
            setup.plant(kind, &id, &value);
        }
    }
    const KINDS: [&str; 3] = [PANE_LEVEL_KIND, PANE_SETS_KIND, BAR_KIND];
    let harms: [(&str, Harm); 7] = [
        ("whole", |_| {}),
        ("gone", |setup| {
            for kind in KINDS {
                for id in setup.live(kind) {
                    setup.store.delete(kind, &id).unwrap();
                }
            }
        }),
        ("raised", |setup| {
            each(setup, PANE_LEVEL_KIND, |value| value["highest"] = json!(4));
            each(setup, PANE_SETS_KIND, |value| {
                value["sets"] = json!([REVIEW, PLANTED])
            });
            each(setup, BAR_KIND, |value| value["rules"] = json!([["ls"]]));
        }),
        ("renamed", |setup| {
            for kind in KINDS {
                each(setup, kind, |value| value["session"] = json!("mimir-other"));
            }
        }),
        ("doubled", |setup| {
            let place = json!({"profile": null, "session": "pane-1"});
            let mut value = place.clone();
            value["highest"] = json!(4);
            setup.plant(PANE_LEVEL_KIND, PLANTED, &value);
            let mut value = place;
            value["created"] = json!(MADE);
            value["sets"] = json!([REVIEW]);
            setup.plant(PANE_SETS_KIND, PLANTED, &value);
        }),
        ("malformed", |setup| {
            for kind in KINDS {
                each(setup, kind, |value| *value = json!({"session": 7}));
            }
        }),
        ("unsealed", |setup| {
            let value = json!({"profile": PROFILE, "session": "mimir-other", "highest": 2});
            setup.plant(PANE_LEVEL_KIND, PLANTED, &value);
        }),
    ];
    for (harm, does) in harms {
        for broken_at in [None, Some(BARS_NAME), Some(LIMITS_NAME), Some(INDEX_NAME)] {
            let case = format!("{harm}, broken at {broken_at:?}");
            let Before { mut setup, .. } = before();
            does(&setup);
            let gate = restart(&mut setup);
            let was = held(&gate);
            let (files, seals) = (old_data(&setup), seals_but_the_mark(&setup.place));

            if let Some(name) = broken_at {
                let place = setup.place.clone();
                setup
                    .place
                    .after_put(name, move || place.set_refuse_writes(true));
            }
            gate.settle_seals();
            let next = restart(&mut setup);
            for (when, gate) in [("at once", &gate), ("next start", &next)] {
                let now = held(gate);
                assert!(
                    now.allows_no_more_than(&was),
                    "{case}, {when}\nwas {was:?}\nis {now:?}"
                );
                assert_eq!(now, was, "{case}, {when}: and nobody is locked out");
            }
            if harm == "whole" && broken_at == Some(INDEX_NAME) {
                // What was made in one write is whole, before any click or
                // opening adds to it.
                let kept = register(&setup.place);
                for (pane, ..) in PANES {
                    let held = &was.panes[usize::try_from(pane).unwrap() - 1];
                    let shown = shown(pane);
                    assert_eq!(level(Some(&kept), &[], &shown), held.0, "{case}");
                    assert_eq!(sets(Some(&kept), &[], &shown), held.1, "{case}");
                }
                for (id, rules) in &was.bars {
                    assert_eq!(&bar(Some(&kept), &[], id), rules, "{case}");
                }
            }
            assert_eq!(old_data(&setup), files, "{case}: the entries");
            assert_eq!(seals_but_the_mark(&setup.place), seals, "{case}: the seals");

            // The disk takes writes again: the next opening ends it.
            setup.place.set_refuse_writes(false);
            let gate = restart(&mut setup);
            gate.settle_seals();
            let now = held(&gate);
            assert!(
                now.allows_no_more_than(&was),
                "{case}, done\nwas {was:?}\nis {now:?}"
            );
            assert_eq!(now, was, "{case}: and nothing is locked out by it");
            let _ = register(&setup.place);
            let writes = setup.place.writes();
            restart(&mut setup).settle_seals();
            assert_eq!(setup.place.writes(), writes, "{case}: a second time");
        }
    }
}

/// Two seals for one session, which no Mimir makes: the lowest level and no
/// set, in the register alone. Fails if `sealed_limits` takes the last one it
/// meets, or the higher one; or if one of the two choices is ended before they
/// are taken over (`Gate::settle_drafts`), for then the other one counts. That
/// holds for two that say the same and where one says more.
#[test]
fn of_two_words_about_one_session_the_stricter_is_taken_over() {
    for (first, second, more) in [(1, 4, false), (4, 1, false), (4, 1, true)] {
        let setup = Setup::new(Vault::Open);
        for (id, highest) in [(PLANTED, first), (PROFILE, second)] {
            let value = json!({"profile": null, "session": "pane-1", "highest": highest});
            setup.plant(PANE_LEVEL_KIND, id, &value);
            assert!(setup.seals.seal_written(PANE_LEVEL_KIND, id, &value));
            let mut sets = vec![REVIEW];
            if more && id == PLANTED {
                sets.push(PROFILE);
            }
            sets.sort_unstable();
            let value = json!({
                "profile": null, "session": "pane-1", "created": MADE, "sets": sets
            });
            setup.plant(PANE_SETS_KIND, id, &value);
            assert!(setup.seals.seal_written(PANE_SETS_KIND, id, &value));
        }
        setup.start_without_session().settle_seals();
        let kept = register(&setup.place);
        assert_eq!(level(Some(&kept), &[], &shown(1)), Level::Read);
        assert!(sets(Some(&kept), &[], &shown(1)).is_empty());
        assert_eq!(setup.live(PANE_SETS_KIND).len(), 2, "left as they were");
    }
}

/// What the register is for: the entries and the seals of before are lost, in
/// a vault that cannot tell (format 2), and the restriction holds.
///
/// Fails if `Gate::pane_levels` or `Gate::pane_sets` asks the entries alone.
#[test]
fn a_restriction_holds_when_its_entry_and_its_seal_are_gone() {
    let mut setup = Setup::new(Vault::Open);
    setup.place.set_rollback_checked(false);
    agent_host(&setup);
    let gate = setup.start_without_session();
    show_all(&gate);
    gate.settle_seals();
    let older = setup.place.get_raw(INDEX_NAME).unwrap();
    let was = held(&gate);
    assert_eq!(was.panes[1], (Level::Run, shown(2).by_profile));

    assert!(gate.set_pane_level_unticketed(2, Level::Navigate));
    assert!(!gate.set_pane_set_unticketed(2, REVIEW, false));
    setup.place.put_raw(INDEX_NAME, &older);
    for kind in [PANE_LEVEL_KIND, PANE_SETS_KIND] {
        for id in setup.live(kind) {
            setup.store.delete(kind, &id).unwrap();
        }
    }
    let gate = restart(&mut setup);
    gate.settle_seals();
    assert_eq!(held(&gate).panes[1], (Level::Navigate, BTreeSet::new()));
    // The page lists it for a session without a pane, and lifts it there.
    let gate = setup.restart_whole();
    let limits = gate.kept_limits();
    assert_eq!(limits.len(), 1, "{limits:?}");
    assert_eq!(limits[0].highest, Some(Level::Navigate));
    assert_eq!(limits[0].sets, Some(Vec::new()));
    assert!(gate.lift_kept_limit(gate.clicked(), &limits[0]));
    let gate = restart(&mut setup);
    assert_eq!(held(&gate), was, "lifted");
}

/// Numbers that look random and are the same in every run (xorshift).
struct Dice(u64);

impl Dice {
    fn below(&mut self, sides: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        usize::try_from(self.0 >> 33).unwrap() % sides
    }
}

/// The same clicks over a Mimir with the register and over one that never
/// made it: the same is in force after each, in the same run and after a
/// restart, and the register alone says no more. So the register follows
/// every way to restrict and every way to lift.
///
/// Fails for each word that is left out where an entry is written.
#[test]
fn the_register_follows_every_click() {
    for round in 1..=40_u64 {
        let mut dice = Dice(round * 7919);
        let mut both = [true, false].map(|with| {
            let setup = Setup::new(Vault::Open);
            agent_host(&setup);
            let gate = setup.start_without_session();
            show_all(&gate);
            if with {
                gate.settle_seals();
            }
            let set = gate.add_set(gate.clicked(), "Mine").expect("a set");
            (setup, gate, set)
        });
        let mut said = Vec::new();
        for _ in 0..12 {
            let pane = u64::try_from(dice.below(3)).unwrap() + 1;
            let (what, which, own) = (dice.below(9), dice.below(4), dice.below(2) == 0);
            said.push((what, pane, which, own));
            for (setup, gate, mine) in &mut both {
                let set = if own { mine.as_str() } else { REVIEW };
                match what {
                    0..=2 => {
                        gate.set_pane_level_unticketed(pane, Level::ALL[which]);
                    }
                    3 | 4 => {
                        gate.set_pane_set_unticketed(pane, set, true);
                    }
                    5 => {
                        gate.set_pane_set_unticketed(pane, set, false);
                    }
                    6 => {
                        for isolated in [true, false] {
                            let change = UserChange::Isolated { pane, isolated };
                            gate.finish(gate.begin_unticketed(change));
                        }
                    }
                    7 => {
                        let (_, profile, session) = PANES[usize::try_from(pane).unwrap() - 1];
                        gate.forget_pane(pane);
                        gate.end_switch(pane, profile, session);
                        *gate = restart(setup);
                    }
                    _ => *gate = restart(setup),
                }
            }
            let [(setup, with, _), (_, without, _)] = &both;
            let (mut now, wanted) = (held(with), held(without));
            // The ids of the two sets of the user differ.
            let ids = [&both[0].2, &both[1].2];
            for (_, on) in &mut now.panes {
                if on.remove(ids[0]) {
                    on.insert(ids[1].clone());
                }
            }
            assert_eq!(now, wanted, "round {round}: {said:?}");
            let kept = register(&setup.place);
            for (pane, ..) in PANES {
                let at = usize::try_from(pane).unwrap() - 1;
                assert_eq!(
                    level(Some(&kept), &[], &shown(pane)),
                    wanted.panes[at].0,
                    "round {round}, pane {pane}: {said:?}"
                );
            }
        }
    }
}

/// Clicked while the vault is locked, and Mimir ends before it is opened: the
/// entry says it, and the next opening takes it in. Fails if
/// `Gate::settle_limits` takes in nothing once there is a register.
#[test]
fn what_was_restricted_while_locked_reaches_the_register_at_the_next_opening() {
    let mut setup = Setup::new(Vault::Locked);
    agent_host(&setup);
    let gate = setup.start_without_session();
    show_all(&gate);
    gate.settle_seals();
    assert!(gate.set_pane_level_unticketed(2, Level::Write));
    let list = gate.add_bar_list("Mine").expect("a list");
    setup.place.lock();
    assert!(gate.set_pane_level_unticketed(2, Level::Read));
    assert!(gate.add_bar_rule(&list, &words("make-all")));
    assert_eq!(gate.local_hook_asks(), HowKept::Noted);
    assert_eq!(gate.pane_level(2), Level::Read);
    let gate = restart(&mut setup);
    setup.place.unlock();
    gate.settle_seals();
    let kept = register(&setup.place);
    assert_eq!(level(Some(&kept), &[], &shown(2)), Level::Read);
}

/// Finding M1 of the review of 26 December 2026, through the gate: the yes of
/// this window was clicked, and before it is written another window says no.
/// The no stands; the window shows it, and a new yes counts.
///
/// Fails if `Gate::gives` looks at the takings of its own window alone.
#[test]
fn a_no_in_another_window_stands_against_a_yes_clicked_before_it() {
    let setup = Setup::new(Vault::Open);
    agent_host(&setup);
    let gate = setup.start_without_session();
    show_all(&gate);
    gate.settle_seals();
    assert!(gate.set_pane_level_unticketed(2, Level::Write));

    let yes = gate.begin_unticketed(UserChange::PaneLevel {
        pane: 2,
        highest: Level::Run,
    });
    let other = Register::new(setup.place.clone());
    other
        .take(&mimir_core::limits::Take::AtMost(shown(2), Level::Read))
        .unwrap();
    assert!(!gate.finish(yes), "the user has not seen the other no");
    assert_eq!(
        gate.pane_level(2),
        Level::Read,
        "and now the window shows it"
    );
    // Back to what the entry of before says all along, and beyond it.
    for highest in [Level::Write, Level::Run] {
        assert!(gate.set_pane_level_unticketed(2, highest));
        assert_eq!(gate.pane_level(2), highest);
    }
}

/// Somebody plants a level, the user chooses the very same one, and the file
/// goes again: the click was the user's word and holds (finding H4 a of the
/// second review of 25 December 2026). Fails if a click that finds the entry
/// low enough says nothing to the register.
#[test]
fn a_planted_level_never_stands_for_the_click() {
    let mut setup = Setup::new(Vault::Open);
    agent_host(&setup);
    let gate = setup.start_without_session();
    show_all(&gate);
    gate.settle_seals();
    let value = json!({"profile": PROFILE, "session": "mimir-work", "highest": 2});
    setup.plant(PANE_LEVEL_KIND, PLANTED, &value);
    assert_eq!(gate.pane_level(2), Level::Navigate);
    assert!(gate.set_pane_level_unticketed(2, Level::Navigate));
    setup.store.delete(PANE_LEVEL_KIND, PLANTED).unwrap();
    assert_eq!(restart(&mut setup).pane_level(2), Level::Navigate);
}

/// Made anew after a loss in the run that had read it: nothing of what this
/// run remembers is believed, for another window may have lowered something
/// since (turned round on 27 December 2026, finding M1 of the review of
/// `0ff8ebee..cbf46a5f`: a level came back higher than the user chose it, for
/// good). Fails if `Seals::limits_anew` goes by its memory or by the seals.
#[test]
fn a_register_made_anew_believes_nothing_this_run_remembers() {
    let mut setup = Setup::new(Vault::Open);
    agent_host(&setup);
    let gate = setup.start_without_session();
    show_all(&gate);
    gate.settle_seals();
    let other = Register::new(setup.place.clone());
    other
        .take(&mimir_core::limits::Take::AtMost(shown(3), Level::Read))
        .unwrap();
    assert!(gate.set_pane_level_unticketed(1, Level::Write));
    assert_eq!(gate.pane_level(3), Level::Read, "read with the click");
    setup.place.take_away(LIMITS_NAME);
    setup.place.lock();
    setup.place.unlock();
    assert_eq!(gate.seal_state(), SealState::Unreadable);
    assert!(setup.seals.start_anew());
    let gate = restart(&mut setup);
    for pane in 1..=3 {
        assert_eq!(gate.pane_level(pane), Level::Read);
    }
    // One click gives one of them back, for good.
    assert!(gate.set_pane_level_unticketed(1, Level::Write));
    let gate = restart(&mut setup);
    assert_eq!(gate.pane_level(1), Level::Write);
    assert_eq!(gate.pane_level(2), Level::Read);
}

/// The same for a yes the register has no word in before it is written: the
/// rule stays in the bar list and in its entry. Fails if `Gate::gives` does
/// not ask what other windows restricted since the click.
#[test]
fn a_no_in_another_window_stands_against_every_kind_of_yes() {
    let setup = Setup::new(Vault::Open);
    let gate = setup.start_without_session();
    show(&gate, 1);
    gate.settle_seals();
    let list = gate.add_bar_list("Mine").expect("a list");
    assert!(gate.add_bar_rule(&list, &words("make-all")));
    let clicked = gate.clicked();
    let other = Register::new(setup.place.clone());
    other
        .take(&mimir_core::limits::Take::AtMost(shown(1), Level::Read))
        .unwrap();
    assert!(!gate.remove_bar_rule(clicked, &list, &words("make-all")));
    let rules = |gate: &Gate| gate.bar_lists().remove(0).rules;
    assert!(rules(&gate).contains(&words("make-all")));
    assert!(gate.remove_bar_rule(gate.clicked(), &list, &words("make-all")));
    assert!(!rules(&gate).contains(&words("make-all")));
}

/// The register is taken away: the strictest holds, no right can be given,
/// and "Siegel neu anlegen" writes it anew, no less strict than what is known,
/// and with nothing allowed where nobody knows.
///
/// Fails if a missing register counts as none, or if it is made anew from the
/// entries of before alone.
#[test]
fn a_register_that_is_gone_holds_everything_back_until_it_is_made_anew() {
    for format_3 in [true, false] {
        for name in [LIMITS_NAME, BARS_NAME] {
            let Before { mut setup, .. } = before();
            setup.place.set_rollback_checked(format_3);
            let gate = restart(&mut setup);
            gate.settle_seals();
            let was = held(&gate);
            setup.place.take_away(name);
            let gate = restart(&mut setup);
            gate.settle_seals();
            let case = format!("{name}, format 3: {format_3}");
            // What the page shows says the same as the check of a call.
            let shown = gate.pane_levels();
            assert!(PANES.iter().all(|(pane, ..)| shown[pane] == Level::Read));
            for (highest, on) in &held(&gate).panes {
                assert_eq!((*highest, on.len()), (Level::Read, 0), "{case}");
            }
            assert_eq!(gate.seal_state(), SealState::Unreadable, "{case}");
            assert!(!gate.set_pane_level_unticketed(3, Level::Run), "{case}");
            assert_eq!(gate.pane_level(3), Level::Read, "{case}");

            assert!(setup.seals.start_anew(), "{case}");
            // Where the levels and sets read still, they are what they were.
            // Where they do not, this run never read them, and what the
            // seals say is not all there was: nothing is given back beyond
            // it (`limits_lost.rs`).
            let holds = |gate: &Gate, when: &str| {
                let now = held(gate);
                if name == BARS_NAME {
                    assert_eq!(now, was, "{case}{when}");
                } else {
                    assert!(now.allows_no_more_than(&was), "{case}{when}: {now:?}");
                    assert_eq!(now.panes[2], (Level::Read, BTreeSet::new()), "{case}");
                    assert_eq!(now.bars, was.bars, "{case}{when}");
                }
            };
            holds(&gate, "");
            assert!(!setup.seals.start_anew(), "{case}: only while it is lost");
            holds(&restart(&mut setup), ": after a restart");
        }
    }
}

/// The user ends the vault and sets another one up in the same run: the
/// register of the first one is not missed in the second. Fails if
/// `Seals::vault_ended` leaves what was read of it.
#[test]
fn another_vault_in_the_same_run_gets_a_register_of_its_own() {
    let setup = Setup::new(Vault::Open);
    let gate = setup.start_without_session();
    show(&gate, 1);
    gate.settle_seals();
    assert!(gate.set_pane_level_unticketed(1, Level::Read));
    setup.place.remove();
    setup.seals.vault_ended();
    assert!(!gate.seal_state().waits_for_vault());
    assert_eq!(gate.pane_level(1), Level::Read, "its entry says it");
    setup.place.unlock();
    assert!(matches!(gate.seal_state(), SealState::Open { .. }));
    gate.settle_seals();
    assert!(matches!(gate.seal_state(), SealState::Open { .. }));
    let _ = register(&setup.place);
}

/// A session of this machine that tmux does not list any more is forgotten,
/// one on a host never is, and neither is anything without tmux's word. Fails
/// if `Gate::lift_gone` goes by another list, or is left out: then the
/// register fills up with sessions of long ago.
#[test]
fn only_tmux_ends_what_the_register_keeps_of_a_session() {
    let mut setup = Setup::new(Vault::Open);
    agent_host(&setup);
    let gate = setup.start_without_session();
    show_all(&gate);
    gate.settle_seals();
    assert!(gate.set_pane_level_unticketed(1, Level::Read));
    assert!(gate.set_pane_level_unticketed(2, Level::Read));
    let levels = |setup: &Setup| {
        let kept = register(&setup.place);
        [1, 2].map(|pane| level(Some(&kept), &[], &shown(pane)))
    };
    let gate = setup.restart_whole();
    gate.end_gone_switches(None, Some(&[]));
    assert_eq!(levels(&setup), [Level::Read, Level::Read]);
    gate.end_gone_switches(Some(&["pane-1".to_owned()]), Some(&[]));
    assert_eq!(levels(&setup), [Level::Read, Level::Read]);
    gate.end_gone_switches(Some(&[]), Some(&[]));
    assert_eq!(levels(&setup), [Level::Run, Level::Read]);
}

/// What the user confirms on the page "AI" is their word in the register as
/// well: a level raised outside, and a choice nobody sealed. Fails if
/// `Gate::lift_with` is left out.
#[test]
fn what_is_confirmed_on_the_page_reaches_the_register() {
    let mut setup = Setup::new(Vault::Open);
    agent_host(&setup);
    let gate = setup.start_without_session();
    show_all(&gate);
    // Before the register is made: from then on a click writes no entry.
    assert!(gate.set_pane_level_unticketed(2, Level::Read));
    gate.settle_seals();
    let id = setup.live(PANE_LEVEL_KIND).remove(0);
    let mut raised = setup.on_disk(PANE_LEVEL_KIND, &id).unwrap();
    raised["highest"] = json!(3);
    setup.plant(PANE_LEVEL_KIND, &id, &raised);
    let choice = json!({
        "profile": null, "session": "pane-1", "created": MADE, "sets": [REVIEW]
    });
    setup.plant(PANE_SETS_KIND, PLANTED, &choice);
    assert_eq!(gate.pane_level(2), Level::Read);
    let waits = gate.unconfirmed();
    for kind in [SealedKind::PaneLevelRemoved, SealedKind::PaneSets] {
        let entry = waits.iter().find(|entry| entry.kind == kind);
        assert!(gate.confirm(gate.clicked(), entry.expect("listed")));
    }
    let gate = restart(&mut setup);
    assert_eq!(gate.pane_level(2), Level::Write);
    assert_eq!(held(&gate).panes[0].1, BTreeSet::from([REVIEW.to_owned()]));
}
