//! Two windows beside one vault, one of which says no while the other one has
//! the turn (B-2 of the review of `w-gv4b`).

use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use mimir_proto::control::Level;
use serde_json::json;

use super::*;
use crate::limits::{Give, Place, Shown};

type Step = Box<dyn FnOnce() + Send>;
type AtWrite = Arc<Mutex<Option<(usize, Step)>>>;

const PLANTED: &str = "cc11cc11cc11cc11cc11cc11cc11cc11";

fn start(store: Store) -> Beside {
    let beside = Beside::new();
    beside.use_store(&Arc::new(store));
    // Before the first click.
    beside.look_first();
    beside
}

fn open(directory: &Path) -> Beside {
    start(Store::open(directory).unwrap())
}

/// A window whose store does the step when it is about to write, after so many
/// writes.
fn open_with_steps(directory: &Path, at_write: &AtWrite) -> Beside {
    let waiting = at_write.clone();
    // A store asks for the time right before it writes.
    let store = Store::open_with_clock(directory, move || {
        let step = {
            let mut waiting = waiting.lock().unwrap();
            let now = waiting.as_mut().is_some_and(|(left, _)| {
                let now = *left == 0;
                *left = left.saturating_sub(1);
                now
            });
            now.then(|| waiting.take()).flatten()
        };
        if let Some((_, step)) = step {
            step();
        }
        1_000_000
    });
    start(store.unwrap())
}

/// Another program has the turn of all windows until this is dropped.
fn turn_is_taken(directory: &Path) -> File {
    let held = File::open(directory).unwrap();
    held.lock().unwrap();
    held
}

fn place(session: &str) -> Place {
    Place {
        profile: None,
        session: session.to_owned(),
    }
}

fn sets(names: &[&str]) -> BTreeSet<String> {
    names.iter().map(|name| (*name).to_owned()).collect()
}

fn shown(session: &str, by_profile: &[&str]) -> Shown {
    Shown {
        place: place(session),
        made: Some(1_700_000_000),
        ours: false,
        by_profile: sets(by_profile),
    }
}

fn at_most(session: &str, highest: Level) -> Word {
    Word::Take(Take::AtMost(shown(session, &[]), highest))
}

fn level(window: &Beside, session: &str) -> Option<Level> {
    let limits = window.now().limits()?;
    limits.level_at_most(&place(session))
}

/// The files of the register, whatever is in them.
fn files(directory: &Path) -> Vec<PathBuf> {
    let found = std::fs::read_dir(directory.join(BESIDE_KIND)).unwrap();
    found.map(|file| file.unwrap().path()).collect()
}

/// The first window has the turn and has read the register; right before each of
/// its two writes the other one says no. Fails if that word is written into the
/// register itself (`Beside::say` without `say_apart`), for the first one writes
/// over it; or if that one removes a file it never read (`Said::apart`).
#[test]
fn a_no_without_the_turn_is_not_written_over() {
    for writes in 0..2 {
        let directory = tempfile::tempdir().unwrap();
        let at_write = AtWrite::default();
        let one = open_with_steps(directory.path(), &at_write);
        let other = Arc::new(open(directory.path()));
        let late = other.clone();
        let no: Step = Box::new(move || {
            assert_eq!(late.say(&[at_most("two", Level::Read)], 0), Ok(()));
        });
        *at_write.lock().unwrap() = Some((writes, no));
        assert_eq!(one.say(&[at_most("one", Level::Write)], 0), Ok(()));
        assert!(at_write.lock().unwrap().is_none(), "the no came");

        let hold = |when: &str| {
            for window in [&one, &*other, &open(directory.path())] {
                let said = (level(window, "one"), level(window, "two"));
                let wanted = (Some(Level::Write), Some(Level::Read));
                assert_eq!(said, wanted, "at write {writes}, {when}");
            }
        };
        hold("at once");
        assert_eq!(files(directory.path()).len(), 2, "one of its own");
        // The next look with the turn takes it in, and nothing was lost.
        assert!(!one.take_found());
        assert_eq!(files(directory.path()).len(), 1, "taken in");
        hold("taken in");
    }
}

/// The other window says once more what holds already, and the first one lifts
/// it by a click from before. Fails if that word is not heard (`Beside::hear`),
/// if a yes clicked after it leaves the file, which would hold for good, or if
/// the window that said it goes on holding it (`Beside::apart_of`).
#[test]
fn a_yes_of_before_loses_and_a_later_one_takes_the_file_along() {
    let directory = tempfile::tempdir().unwrap();
    let (one, other) = (open(directory.path()), open(directory.path()));
    assert_eq!(one.say(&[at_most("a", Level::Write)], 0), Ok(()));
    let clicked = one.overtaken();
    let held = turn_is_taken(directory.path());
    assert_eq!(other.say(&[at_most("a", Level::Write)], 0), Ok(()));
    drop(held);

    let raise = [Word::Give(Give::Level(place("a"), Level::Run))];
    assert_eq!(one.say(&raise, clicked), Err(NotKept::Overtaken));
    assert_eq!(level(&one, "a"), Some(Level::Write));
    assert_eq!(one.say(&raise, one.overtaken()), Ok(()));
    for window in [&one, &other, &open(directory.path())] {
        assert_eq!(level(window, "a"), None);
    }
}

/// A set is switched off without the turn in a session with two of them. Fails
/// if the file says by itself what the word leaves of nothing
/// (`Limits::take_apart`): the other set of the choice was off with it.
#[test]
fn a_set_that_is_switched_off_apart_leaves_the_others_on() {
    let directory = tempfile::tempdir().unwrap();
    let (one, other) = (open(directory.path()), open(directory.path()));
    let both = ["off", "stays"];
    let chosen = Take::NoOthers(shown("a", &both), sets(&both));
    assert_eq!(one.say(&[Word::Take(chosen)], 0), Ok(()));
    let held = turn_is_taken(directory.path());
    let off = Take::SetOff(shown("a", &[]), "off".to_owned());
    assert_eq!(other.say(&[Word::Take(off)], 0), Ok(()));
    drop(held);
    for window in [&one, &other, &open(directory.path())] {
        let limits = window.now().limits().expect("something");
        let left = limits.sets_at_most(&place("a"));
        assert_eq!(left, Some(&sets(&["stays"])));
    }
}

/// Fails if a file that does not read, or that says a number nobody reaches,
/// passes for nothing, if the loss is said nowhere or more than once, or if the
/// file stays and is found again.
#[test]
fn a_file_that_does_not_read_is_the_strictest_and_said_once() {
    let far = json!({
        "v": 1, "revision": 1, "takes": 0, "rebuilt": false, "sessions": [],
        "machine": [{"level": 4, "taken": true, "takings": 1_u64 << 60}],
    });
    for nonsense in [true, false] {
        let directory = tempfile::tempdir().unwrap();
        let window = open(directory.path());
        assert_eq!(window.say(&[at_most("a", Level::Write)], 0), Ok(()));
        let store = Store::open(directory.path()).unwrap();
        store.put(BESIDE_KIND, PLANTED, &far).unwrap();
        let file = directory
            .path()
            .join(BESIDE_KIND)
            .join(format!("{PLANTED}.json"));
        if nonsense {
            std::fs::write(&file, b"{").unwrap();
        }
        assert_eq!(level(&window, "another"), Some(Level::Read));
        assert!(window.take_found(), "nonsense: {nonsense}");
        assert!(!window.take_found(), "nonsense: {nonsense}: once");
        assert!(!file.exists(), "nonsense: {nonsense}");
        let next = open(directory.path());
        assert!(!next.take_found(), "nonsense: {nonsense}");
        assert_eq!(level(&next, "another"), Some(Level::Read));
    }
}

/// Somebody takes the file away. Fails if the window that wrote it forgets the
/// word with it, although nobody took it in.
#[test]
fn a_word_whose_file_is_taken_away_holds_where_it_was_said() {
    let directory = tempfile::tempdir().unwrap();
    let window = open(directory.path());
    let held = turn_is_taken(directory.path());
    assert_eq!(window.say(&[at_most("a", Level::Read)], 0), Ok(()));
    drop(held);
    for file in files(directory.path()) {
        std::fs::remove_file(file).unwrap();
    }
    assert_eq!(level(&window, "a"), Some(Level::Read));
    assert!(window.repair());
    assert_eq!(level(&open(directory.path()), "a"), Some(Level::Read));
}
