//! What the user restricted, kept in the vault (`mimir_core::limits::
//! register`; `docs/SPEC.md`, "Eine Einschränkung endet nur durch deinen
//! Klick"): it reads back as the model says it, no older copy drops a word of
//! another window, a write that is refused changes nothing, and what is gone,
//! put back or damaged is never "no restriction".

use std::collections::BTreeSet;
use std::sync::Arc;

use mimir_core::limits::register::{Kept, NotKept, Register, Word, BARS_NAME, LIMITS_NAME};
use mimir_core::limits::{
    bar, bar_name, hook, level, sets, Give, Hook, Limits, Place, Refused, Shown, Take, MAX_SESSIONS,
};
use mimir_core::seal::MemorySeals;
use mimir_proto::control::Level;
use serde_json::{json, Value};

fn at(session: &str) -> Place {
    Place {
        profile: Some("0123456789abcdef0123456789abcdef".to_owned()),
        session: session.to_owned(),
    }
}

fn shown(session: &str) -> Shown {
    Shown {
        place: at(session),
        made: Some(1_700_000_000),
        ours: true,
        by_profile: BTreeSet::from(["a".to_owned(), "b".to_owned()]),
    }
}

fn rules(words: &[&str]) -> BTreeSet<Vec<String>> {
    words.iter().map(|word| vec![(*word).to_owned()]).collect()
}

fn barred(list: &str, word: &str) -> Take {
    Take::Bar {
        list: list.to_owned(),
        name: "Mine".to_owned(),
        rules: rules(&[word]),
    }
}

/// A vault with a register in it that restricts nothing yet.
fn made() -> (Arc<MemorySeals>, Register) {
    let place = MemorySeals::open();
    let register = Register::new(place.clone());
    assert_eq!(register.read(false), Kept::Never);
    register.make(&Limits::default(), false).expect("made");
    (place, register)
}

/// After a whole restart: nothing of the run before is in memory.
fn after_a_restart(place: &Arc<MemorySeals>) -> Limits {
    match Register::new(place.clone()).read(true) {
        Kept::Is(limits) => limits,
        other => panic!("it reads: {other:?}"),
    }
}

/// Every reading of a register that does not read.
fn is_the_strictest(kept: &Kept) {
    assert_eq!(*kept, Kept::Unreadable);
    let limits = kept.limits();
    let limits = limits.as_ref();
    assert_eq!(level(limits, &[], &shown("s")), Level::Read);
    assert_eq!(sets(limits, &[], &shown("s")), BTreeSet::new());
    assert_eq!(hook(limits, &[]), Hook::Asks);
    assert!(!bar(limits, &[], "mine").is_empty());
}

/// Every word there is, one after the other, each read back by a new start
/// as the model alone has it. Fails for a field that is not written or not
/// read, and for a word that goes to the wrong one of the two secrets.
#[test]
fn every_word_reads_back_after_a_restart_as_the_model_says_it() {
    enum Word {
        Take(Take),
        Give(Give),
    }
    let (place, _) = made();
    let mut model = Limits::default();
    let here = Shown {
        place: Place {
            profile: None,
            session: "pane-1".to_owned(),
        },
        ..shown("pane-1")
    };
    for word in [
        Word::Take(Take::AtMost(shown("s"), Level::Navigate)),
        Word::Take(Take::AtMost(here.clone(), Level::Write)),
        Word::Give(Give::Level(at("s"), Level::Run)),
        Word::Take(Take::SetOff(shown("s"), "a".to_owned())),
        Word::Give(Give::SetOn(here.clone(), "c".to_owned())),
        Word::Take(Take::LetGo(here.place.clone())),
        Word::Take(Take::AllSetsOff(at("t"))),
        Word::Give(Give::HookOnlyBar(None)),
        Word::Give(Give::HookOnlyBar(Some("mine".to_owned()))),
        Word::Take(barred("mine", "make-all")),
        Word::Give(Give::Unbar {
            list: "mine".to_owned(),
            rules: rules(&["make-all"]),
        }),
        Word::Take(barred("other", "make-all")),
        Word::Give(Give::BarGone("other".to_owned())),
        Word::Take(Take::HookAsks),
        Word::Take(Take::MachineLevelOff(Level::Run)),
        Word::Take(Take::StandingHeld),
        Word::Give(Give::MachineLevel(Level::Run)),
        Word::Give(Give::StandingCounts),
        Word::Take(Take::StandingHeld),
    ] {
        let register = Register::new(place.clone());
        match &word {
            Word::Take(take) => {
                model.take(take).unwrap();
                assert_eq!(register.take(take), Ok(()), "{take:?}");
            }
            Word::Give(give) => {
                model.give(give).unwrap();
                assert_eq!(register.give(give, register.moment()), Ok(()), "{give:?}");
            }
        }
        assert_eq!(after_a_restart(&place), model);
    }
    assert_eq!(bar_name(&model, "mine"), Some("Mine"));
}

/// A state that was lost and made anew says so after every restart.
#[test]
fn a_register_made_after_a_loss_stays_one() {
    let place = MemorySeals::open();
    let register = Register::new(place.clone());
    register.make(&Limits::after_a_loss(), false).unwrap();
    assert_eq!(after_a_restart(&place), Limits::after_a_loss());
    // It is made once: a second state never goes over the first.
    assert_eq!(
        register.make(&Limits::default(), false),
        Err(NotKept::Vault)
    );
    assert_eq!(after_a_restart(&place), Limits::after_a_loss());

    // Nor over its bar lists, which are written before it is known.
    register.take(&barred("mine", "make-all")).unwrap();
    let kept = place.get_raw(BARS_NAME);
    assert_eq!(
        register.make(&Limits::default(), false),
        Err(NotKept::Vault)
    );
    assert_eq!(place.get_raw(BARS_NAME), kept);
}

/// Bar lists that are there without a register are of a run that broke off,
/// or of a window that is making it at this moment and may have been told a
/// rule already. Whoever makes the register adds to them. Fails if
/// `make_part` writes over what it finds.
#[test]
fn making_the_register_never_drops_a_rule_that_is_there() {
    let place = MemorySeals::open();
    let gone = place.clone();
    place.after_put(BARS_NAME, move || gone.set_refuse_writes(true));
    let state = |list: &str, word: &str| {
        let mut state = Limits::default();
        state.take(&barred(list, word)).unwrap();
        state
    };
    let first = Register::new(place.clone());
    assert_eq!(
        first.make(&state("mine", "make-all"), false),
        Err(NotKept::Vault)
    );
    place.set_refuse_writes(false);
    let mut second = state("mine", "reboot-all");
    second.take(&barred("other", "one-more")).unwrap();
    Register::new(place.clone()).make(&second, false).unwrap();

    let kept = after_a_restart(&place);
    let kept = Some(&kept);
    let mine = bar(kept, &[], "mine");
    assert!(mine.is_superset(&rules(&["make-all", "reboot-all"])));
    assert!(bar(kept, &[], "other").contains(&vec!["one-more".to_owned()]));

    // More than there may be is refused, and what was there stays.
    let place = MemorySeals::open();
    let gone = place.clone();
    place.after_put(BARS_NAME, move || gone.set_refuse_writes(true));
    let word = |number: usize| format!("rule-{number}");
    let many = |from: usize| {
        let mut many = Limits::default();
        for number in from..from + mimir_judge::bar::MAX_BARS {
            many.take(&barred("mine", &word(number))).unwrap();
        }
        many
    };
    let _ = Register::new(place.clone()).make(&many(0), false);
    place.set_refuse_writes(false);
    let there = place.get_raw(BARS_NAME);
    assert_eq!(
        Register::new(place.clone()).make(&many(100), false),
        Err(NotKept::Refused(Refused::NoRoom))
    );
    assert_eq!(place.get_raw(BARS_NAME), there);
    assert_eq!(place.get_raw(LIMITS_NAME), None);
}

/// In a vault of format 3 one that is gone is never "nothing restricted",
/// and one that is older than this run knows it does not count in any
/// format. Fails if `Register::part` takes a missing value for one never
/// made, or does not look at the revision.
#[test]
fn a_register_taken_away_or_put_back_reads_as_the_strictest() {
    for name in [LIMITS_NAME, BARS_NAME] {
        let (place, register) = made();
        register
            .take(&Take::AtMost(shown("s"), Level::Read))
            .unwrap();
        register.take(&barred("mine", "make-all")).unwrap();
        let before = place.get_raw(name).expect("kept");
        register
            .take(&Take::AllSetsOff(at("s")))
            .and(register.take(&barred("mine", "reboot-all")))
            .unwrap();

        // Put back by whoever has an older copy.
        place.put_raw(name, &before);
        is_the_strictest(&register.read(true));
        // And no word is written onto the older one.
        let take = match name {
            LIMITS_NAME => Take::HookAsks,
            _ => barred("mine", "one-more"),
        };
        assert_eq!(register.take(&take), Err(NotKept::Vault));
        assert_eq!(place.get_raw(name), Some(before));

        // Taken away: for this run and for the next one.
        place.take_away(name);
        is_the_strictest(&register.read(false));
        is_the_strictest(&Register::new(place.clone()).read(false));
        assert_eq!(register.take(&take), Err(NotKept::Vault));
        assert_eq!(
            register.make(&Limits::default(), false),
            Err(NotKept::Vault)
        );
        assert_eq!(place.get_raw(name), None, "nothing is made anew over it");
    }
}

/// A vault of format 2 does not know what it once had: a mark beside the
/// register does. Fails if `read` does not ask for it.
#[test]
fn in_format_2_the_marker_tells_a_missing_one() {
    let (place, _) = made();
    place.set_rollback_checked(false);
    place.take_away(LIMITS_NAME);
    place.take_away(BARS_NAME);
    let next = Register::new(place.clone());
    assert_eq!(next.read(false), Kept::Never, "nobody could tell");
    is_the_strictest(&next.read(true));
}

/// Two windows, each with its own copy in memory: every word goes onto what
/// is kept at that moment. Fails if `change` applies a word to what this run
/// read before.
#[test]
fn a_second_window_with_an_old_copy_drops_nothing() {
    let (place, one) = made();
    let two = Register::new(place.clone());
    assert!(matches!(two.read(true), Kept::Is(_)));
    one.take(&Take::AtMost(shown("s"), Level::Read)).unwrap();
    two.take(&Take::AtMost(shown("t"), Level::Write)).unwrap();
    one.take(&barred("mine", "make-all")).unwrap();
    two.take(&barred("mine", "reboot-all")).unwrap();
    // The word of the second right in the gap behind a write of the first.
    let late = Register::new(place.clone());
    place.after_put(LIMITS_NAME, move || {
        late.take(&Take::AllSetsOff(at("s"))).unwrap();
    });
    // The first window looks again before the user clicks there.
    let _ = one.read(true);
    one.give(&Give::Level(at("t"), Level::Run), one.moment())
        .unwrap();

    let kept = after_a_restart(&place);
    let kept = Some(&kept);
    assert_eq!(level(kept, &[], &shown("s")), Level::Read);
    assert_eq!(level(kept, &[], &shown("t")), Level::Run);
    assert_eq!(sets(kept, &[], &shown("s")), BTreeSet::new());
    let bars = bar(kept, &[], "mine");
    assert!(
        bars.is_superset(&rules(&["make-all", "reboot-all"])),
        "{bars:?}"
    );
    // The first sees the later word as well.
    assert_eq!(one.read(true).limits().as_ref(), kept);
}

/// Finding M1 of the review of 26 December 2026: the user says yes in one
/// window, the yes waits, and they say no in another one. The later no stands,
/// whichever of the two reaches the vault first, for every kind of word that
/// lifts; and once the window has seen it, a new yes lifts.
///
/// Fails if `Register::change` does not ask for the moment of the click, or
/// `see` does not count what another window restricted.
#[test]
fn an_older_yes_lifts_nothing_another_window_restricted_since() {
    let set_off = Take::SetOff(shown("s"), "a".to_owned());
    let set_on = Give::SetOn(shown("s"), "a".to_owned());
    let less = Give::Unbar {
        list: "mine".to_owned(),
        rules: rules(&["make-all"]),
    };
    let words = [
        (
            Take::AtMost(shown("s"), Level::Read),
            Give::Level(at("s"), Level::Run),
        ),
        (set_off, set_on),
        (Take::HookAsks, Give::HookOnlyBar(None)),
        (barred("mine", "make-all"), less),
    ];
    for (no, yes) in words {
        let (place, one) = made();
        let two = Register::new(place.clone());
        // Something to take away in each case.
        one.give(&Give::HookOnlyBar(None), one.moment()).unwrap();
        let _ = two.read(true);
        let clicked = two.moment();
        one.take(&no).unwrap();
        let kept = after_a_restart(&place);
        assert_eq!(two.give(&yes, clicked), Err(NotKept::Overtaken), "{yes:?}");
        assert_eq!(after_a_restart(&place), kept, "{yes:?}");
        // Also once this window has read it: the click was before that.
        let _ = two.read(true);
        assert_eq!(two.give(&yes, clicked), Err(NotKept::Overtaken), "{yes:?}");
        assert_eq!(after_a_restart(&place), kept, "{yes:?}");
        // The same yes, said over what the window shows now.
        two.give(&yes, two.moment()).unwrap();
        assert_ne!(after_a_restart(&place), kept, "{yes:?}");
    }
}

/// What does not restrict anything does not stand in the way of a yes that
/// waits: a yes of another window, a word said twice, a pane that goes (a
/// client can do that). Fails if every write counts as a "no".
#[test]
fn only_what_restricts_overtakes_a_yes() {
    let (place, one) = made();
    let two = Register::new(place.clone());
    one.take(&Take::AtMost(shown("s"), Level::Read)).unwrap();
    one.give(&Give::SetOn(shown("s"), "c".to_owned()), one.moment())
        .unwrap();
    let _ = two.read(true);
    let clicked = two.moment();
    one.take(&Take::AtMost(shown("s"), Level::Read)).unwrap();
    one.take(&Take::LetGo(at("s"))).unwrap();
    one.give(&Give::Level(at("t"), Level::Write), one.moment())
        .unwrap();
    two.give(&Give::Level(at("s"), Level::Run), clicked)
        .unwrap();
}

/// Several words are one write, and one of them that is refused leaves the
/// others in force. Fails if a refused word ends the rest of its batch.
#[test]
fn words_said_together_are_one_write_and_each_stands_for_itself() {
    let (place, register) = made();
    let unmade = Shown {
        made: None,
        ..shown("t")
    };
    let writes = place.writes();
    let said = register.say(
        &[
            Word::Give(Give::SetOn(unmade, "a".to_owned())),
            Word::Take(Take::AtMost(shown("s"), Level::Read)),
            Word::Take(Take::AllSetsOff(at("s"))),
        ],
        register.moment(),
    );
    assert_eq!(said, Err(NotKept::Refused(Refused::NotMadeYet)));
    assert_eq!(place.writes(), writes + 1);
    let kept = after_a_restart(&place);
    assert_eq!(level(Some(&kept), &[], &shown("s")), Level::Read);
    assert!(sets(Some(&kept), &[], &shown("s")).is_empty());
}

/// Finding L3 of that review: a register that is known to have been made is
/// not made anew over its loss, in no format of the vault; and bar lists that
/// were put back are not taken for those that are there.
#[test]
fn a_lost_register_is_not_made_anew_by_make() {
    let (place, register) = made();
    place.set_rollback_checked(false);
    register.take(&barred("mine", "make-all")).unwrap();
    place.take_away(LIMITS_NAME);
    place.take_away(BARS_NAME);
    let next = Register::new(place.clone());
    assert_eq!(next.make(&Limits::default(), true), Err(NotKept::Vault));
    is_the_strictest(&next.read(true));
    // The user says so: it is made from what is known.
    let mut known = Limits::default();
    known.take(&Take::AtMost(shown("s"), Level::Read)).unwrap();
    assert!(next.make_anew(&known));
    assert_eq!(after_a_restart(&place), known);
}

/// Nothing changes, in the vault and in what is read, where a word cannot be
/// kept; and the same word holds once it can.
#[test]
fn a_refused_write_changes_nothing() {
    let (place, register) = made();
    let take = Take::AtMost(shown("s"), Level::Read);
    let before = (place.get_raw(LIMITS_NAME), place.writes());
    let unchanged = |place: &MemorySeals| {
        assert_eq!((place.get_raw(LIMITS_NAME), place.writes()), before);
    };
    place.set_refuse_writes(true);
    assert_eq!(register.take(&take), Err(NotKept::Vault));
    unchanged(&place);
    assert_eq!(register.read(true), Kept::Is(Limits::default()));
    place.set_refuse_writes(false);

    place.lock();
    assert_eq!(register.take(&take), Err(NotKept::Vault));
    is_the_strictest(&register.read(true));
    place.unlock();
    unchanged(&place);

    // What the model refuses.
    let unmade = Shown {
        made: None,
        ..shown("s")
    };
    assert_eq!(
        register.give(&Give::SetOn(unmade, "a".to_owned()), register.moment()),
        Err(NotKept::Refused(Refused::NotMadeYet))
    );
    unchanged(&place);
    register.take(&take).unwrap();
    // Said once more: it holds, and nothing is written.
    let writes = place.writes();
    register.take(&take).unwrap();
    assert_eq!(place.writes(), writes);

    for number in 1..MAX_SESSIONS {
        register
            .take(&Take::AllSetsOff(at(&format!("s{number}"))))
            .unwrap();
    }
    let full = place.get_raw(LIMITS_NAME);
    assert_eq!(
        register.take(&Take::AllSetsOff(at("one-more"))),
        Err(NotKept::Refused(Refused::NoRoom))
    );
    assert_eq!(place.get_raw(LIMITS_NAME), full);
}

/// A state too large for a secret is refused, not cut. Fails if
/// `bytes_of` does not look at the size.
#[test]
fn what_does_not_fit_into_a_secret_is_refused_as_no_room() {
    let (place, register) = made();
    let long = "x".repeat(60 * 1024);
    register.take(&Take::AllSetsOff(at(&long))).unwrap();
    let kept = place.get_raw(LIMITS_NAME);
    let more = "y".repeat(6 * 1024);
    assert_eq!(
        register.take(&Take::AllSetsOff(at(&more))),
        Err(NotKept::Refused(Refused::NoRoom))
    );
    assert_eq!(place.get_raw(LIMITS_NAME), kept);
}

/// The two secrets are made one after the other. A run that broke off
/// between them left no register: strict, and the next one makes it. A word
/// alone makes none either. Fails if one of the two alone is read as a
/// register, or if the half stands in the way for good.
#[test]
fn half_a_register_is_none_and_is_made_whole() {
    let place = MemorySeals::open();
    let register = Register::new(place.clone());
    assert_eq!(register.take(&Take::HookAsks), Err(NotKept::Vault));
    assert_eq!(place.writes(), 0);

    let gone = place.clone();
    place.after_put(BARS_NAME, move || gone.set_refuse_writes(true));
    assert_eq!(
        register.make(&Limits::default(), false),
        Err(NotKept::Vault)
    );
    assert_eq!(place.writes(), 1);
    is_the_strictest(&Register::new(place.clone()).read(false));

    place.set_refuse_writes(false);
    let mut wanted = Limits::default();
    wanted.take(&barred("mine", "make-all")).unwrap();
    Register::new(place.clone()).make(&wanted, false).unwrap();
    assert_eq!(after_a_restart(&place), wanted);
}

/// What Mimir did not write, or not this one, does not read. Fails if a
/// field nobody knows, a second word about one session or list, a level that
/// is none or a later form is passed over.
#[test]
fn anything_else_under_the_two_names_does_not_read() {
    let session = json!({"session": "s", "highest": 1});
    let limits = |change: &dyn Fn(&mut Value)| {
        let mut value =
            json!({"v": 1, "revision": 9, "takes": 4, "rebuilt": false, "sessions": [session]});
        change(&mut value);
        value
    };
    let bars = json!({"v": 1, "revision": 9, "takes": 4, "lists": [
        {"id": "mine", "name": "Mine", "rules": [["dd"]]}
    ]});
    let (place, _) = made();
    let reads = |name: &str, value: &Value| {
        let place = {
            let copy = MemorySeals::open();
            for name in [LIMITS_NAME, BARS_NAME] {
                copy.put_raw(name, &place.get_raw(name).unwrap());
            }
            copy
        };
        place.put_raw(name, value.to_string().as_bytes());
        Register::new(place).read(true) != Kept::Unreadable
    };
    assert!(reads(LIMITS_NAME, &limits(&|_| {})));
    assert!(reads(BARS_NAME, &bars));
    let changes: [&dyn Fn(&mut Value); 7] = [
        &|value| value["v"] = json!(2),
        &|value| value["revision"] = json!(0),
        &|value| value["more"] = json!(true),
        &|value| value["sessions"][0]["highest"] = json!(0),
        &|value| value["sessions"][0]["highest"] = json!(5),
        &|value| value["sessions"][0]["until"] = json!(5),
        &|value| {
            let again = value["sessions"][0].clone();
            value["sessions"].as_array_mut().unwrap().push(again);
        },
    ];
    for change in changes {
        let value = limits(change);
        assert!(!reads(LIMITS_NAME, &value), "{value}");
    }
    let mut twice = bars.clone();
    let again = twice["lists"][0].clone();
    twice["lists"].as_array_mut().unwrap().push(again);
    assert!(!reads(BARS_NAME, &twice));
    assert!(!reads(BARS_NAME, &json!("no register")));
}
