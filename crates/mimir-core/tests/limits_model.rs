//! The model of what the user restricted (`mimir_core::limits`), over some
//! thousand made-up sequences from a fixed seed, so that a failure comes back
//! with the same numbers.
//!
//! The four sentences the model stands on: a word that takes never allows
//! more, two of them say the same in either order, a word that gives changes
//! what it names and nothing else, and a file never allows more.

use std::collections::BTreeSet;

use mimir_core::limits::{
    bar, bar_name, hook, level, machine_levels, machine_taken, sets, standing, Give, Hook, Limits,
    MachineItem, Note, Place, Refused, Rule, Shown, Standing, Take, MAX_SESSIONS,
};
use mimir_proto::control::{Level, Levels};

const ROUNDS: u64 = 3_000;
const SETS: [&str; 4] = ["a", "b", "c", "d"];
const LISTS: [&str; 2] = ["one", "two"];

/// Numbers that look random and are the same in every run (xorshift).
struct Dice(u64);

impl Dice {
    fn below(&mut self, sides: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        usize::try_from(self.0 >> 33).unwrap() % sides
    }

    fn some_sets(&mut self) -> BTreeSet<String> {
        let all = SETS.iter().filter(|_| self.below(2) == 0);
        all.map(|set| (*set).to_owned()).collect()
    }

    fn set(&mut self) -> String {
        SETS[self.below(SETS.len())].to_owned()
    }

    fn level(&mut self) -> Level {
        Level::ALL[self.below(4)]
    }

    fn list(&mut self) -> String {
        LISTS[self.below(LISTS.len())].to_owned()
    }

    fn rules(&mut self) -> BTreeSet<Rule> {
        let all = ["halt", "make clean", "rm"];
        let some = all.iter().filter(|_| self.below(2) == 0);
        some.map(|rule| words(rule)).collect()
    }

    fn take(&mut self, world: &[Shown]) -> Take {
        let shown = world[self.below(world.len())].clone();
        match self.below(9) {
            8 => Take::StandingHeld,
            7 => Take::MachineLevelOff(self.level()),
            6 => Take::NoOthers(shown, self.some_sets()),
            0 => Take::AtMost(shown, self.level()),
            1 => Take::SetOff(shown, self.set()),
            2 => Take::AllSetsOff(shown.place),
            3 => Take::LetGo(shown.place),
            4 => Take::HookAsks,
            _ => Take::Bar {
                list: self.list(),
                name: "list".to_owned(),
                rules: self.rules(),
            },
        }
    }

    fn give(&mut self, world: &[Shown]) -> Give {
        let shown = world[self.below(world.len())].clone();
        match self.below(8) {
            7 => Give::StandingCounts,
            6 => Give::MachineLevel(self.level()),
            5 => Give::BarGone(self.list()),
            4 => Give::Lifted(shown.place),
            0 => Give::Level(shown.place, self.level()),
            1 => Give::SetOn(shown, self.set()),
            2 => Give::HookOnlyBar((self.below(2) == 0).then(|| self.list())),
            _ => Give::Unbar {
                list: self.list(),
                rules: self.rules(),
            },
        }
    }

    fn note(&mut self, world: &[Shown]) -> Note {
        let place = world[self.below(world.len())].place.clone();
        match self.below(5) {
            0 | 1 => Note::Session {
                place,
                highest: (self.below(2) == 0).then(|| self.level()),
                sets: (self.below(2) == 0).then(|| self.some_sets()),
            },
            2 => Note::HookAsks,
            3 => Note::Bar {
                list: self.list(),
                rules: self.rules(),
            },
            _ => Note::Unreadable,
        }
    }
}

fn words(rule: &str) -> Rule {
    rule.split(' ').map(str::to_owned).collect()
}

fn place(profile: Option<&str>, session: &str) -> Place {
    Place {
        profile: profile.map(str::to_owned),
        session: session.to_owned(),
    }
}

/// Three sessions, one of them in two makings, one whose host has not said
/// yet when it was made; each with sets of its profile.
fn world(dice: &mut Dice) -> Vec<Shown> {
    let shown = |place, made, ours, by_profile| Shown {
        place,
        made,
        ours,
        by_profile,
    };
    let twice = dice.some_sets();
    vec![
        shown(place(None, "pane-1"), Some(1), true, BTreeSet::new()),
        shown(place(Some("host"), "work"), Some(1), false, twice.clone()),
        shown(place(Some("host"), "work"), Some(2), false, twice),
        shown(place(Some("other"), "work"), None, false, dice.some_sets()),
    ]
}

/// A session nobody chose anything for and that Mimir did not make: what it
/// has says whether the state was made anew after a loss.
fn stranger() -> Shown {
    Shown {
        place: place(None, "stranger"),
        made: Some(1),
        ours: false,
        by_profile: BTreeSet::new(),
    }
}

/// A state as a long life with both kinds of words leaves it.
fn lived(dice: &mut Dice, world: &[Shown]) -> Limits {
    let mut limits = match dice.below(4) {
        0 => Limits::after_a_loss(),
        _ => Limits::default(),
    };
    for _ in 0..dice.below(12) {
        if dice.below(2) == 0 {
            let _ = limits.take(&dice.take(world));
        } else {
            let _ = limits.give(&dice.give(world));
        }
    }
    limits
}

/// Everything that is in force.
#[derive(Debug, Clone, PartialEq)]
struct InForce {
    sessions: Vec<(Level, BTreeSet<String>)>,
    hook: Hook,
    bars: Vec<BTreeSet<Rule>>,
    levels: Levels,
    standing: Standing,
}

fn in_force(limits: Option<&Limits>, notes: &[Note], world: &[Shown]) -> InForce {
    let of = |shown| (level(limits, notes, shown), sets(limits, notes, shown));
    InForce {
        sessions: world.iter().map(of).collect(),
        hook: hook(limits, notes),
        bars: LISTS.iter().map(|list| bar(limits, notes, list)).collect(),
        levels: machine_levels(limits, notes),
        standing: standing(limits, notes),
    }
}

impl InForce {
    fn allows_no_more_than(&self, other: &Self) -> bool {
        let sessions = self.sessions.iter().zip(&other.sessions);
        let bars = self.bars.iter().zip(&other.bars);
        sessions
            .into_iter()
            .all(|(now, then)| now.0 <= then.0 && now.1.is_subset(&then.1))
            && (self.hook == Hook::Asks || self.hook == other.hook)
            && self.machine_allows_no_more_than(other)
            && bars.into_iter().all(|(now, then)| now.is_superset(then))
    }

    fn machine_allows_no_more_than(&self, other: &Self) -> bool {
        self.standing <= other.standing
            && Level::ALL
                .into_iter()
                .all(|level| !self.levels.allows(level) || other.levels.allows(level))
    }
}

/// The levels with this one off or on.
fn with(mut levels: Levels, level: Level, on: bool) -> Levels {
    match level {
        Level::Read => levels.read = on,
        Level::Navigate => levels.navigate = on,
        Level::Write => levels.write = on,
        Level::Run => levels.run = on,
    }
    levels
}

/// Also when the profile of the host switches on less later: what a word
/// that takes left on is still bounded by it as before.
#[test]
fn a_take_never_allows_more() {
    for round in 1..=ROUNDS {
        let mut dice = Dice(round);
        let world = world(&mut dice);
        let mut limits = lived(&mut dice, &world);
        let mut later = world.clone();
        for shown in &mut later {
            let fewer = dice.some_sets();
            shown.by_profile.retain(|set| fewer.contains(set));
        }
        let before = [&world, &later].map(|world| in_force(Some(&limits), &[], world));
        let take = dice.take(&world);
        limits.take(&take).expect("there is room");
        for (world, before) in [&world, &later].into_iter().zip(before) {
            let now = in_force(Some(&limits), &[], world);
            assert!(
                now.allows_no_more_than(&before),
                "round {round}: {take:?}\nbefore {before:?}\nnow {now:?}"
            );
        }
    }
}

/// The register beside the vault, taken into the one of the vault. Fails if
/// a session has more afterwards than either of the two allows it, or if it
/// has less than both do without a reason.
#[test]
fn what_another_state_restricts_is_restricted_as_well() {
    for round in 1..=ROUNDS {
        let mut dice = Dice(round);
        let world = world(&mut dice);
        let (mut limits, other) = (lived(&mut dice, &world), lived(&mut dice, &world));
        let mut shown = world.clone();
        shown.push(stranger());
        let was = in_force(Some(&limits), &[], &shown);
        let theirs = in_force(Some(&other), &[], &shown);
        limits.take(&Take::AsWell(Box::new(other.clone()))).unwrap();
        let now = in_force(Some(&limits), &[], &shown);
        assert!(now.allows_no_more_than(&was), "round {round}");
        assert!(now.hook == was.hook || now.hook == Hook::Asks);
        assert!(now.machine_allows_no_more_than(&theirs), "round {round}");
        for item in MachineItem::ALL {
            let off = |state: &InForce| match item {
                MachineItem::Level(level) => !state.levels.allows(level),
                MachineItem::Standing => state.standing == Standing::Held,
            };
            assert_eq!(off(&now), off(&was) || off(&theirs), "round {round}");
        }
        // What the user put into a list there; Mimir's own hold in one that is
        // not known, and are no word of theirs.
        let own: BTreeSet<Rule> = mimir_judge::bar::destructive().into_iter().collect();
        for (now, theirs) in now.bars.iter().zip(&theirs.bars) {
            let said: BTreeSet<Rule> = theirs.difference(&own).cloned().collect();
            assert!(now.is_superset(&said), "round {round}");
        }
        let each = shown.iter().zip(&now.sessions);
        for ((shown, now), (was, theirs)) in each.zip(was.sessions.iter().zip(&theirs.sessions)) {
            assert!(now.0 <= theirs.0, "round {round}: {shown:?}");
            // One Mimir made itself is no older one, but nobody says that
            // here.
            if !shown.ours {
                assert_eq!(now.0, was.0.min(theirs.0), "round {round}: {shown:?}");
            }
            // What the profile switches on and only one of the two bounds.
            let either: BTreeSet<String> = was.1.union(&theirs.1).cloned().collect();
            assert!(now.1.is_subset(&either), "round {round}: {shown:?}");
            let bounded = now.1.is_subset(&theirs.1);
            assert!(
                bounded || !shown.by_profile.is_superset(&now.1),
                "round {round}"
            );
        }
    }
}

#[test]
fn what_is_taken_is_gone() {
    for round in 1..=ROUNDS {
        let mut dice = Dice(round);
        let world = world(&mut dice);
        let mut limits = lived(&mut dice, &world);
        let take = dice.take(&world);
        limits.take(&take).expect("there is room");
        let limits = Some(&limits);
        match &take {
            Take::AtMost(shown, highest) => assert!(level(limits, &[], shown) <= *highest),
            Take::SetOff(shown, set) => assert!(!sets(limits, &[], shown).contains(set)),
            Take::AllSetsOff(place) => {
                let of = world.iter().filter(|shown| shown.place == *place);
                assert!(of
                    .into_iter()
                    .all(|shown| sets(limits, &[], shown).is_empty()));
            }
            Take::LetGo(place) => {
                for shown in world.iter().filter(|shown| shown.place == *place) {
                    let on = sets(limits, &[], shown);
                    assert!(on.is_subset(&shown.by_profile), "round {round}: {on:?}");
                }
            }
            Take::NoOthers(named, these) => {
                let of = world.iter().filter(|shown| shown.place == named.place);
                assert!(of
                    .into_iter()
                    .all(|shown| sets(limits, &[], shown).is_subset(these)));
            }
            Take::HookAsks => assert_eq!(hook(limits, &[]), Hook::Asks),
            Take::MachineLevelOff(level) => {
                assert!(!machine_levels(limits, &[]).allows(*level), "round {round}");
            }
            Take::StandingHeld => assert_eq!(standing(limits, &[]), Standing::Held),
            Take::AsWell(_) => unreachable!("it has a test of its own"),
            Take::Bar { list, rules, .. } => assert!(bar(limits, &[], list).is_superset(rules)),
        }
    }
}

#[test]
fn takes_commute() {
    for round in 1..=ROUNDS {
        let mut dice = Dice(round);
        let world = world(&mut dice);
        let limits = lived(&mut dice, &world);
        let (one, two) = (dice.take(&world), dice.take(&world));
        let after = |first: &Take, second: &Take| {
            let mut limits = limits.clone();
            limits.take(first).expect("there is room");
            limits.take(second).expect("there is room");
            limits
        };
        assert_eq!(
            in_force(Some(&after(&one, &two)), &[], &world),
            in_force(Some(&after(&two, &one)), &[], &world),
            "round {round}: {one:?} and {two:?}"
        );
    }
}

#[test]
fn a_give_changes_only_what_it_names() {
    for round in 1..=ROUNDS {
        let mut dice = Dice(round);
        let world = world(&mut dice);
        let mut limits = lived(&mut dice, &world);
        let rebuilt = level(Some(&limits), &[], &stranger()) == Level::Read;
        let before = in_force(Some(&limits), &[], &world);
        let give = dice.give(&world);
        let given = limits.give(&give);
        let now = in_force(Some(&limits), &[], &world);
        let mut expected = before.clone();
        match &give {
            Give::Level(place, highest) => {
                for (shown, at) in world.iter().zip(&mut expected.sessions) {
                    if shown.place == *place {
                        at.0 = *highest;
                    }
                }
            }
            Give::Lifted(place) => {
                for (shown, at) in world.iter().zip(&mut expected.sessions) {
                    if shown.place == *place {
                        *at = (Level::Run, shown.by_profile.clone());
                        // After a loss a session that may be older has no
                        // set of its profile's until the user chooses it.
                        if rebuilt && !shown.ours {
                            at.1.clear();
                        }
                    }
                }
            }
            Give::SetOn(named, set) => {
                if named.made.is_none() {
                    assert_eq!(given, Err(Refused::NotMadeYet));
                    assert_eq!(now, before);
                    continue;
                }
                for ((shown, at), is) in world.iter().zip(&mut expected.sessions).zip(&now.sessions)
                {
                    if shown == named {
                        at.1.insert(set.clone());
                    } else if shown.place == named.place {
                        // Another making of that session: never more than
                        // its profile switches on.
                        assert!(is.1.is_subset(&shown.by_profile), "round {round}");
                        at.1.clone_from(&is.1);
                    }
                }
            }
            Give::Began(_) | Give::Gone(_) => {
                unreachable!("no word of the user's: it has its own test")
            }
            Give::HookOnlyBar(list) => expected.hook = Hook::OnlyBar(list.clone()),
            Give::MachineLevel(level) => expected.levels = with(expected.levels, *level, true),
            Give::StandingCounts => expected.standing = Standing::Counts,
            Give::Unbar { list, rules } => {
                let at = LISTS.iter().position(|known| known == list).unwrap();
                let left: BTreeSet<Rule> = before.bars[at].difference(rules).cloned().collect();
                assert!(now.bars[at].is_superset(&left), "round {round}");
                expected.bars[at].clone_from(&now.bars[at]);
            }
            Give::BarGone(list) => {
                let at = LISTS.iter().position(|known| known == list).unwrap();
                expected.bars[at] = mimir_judge::bar::destructive().into_iter().collect();
            }
        }
        assert_eq!(given, Ok(()));
        assert_eq!(now, expected, "round {round}: {give:?}");
    }
}

/// The count says whether something was taken since a window looked, also where
/// it was given back. Fails if a word, or a state that is taken in, leaves the
/// count where it was although it took something, or lets one go back.
#[test]
fn the_count_of_an_item_never_goes_back_and_moves_with_every_taking() {
    let taken = |limits: &Limits, item| match item {
        MachineItem::Level(level) => !machine_levels(Some(limits), &[]).allows(level),
        MachineItem::Standing => standing(Some(limits), &[]) == Standing::Held,
    };
    for round in 1..=ROUNDS {
        let mut dice = Dice(round);
        let world = world(&mut dice);
        let mut limits = lived(&mut dice, &world);
        for _ in 0..6 {
            let before = limits.clone();
            match dice.below(3) {
                0 => limits.take(&dice.take(&world)).unwrap(),
                1 => {
                    let _ = limits.give(&dice.give(&world));
                }
                _ => {
                    let other = lived(&mut dice, &world);
                    limits.take(&Take::AsWell(Box::new(other))).unwrap();
                }
            }
            for item in MachineItem::ALL {
                let (was, is) = (machine_taken(&before, item), machine_taken(&limits, item));
                assert!(is >= was, "round {round}: {item:?}");
                if taken(&limits, item) && !taken(&before, item) {
                    assert!(is > was, "round {round}: {item:?} was taken");
                }
            }
        }
    }
}

/// Fails if the word changes anything without a loss, another session, or one
/// of which anything is kept.
#[test]
fn a_session_mimir_began_is_free_only_after_a_loss_and_where_nothing_is_kept() {
    let mut freed = 0;
    for round in 1..=ROUNDS {
        let mut dice = Dice(round);
        let world = world(&mut dice);
        let mut limits = lived(&mut dice, &world);
        let rebuilt = level(Some(&limits), &[], &stranger()) == Level::Read;
        let before = in_force(Some(&limits), &[], &world);
        let place = world[dice.below(world.len())].place.clone();
        let as_it_was = limits.clone();
        assert_eq!(limits.give(&Give::Began(place.clone())), Ok(()));
        assert!(rebuilt || limits == as_it_was, "round {round}: no loss");
        let now = in_force(Some(&limits), &[], &world);
        assert_eq!((&now.hook, &now.bars), (&before.hook, &before.bars));
        for ((shown, was), is) in world.iter().zip(&before.sessions).zip(&now.sessions) {
            if was == is {
                continue;
            }
            assert!(rebuilt && shown.place == place, "round {round}");
            assert_eq!((was.0, was.1.len()), (Level::Read, 0), "round {round}");
            assert_eq!(*is, (Level::Run, shown.by_profile.clone()));
            freed += 1;
        }
    }
    assert!(freed > 0, "no session was ever freed");
    // The user's own word for exactly what holds after a loss is a word.
    let known = &world(&mut Dice(1))[1];
    let mut limits = Limits::after_a_loss();
    limits
        .take(&Take::AtMost(known.clone(), Level::Read))
        .unwrap();
    limits.give(&Give::Began(known.place.clone())).unwrap();
    assert_eq!(level(Some(&limits), &[], known), Level::Read);
}

/// Review of `0ff8ebee`, M4. Fails if the sessions Mimir made and that came
/// and went keep the next one from being known: it started at level 1.
#[test]
fn after_a_loss_there_is_always_room_for_a_session_mimir_makes() {
    let mut limits = Limits::after_a_loss();
    let session = |number: usize| place(None, &format!("pane-{number}"));
    let restricted = Shown {
        place: place(None, "restricted"),
        ..stranger()
    };
    let raised = Give::Level(restricted.place.clone(), Level::Navigate);
    limits.give(&raised).unwrap();
    for number in 0..3 * MAX_SESSIONS {
        limits.give(&Give::Began(session(number))).unwrap();
        let shown = Shown {
            place: session(number),
            ..stranger()
        };
        assert_eq!(level(Some(&limits), &[], &shown), Level::Run, "{number}");
    }
    assert_eq!(level(Some(&limits), &[], &restricted), Level::Navigate);
    // One that is gone leaves nothing, and its name stands for nothing.
    limits.give(&Give::Gone(session(1))).unwrap();
    limits.give(&Give::Gone(restricted.place.clone())).unwrap();
    assert_eq!(level(Some(&limits), &[], &restricted), Level::Read);
}

#[test]
fn a_note_never_allows_more() {
    for round in 1..=ROUNDS {
        let mut dice = Dice(round);
        let world = world(&mut dice);
        let limits = lived(&mut dice, &world);
        // Also over a state that cannot be read.
        for limits in [Some(&limits), None] {
            let mut notes: Vec<Note> = Vec::new();
            for _ in 0..4 {
                let before = in_force(limits, &notes, &world);
                notes.push(dice.note(&world));
                let now = in_force(limits, &notes, &world);
                assert!(now.allows_no_more_than(&before), "round {round}: {notes:?}");
            }
        }
    }
}

/// A note that changes nothing allows no more either: so what it says is
/// asked for by itself. Fails if a reading leaves a kind of note out.
#[test]
fn what_a_note_says_is_in_force() {
    let mut hooks = 0;
    for round in 1..=ROUNDS {
        let mut dice = Dice(round);
        let world = world(&mut dice);
        let limits = lived(&mut dice, &world);
        let note = dice.note(&world);
        let now = in_force(Some(&limits), std::slice::from_ref(&note), &world);
        match &note {
            Note::Session {
                place,
                highest,
                sets,
            } => {
                for (shown, now) in world.iter().zip(&now.sessions) {
                    if shown.place == *place {
                        assert!(highest.is_none_or(|highest| now.0 <= highest));
                        assert!(sets.as_ref().is_none_or(|sets| now.1.is_subset(sets)));
                    }
                }
            }
            Note::HookAsks => {
                hooks += usize::from(hook(Some(&limits), &[]) != Hook::Asks);
                assert_eq!(now.hook, Hook::Asks, "round {round}");
            }
            Note::Bar { list, rules } => {
                let at = LISTS.iter().position(|known| known == list).unwrap();
                assert!(now.bars[at].is_superset(rules), "round {round}");
            }
            Note::Unreadable => assert!(now
                .sessions
                .iter()
                .all(|(level, sets)| *level == Level::Read && sets.is_empty())),
        }
    }
    assert!(hooks > 0, "no note met a hook that only bars");
}

#[test]
fn a_state_that_cannot_be_read_is_the_strictest() {
    for round in 1..=ROUNDS {
        let mut dice = Dice(round);
        let world = world(&mut dice);
        let lost = in_force(None, &[], &world);
        assert!(lost
            .sessions
            .iter()
            .all(|(level, sets)| *level == Level::Read && sets.is_empty()));
        assert_eq!(lost.hook, Hook::Asks);
        assert!(lost.bars.iter().all(|rules| !rules.is_empty()));
        let read_alone = Levels {
            read: true,
            navigate: false,
            write: false,
            run: false,
        };
        assert_eq!(lost.levels, read_alone);
        assert_eq!(lost.standing, Standing::Held);
        let after = Limits::after_a_loss();
        assert_eq!(machine_levels(Some(&after), &[]), read_alone);
        assert_eq!(standing(Some(&after), &[]), Standing::Held);
        // Made anew: a session that may be older is as strict, and one the
        // core made itself has what a new one has.
        let anew = Limits::after_a_loss();
        for shown in &world {
            let (highest, on) = (
                level(Some(&anew), &[], shown),
                sets(Some(&anew), &[], shown),
            );
            if shown.ours {
                assert_eq!((highest, &on), (Level::Run, &shown.by_profile));
            } else {
                assert_eq!((highest, on.len()), (Level::Read, 0));
            }
        }
    }
}

/// tmux made another session under the name: what the user took from it
/// holds, what they gave the earlier one does not.
#[test]
fn another_making_of_the_session_keeps_the_limit_and_loses_the_grant() {
    let on = |sets: &[&str]| -> BTreeSet<String> { sets.iter().map(|s| (*s).to_owned()).collect() };
    let shown = |made| Shown {
        place: place(Some("host"), "work"),
        made,
        ours: false,
        by_profile: on(&["a", "b"]),
    };
    let mut limits = Limits::default();
    limits
        .take(&Take::SetOff(shown(Some(1)), "a".to_owned()))
        .unwrap();
    limits
        .give(&Give::SetOn(shown(Some(1)), "c".to_owned()))
        .unwrap();
    limits
        .take(&Take::AtMost(shown(Some(1)), Level::Write))
        .unwrap();

    assert_eq!(sets(Some(&limits), &[], &shown(Some(1))), on(&["b", "c"]));
    for made in [Some(2), None] {
        assert_eq!(sets(Some(&limits), &[], &shown(made)), on(&["b"]));
        assert_eq!(level(Some(&limits), &[], &shown(made)), Level::Write);
    }
}

/// Fails if room is made by dropping a restriction, or if a word that is
/// refused leaves something behind.
#[test]
fn a_full_state_refuses_a_new_session_and_keeps_every_one_it_has() {
    let shown = |number: usize| Shown {
        place: place(None, &format!("pane-{number}")),
        made: Some(1),
        ours: true,
        by_profile: BTreeSet::new(),
    };
    let mut limits = Limits::default();
    for number in 0..MAX_SESSIONS {
        limits
            .take(&Take::AtMost(shown(number), Level::Read))
            .unwrap();
    }
    let full = limits.clone();
    let one_more = Take::AtMost(shown(MAX_SESSIONS), Level::Read);
    assert_eq!(limits.take(&one_more), Err(Refused::NoRoom));
    assert_eq!(limits, full);
    // One it has can still be changed.
    limits
        .give(&Give::Level(shown(0).place, Level::Run))
        .unwrap();
    limits
        .take(&Take::AtMost(shown(0), Level::Navigate))
        .unwrap();
    assert_eq!(level(Some(&limits), &[], &shown(0)), Level::Navigate);

    let bars = |rules: usize| Take::Bar {
        list: "one".to_owned(),
        name: "mine".to_owned(),
        rules: (0..rules).map(|n| words(&format!("program-{n}"))).collect(),
    };
    limits.take(&bars(1)).unwrap();
    let before = limits.clone();
    assert_eq!(limits.take(&bars(1_000)), Err(Refused::NoRoom));
    assert_eq!(limits, before);
    assert_eq!(bar_name(&limits, "one"), Some("mine"));
}

/// A session whose limits were all lifted takes no place any more, so that
/// raising levels never uses up the room. Fails without `Limits::tidy`.
#[test]
fn what_is_lifted_takes_no_place() {
    let mut limits = Limits::default();
    let at = |number: usize| place(None, &format!("pane-{number}"));
    for number in 0..MAX_SESSIONS * 2 {
        let shown = Shown {
            place: at(number),
            ..stranger()
        };
        limits.take(&Take::AtMost(shown, Level::Read)).unwrap();
        let give = match number % 2 {
            0 => Give::Level(at(number), Level::Run),
            _ => Give::Lifted(at(number)),
        };
        limits.give(&give).unwrap();
    }
    assert_eq!(limits, Limits::default());
}
