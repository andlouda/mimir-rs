//! Runs that end without a word, and several on one data directory (`super`,
//! `super::super::starting`, `super::super::writing`; findings M2, M3, L1
//! and L2 of the review of 28 December 2026).

use std::cell::Cell;
use std::path::Path;
use std::time::Duration;

use mimir_proto::{IsolatedHow, RecordIncomplete};

use super::Turn;
use crate::isolated_panes::pane_records::{horizon_of, Ended, Horizon, AHEAD_MS, HORIZON_ID, KIND};
use crate::isolated_panes::{IsolatedPanes, Place, Unknown};
use crate::store::Store;

thread_local! {
    /// No file of a run can be made on this thread, as on a full disk.
    pub(super) static NO_RUN_FILE: Cell<bool> = const { Cell::new(false) };
}

fn opened(directory: &Path) -> IsolatedPanes {
    IsolatedPanes::of(Place::of_directory(Some(directory)))
}

/// The program is killed, or the power goes: what is on the disk stays as it
/// is, and the system lets go of what the run held.
fn killed(panes: IsolatedPanes) {
    panes.run.is_killed();
}

/// Notes that a pane is isolated.
fn isolated(panes: &IsolatedPanes, pane: u64, session: Option<&str>) -> Vec<String> {
    let session = session.map(str::to_owned);
    let ids = panes.note(pane, session, None, Some(IsolatedHow::User), 1_000);
    assert_eq!(ids.len(), 1, "one entry to write");
    ids
}

/// The start after `before`, which was the time since which the record was
/// whole: it says once that a run ended without a word, and begins anew.
fn begins_anew(place: &Path, before: u64) -> u64 {
    let next = opened(place);
    let why = next.why_begun_anew();
    assert_eq!(why, Some(RecordIncomplete::EndedWithoutAWord));
    next.said_begun_anew();
    let since = next.speaks_since().expect("whole from here on");
    assert!(since > before, "what was before is not known");
    drop(next);
    let later = opened(place);
    assert_eq!(later.why_begun_anew(), None, "said by one start alone");
    assert_eq!(later.speaks_since(), Some(since));
    since
}

/// Finding M2: Mimir is killed between an isolation in memory and its entry.
/// The record said that it is whole, and the isolation was nowhere. Fails if
/// a run does not leave a file of its own from its start (`ThisRun::is_open`
/// taken out of `starts`), or if a start does not look for one
/// (`Turn::others`).
#[test]
fn a_run_that_is_killed_before_an_isolation_is_written_leaves_a_record_that_begins_anew() {
    let place = tempfile::tempdir().unwrap();
    let panes = opened(place.path());
    let before = panes.speaks_since().expect("whole");
    isolated(&panes, 3, Some("pane-3"));
    killed(panes);
    begins_anew(place.path(), before);
}

/// The decision: also where everything was written, and where nothing was
/// isolated in that run. The next start cannot know either. Fails if the file
/// of a run is only made with its first isolation, or goes with the last
/// write.
#[test]
fn a_run_that_is_killed_is_not_known_whatever_it_had_written() {
    let place = tempfile::tempdir().unwrap();
    let panes = opened(place.path());
    let before = panes.speaks_since().expect("whole");
    killed(panes);
    let before = begins_anew(place.path(), before);

    let panes = opened(place.path());
    assert!(panes.write(&isolated(&panes, 3, Some("pane-3"))));
    killed(panes);
    begins_anew(place.path(), before);
    // What was written still counts.
    assert!(opened(place.path()).begins_isolated(None, "pane-3"));
}

/// Fails if a quit in order is taken for a crash (`ThisRun::ends_in_order` leaving the
/// file), or leaves something out (`IsolatedPanes::ends` without its write).
#[test]
fn a_run_that_ends_in_order_is_never_said_to_have_ended_without_a_word() {
    let place = tempfile::tempdir().unwrap();
    let panes = opened(place.path());
    let since = panes.speaks_since();
    isolated(&panes, 3, Some("pane-3"));
    assert_eq!(panes.gone(3, 2_000).len(), 1);
    // Another handle is still about, as the tasks of the core have them.
    let another = panes.clone();
    panes.ends();
    let next = opened(place.path());
    assert_eq!(next.why_begun_anew(), None);
    assert_eq!(next.speaks_since(), since);
    assert!(next.begins_isolated(None, "pane-3"));
    drop(another);
}

/// A core that goes without its end, but with everything on the disk, leaves
/// no loss; one that owes something does. Fails if `ThisRun` removes its file
/// without a look at `Known::owes_the_disk`.
#[test]
fn what_is_dropped_with_something_unwritten_counts_as_killed() {
    let place = tempfile::tempdir().unwrap();
    let panes = opened(place.path());
    let before = panes.speaks_since().expect("whole");
    assert!(panes.write(&isolated(&panes, 3, None)));
    drop(panes);
    let panes = opened(place.path());
    assert_eq!(panes.why_begun_anew(), None);
    isolated(&panes, 4, None);
    drop(panes);
    begins_anew(place.path(), before);
}

/// Finding M3: each run kept a count of its own, and the one that wrote last
/// put an older one there. Fails if `count_first` adds to anything but what
/// the disk says now, or if a start counts a run that lives as one that ended
/// without a word.
#[test]
fn two_runs_on_one_directory_share_one_count() {
    let place = tempfile::tempdir().unwrap();
    let one = opened(place.path());
    let since = one.speaks_since();
    let other = opened(place.path());
    assert_eq!(other.why_begun_anew(), None, "the first one lives");
    for (panes, pane) in [(&one, 1), (&other, 2), (&one, 3), (&one, 4), (&other, 5)] {
        assert!(panes.write(&isolated(panes, pane, None)), "{pane}");
    }
    for panes in [&one, &other] {
        assert_eq!(panes.records().expect("known").records.len(), 5);
    }
    // One changes an entry the other wrote: no new one by that.
    let session = Some("pane-6");
    assert!(other.write(&isolated(&other, 6, session)));
    assert!(other.write(&other.gone(6, 2_000)));
    one.refresh();
    let now = one.tick() + 1;
    let retired = one.retire(None, "pane-6", (now, now), &[]);
    assert_eq!(retired.len(), 1);
    assert!(one.write(&retired));
    assert_eq!(one.records().expect("known").records.len(), 6);
    one.ends();
    other.ends();

    let next = opened(place.path());
    assert_eq!(next.why_begun_anew(), None, "nobody changed anything");
    assert_eq!(next.speaks_since(), since);
    assert_eq!(next.records().expect("known").records.len(), 6);
}

/// The same finding: a run wrote the older time back after another had begun
/// the record anew. Fails if a run puts down what it read at its start, or
/// counts its entries a second time that were there when the record began
/// (`Known::sees`).
#[test]
fn a_record_another_run_began_anew_keeps_its_later_time() {
    let place = tempfile::tempdir().unwrap();
    let store = Store::open(place.path()).unwrap();
    let one = opened(place.path());
    let ids = isolated(&one, 1, None);
    assert!(one.write(&ids));
    assert!(one.write(&isolated(&one, 2, None)));
    // Somebody removes a file, and a second run starts.
    let file = place.path().join(KIND).join(format!("{}.json", ids[0]));
    std::fs::remove_file(file).unwrap();
    let other = opened(place.path());
    assert_eq!(other.why_begun_anew(), Some(RecordIncomplete::Changed));
    let since = other.speaks_since().expect("whole from here on");
    assert!(Some(since) > one.speaks_since());

    assert!(one.write(&isolated(&one, 3, None)));
    let horizon = horizon_of(&store).expect("there");
    assert_eq!((horizon.known_since_ms, horizon.entries), (since, 2));
    assert!(other.records().is_ok());
    one.ends();
    other.ends();
    let next = opened(place.path());
    assert_eq!(next.why_begun_anew(), None);
    assert_eq!(next.speaks_since(), Some(since));
}

/// Both took the word away that the record is whole: only the one that knows
/// the later beginning may give it back. Fails if `settle` does not ask
/// `Turn::is_still_of`.
#[test]
fn a_run_gives_back_no_older_word_than_the_last_one() {
    let place = tempfile::tempdir().unwrap();
    let store = Store::open(place.path()).unwrap();
    let one = opened(place.path());
    one.withdraw(&store);
    let other = opened(place.path());
    let since = other.speaks_since().expect("begun anew");
    assert!(Some(since) > one.speaks_since());
    other.withdraw(&store);

    assert!(one.write(&isolated(&one, 1, None)));
    assert_eq!(horizon_of(&store), None, "an older word came back");
    assert!(other.write(&[]));
    let back = horizon_of(&store).expect("there again");
    assert_eq!(back.known_since_ms, since);
}

/// Fails if a run counts, or gives the word that the record is whole, without
/// the turn of all runs; if the entry itself is not written then; or if
/// whoever asked is told that it was not (`write` answering by the word that
/// the record is whole: the user read of a failure that did not happen).
#[test]
fn without_the_turn_of_all_runs_the_record_does_not_say_that_it_is_whole() {
    let place = tempfile::tempdir().unwrap();
    let store = Store::open(place.path()).unwrap();
    let panes = opened(place.path());
    let before = horizon_of(&store).expect("whole");
    let ids = isolated(&panes, 3, None);

    let held = Turn::take(&store).expect("nobody has it");
    assert!(panes.write(&ids), "it is written, and that is what is told");
    assert_eq!(horizon_of(&store), None);
    let entry = store.get::<serde_json::Value>(KIND, &ids[0]).unwrap();
    assert!(entry.is_some(), "the isolation is on the disk");
    drop(held);

    assert!(panes.write(&[]));
    let again = horizon_of(&store).expect("whole again");
    assert_eq!(again.known_since_ms, before.known_since_ms);
    assert_eq!(again.entries, 1);
}

/// A start that does not get the turn has no file of its own, and one whose
/// file cannot be made neither. Killed before its first write, nothing would
/// say that it was there. Fails if `starts` leaves the word that the record
/// is whole in either case (`withdraw` taken out of it), or if a run makes its
/// file without the turn.
#[test]
fn a_run_without_a_file_of_its_own_leaves_no_record_that_says_it_is_whole() {
    for without_the_turn in [true, false] {
        let place = tempfile::tempdir().unwrap();
        let store = Store::open(place.path()).unwrap();
        drop(opened(place.path()));
        let before = horizon_of(&store).expect("whole");

        let held = without_the_turn.then(|| Turn::take(&store).expect("nobody has it"));
        NO_RUN_FILE.set(!without_the_turn);
        let panes = opened(place.path());
        assert!(!panes.run.is_open(None), "{without_the_turn}");
        assert_eq!(panes.speaks_since(), None);
        isolated(&panes, 3, Some("pane-3"));
        killed(panes);
        NO_RUN_FILE.set(false);
        drop(held);
        assert_eq!(horizon_of(&store), None, "{without_the_turn}");
        let next = opened(place.path());
        assert!(next.why_begun_anew().is_some());
        assert!(next.speaks_since() > Some(before.known_since_ms));
    }
}

/// The same start, not killed: with its first write in the turn it has its
/// file, and the record is whole again. Fails if what the start took away
/// does not come back.
#[test]
fn a_start_without_the_turn_makes_good_for_it_with_its_first_write() {
    let place = tempfile::tempdir().unwrap();
    let store = Store::open(place.path()).unwrap();
    drop(opened(place.path()));
    let before = horizon_of(&store).expect("whole");
    let held = Turn::take(&store).expect("nobody has it");
    let panes = opened(place.path());
    drop(held);
    assert!(panes.write(&isolated(&panes, 3, None)));
    assert!(panes.run.is_open(None));
    let again = horizon_of(&store).expect("whole again");
    assert_eq!(again.known_since_ms, before.known_since_ms);
    assert_eq!(again.entries, 1);
    panes.ends();
    drop(panes);
    assert_eq!(opened(place.path()).why_begun_anew(), None);
}

/// When the record began last does not read, or lies ahead of the clock.
/// Fails if that is taken for "it never began" (`pane_records::read` not
/// asking `began_of`): with a clock that was set back the record would begin
/// earlier than it did.
#[test]
fn a_time_of_the_last_beginning_that_does_not_count_begins_nothing_and_is_told() {
    let ahead = format!("{}\n", crate::record_clock::now_ms() + 2 * AHEAD_MS);
    for text in ["", "yesterday", &ahead] {
        let place = tempfile::tempdir().unwrap();
        let store = Store::open(place.path()).unwrap();
        drop(opened(place.path()));
        let began = place.path().join(KIND).join("began");
        std::fs::write(&began, text).unwrap();
        store.withdraw(KIND, HORIZON_ID).unwrap();

        let panes = opened(place.path());
        assert_eq!(horizon_of(&store), None, "{text:?}");
        assert_eq!(std::fs::read_to_string(&began).unwrap(), text);
        assert_eq!(panes.speaks_since(), None);
        assert_eq!(panes.unread_to_say(), Some(1), "{text:?}");
        assert!(panes.begins_isolated(None, "pane-3"), "nobody can say");
    }
}

/// Fails if `withdraw` removes an entry from ahead of the clock and its time
/// with it.
#[test]
fn what_is_taken_away_from_ahead_of_the_clock_leaves_its_time() {
    let place = tempfile::tempdir().unwrap();
    let store = Store::open(place.path()).unwrap();
    let time = crate::record_clock::now_ms() + 2 * AHEAD_MS;
    let ahead = Horizon {
        known_since_ms: time,
        accounted_ms: 0,
        entries: 0,
        lost_before_ms: None,
    };
    store.put(KIND, HORIZON_ID, &ahead).unwrap();
    let panes = opened(place.path());
    panes.withdraw(&store);
    assert!(store.get::<Horizon>(KIND, HORIZON_ID).unwrap().is_none());
    assert_eq!(super::began_of(&store).unwrap(), Some(time));
}

/// Fails if a note of a removal from ahead of the clock explains every later
/// one (`pane_records::read` taking the latest of all notes), or is passed
/// over without a word.
#[test]
fn a_note_of_a_removal_from_ahead_of_the_clock_explains_nothing_and_is_told() {
    let place = tempfile::tempdir().unwrap();
    let data = Store::open(place.path()).unwrap();
    drop(opened(place.path()));
    // The same store with a clock two days ahead leaves the note.
    let time = crate::record_clock::now_ms() + 2 * AHEAD_MS;
    let ahead = Store::open_with_clock(place.path(), move || time).unwrap();
    let id = Store::new_id().unwrap();
    let entry = serde_json::json!({"pane": 9, "since_ms": 5});
    data.put(KIND, &id, &entry).unwrap();
    assert!(ahead.delete(KIND, &id).unwrap());

    let panes = opened(place.path());
    assert_eq!(panes.unread_to_say(), Some(1), "told");
    let horizon = horizon_of(&data).expect("begun anew");
    assert!(
        horizon.accounted_ms < time,
        "it would explain every later one"
    );
}

/// A reading between the file of an entry and the word that it is written.
/// Fails if `Known::read` puts this run's own entry into the count although
/// nobody has counted it: the next start would say that somebody changed
/// something.
#[test]
fn a_reading_beside_a_write_does_not_count_the_entry() {
    let place = tempfile::tempdir().unwrap();
    let store = Store::open(place.path()).unwrap();
    let panes = opened(place.path());
    // The word that the record is whole is away: nothing is counted now.
    panes.withdraw(&store);
    let ids = isolated(&panes, 3, None);
    let entry = panes.known().written_out(&ids[0]).expect("noted");
    store.put(KIND, &ids[0], &entry).unwrap();
    panes.refresh();
    panes.known().was_written(&ids[0], true);
    assert!(panes.write(&[]));
    assert_eq!(horizon_of(&store).expect("back").entries, 1);
}

/// The word does not come back until the run ends in order: the next start
/// says that not everything was written, once, and neither that the run ended
/// without a word nor that somebody changed something. Fails if
/// `ThisRun::ends_in_order` leaves the file as it is, or removes it.
#[test]
fn a_run_that_ends_in_order_and_owes_something_says_just_that() {
    let place = tempfile::tempdir().unwrap();
    let store = Store::open(place.path()).unwrap();
    let panes = opened(place.path());
    let before = panes.speaks_since().expect("whole");
    let held = Turn::take(&store).expect("nobody has it");
    isolated(&panes, 3, Some("pane-3"));
    panes.ends();
    drop(panes);
    drop(held);

    let next = opened(place.path());
    let why = next.why_begun_anew();
    assert_eq!(why, Some(RecordIncomplete::NotAllWritten));
    assert!(next.speaks_since() > Some(before));
    assert!(next.begins_isolated(None, "pane-3"), "what is there counts");
    drop(next);
    assert_eq!(opened(place.path()).why_begun_anew(), None);
}

/// The start of a second run gave the entries of the first an end, although
/// its panes stood. Fails if `starts` ends them without a look at who lives,
/// or if those of a run that is dead get none any more.
#[test]
fn a_start_ends_no_isolation_that_stands_in_another_run() {
    let place = tempfile::tempdir().unwrap();
    let one = opened(place.path());
    assert!(one.write(&isolated(&one, 4, None)));
    let ended = |panes: &IsolatedPanes| {
        let entries = panes.entries();
        assert_eq!(entries.kept.len(), 1);
        entries.kept[0].entry.ended
    };
    assert_eq!(ended(&opened(place.path())), None, "its pane stands");
    killed(one);
    assert_eq!(ended(&opened(place.path())), Some(Ended::Gone));
}

/// Finding L1: one entry with a time far ahead held the clock of the entries
/// up for good, without a word. Fails if `pane_records::read` takes a time
/// from beyond `AHEAD_MS`, or passes such an entry over.
#[test]
fn a_time_far_ahead_of_the_clock_does_not_read_and_holds_nothing_up() {
    let place = tempfile::tempdir().unwrap();
    let store = Store::open(place.path()).unwrap();
    drop(opened(place.path()));
    let far = u64::MAX - 1;
    let planted = serde_json::json!({
        "pane": 8, "held_in": "pane-8", "since_ms": 5, "until_ms": far,
        "ended": "lifted", "lifted_ms": far, "how": "user",
    });
    let id = Store::new_id().unwrap();
    store.put(KIND, &id, &planted).unwrap();

    let panes = opened(place.path());
    assert_eq!(panes.unread_to_say(), Some(1), "said");
    assert!(panes.begins_isolated(None, "pane-8"), "not believed");
    let (first, second) = (panes.tick(), panes.tick());
    assert!(first < second);
    assert!(second < crate::record_clock::now_ms() + AHEAD_MS);
    // An isolation after it ends, also for the next run.
    assert!(panes.write(&isolated(&panes, 3, Some("pane-3"))));
    let lifted = panes.note(3, Some("pane-3".to_owned()), None, None, 2_000);
    assert!(panes.write(&lifted));
    drop(panes);
    assert!(!opened(place.path()).begins_isolated(None, "pane-3"));
}

/// The same for the entry that says since when. Fails if the record begins
/// anew over it: with a clock that was set back that time would go back.
#[test]
fn a_beginning_ahead_of_the_clock_is_not_known_and_not_begun_anew() {
    let place = tempfile::tempdir().unwrap();
    let store = Store::open(place.path()).unwrap();
    let ahead = Horizon {
        known_since_ms: crate::record_clock::now_ms() + 2 * AHEAD_MS,
        accounted_ms: 0,
        entries: 0,
        lost_before_ms: None,
    };
    store.put(KIND, HORIZON_ID, &ahead).unwrap();
    let panes = opened(place.path());
    assert_eq!(panes.speaks_since(), None);
    assert_eq!(panes.records(), Err(Unknown::Unread));
    assert_eq!(panes.unread_to_say(), Some(1));
    let there = store.get::<Horizon>(KIND, HORIZON_ID).unwrap().unwrap();
    assert_eq!(there.value, Some(ahead), "as it was");
}

/// Finding L2: fails if `records` does not hold the turn of the writers: it
/// would find the count of an entry that is not there yet, and say that the
/// record is not whole.
#[test]
fn nobody_reads_between_an_entry_and_its_place_in_the_count() {
    let place = tempfile::tempdir().unwrap();
    let panes = opened(place.path());
    let Place::Open(store) = &panes.place else {
        panic!("the place is open");
    };
    let ids = isolated(&panes, 3, None);
    let turn = panes.writing.lock().unwrap();
    assert!(panes.count_first(store, &ids));
    std::thread::scope(|scope| {
        let reading = scope.spawn(|| panes.records());
        std::thread::sleep(Duration::from_millis(300));
        assert!(!reading.is_finished(), "read in the middle of a write");
        let entry = panes.known().written_out(&ids[0]).expect("noted");
        store.put(KIND, &ids[0], &entry).unwrap();
        drop(turn);
        let told = reading.join().unwrap().expect("known");
        assert_eq!(told.records.len(), 1);
    });
}
