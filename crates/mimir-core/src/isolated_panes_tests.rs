//! The entries of the panes that ran isolated and the marks of their
//! sessions (`crate::isolated_panes`; `docs/SPEC.md`, "Isolation: was über
//! ein Terminal hinaus gilt", finding I1 of the audit of the isolation and
//! IK-1 to IK-4 of the review).

use std::collections::BTreeMap;

use super::pane_records::{self, Interval, Made};
use super::*;

const PROFILE: &str = "0123456789abcdef0123456789abcdef";
const ON_HOST: &str = "mimir-01234567-0123456789ab";

fn opened(directory: &Path) -> IsolatedPanes {
    IsolatedPanes::of(Place::of_directory(Some(directory)))
}

/// Notes and writes, as the core does.
fn told(
    panes: &IsolatedPanes,
    pane: u64,
    held_in: &str,
    profile: Option<&str>,
    isolated: Option<IsolatedHow>,
    now_ms: u64,
) {
    let ids = panes.note(
        pane,
        Some(held_in.to_owned()),
        profile.map(str::to_owned),
        isolated,
        now_ms,
    );
    assert_eq!(ids.len(), 1, "one entry to write");
    assert!(panes.write(&ids));
}

/// The entries of panes on the disk, without the one that says since when
/// they are whole.
fn values(directory: &Path) -> Vec<serde_json::Value> {
    let listing = Store::open(directory)
        .unwrap()
        .list::<serde_json::Value>(KIND)
        .unwrap();
    listing
        .live()
        .filter(|entry| entry.id != pane_records::HORIZON_ID)
        .filter_map(|entry| entry.value.clone())
        .collect()
}

/// Scenarios A and B of the audit, as far as the marks go: the pane that
/// was isolated is gone (the connection dropped, it was detached, Mimir
/// was started anew), and whoever opens the data next has to know its
/// session. Fails if `note` keeps the mark in memory alone, or if a
/// lifting takes it away (`Known::ran_isolated` asking for entries that
/// stand only).
#[test]
fn a_session_a_pane_ran_isolated_in_stays_marked_also_after_the_lifting() {
    let place = tempfile::tempdir().unwrap();
    let first = opened(place.path());
    assert_eq!(first.begins_closed(None, "pane-3"), None);
    told(&first, 3, "pane-3", None, Some(IsolatedHow::User), 1_000);
    told(
        &first,
        4,
        ON_HOST,
        Some(PROFILE),
        Some(IsolatedHow::Profile),
        1_000,
    );
    // In the run that was told, at once.
    assert_eq!(
        first.begins_closed(None, "pane-3"),
        Some(ClosedWhy::Entered)
    );
    assert!(first.begins_isolated(None, "pane-3"));

    // The user lifts one of the two.
    told(&first, 3, "pane-3", None, None, 2_000);
    assert!(
        first.begins_closed(None, "pane-3").is_some(),
        "a lifting opens"
    );
    assert!(!first.begins_isolated(None, "pane-3"));

    // The pane of the other is detached while its isolation stands.
    assert!(first.write(&first.gone(4, 3_000)));
    for panes in [opened(place.path()), first] {
        assert!(panes.begins_closed(None, "pane-3").is_some());
        assert!(!panes.begins_isolated(None, "pane-3"));
        assert!(panes.begins_closed(Some(PROFILE), ON_HOST).is_some());
        assert!(panes.begins_isolated(Some(PROFILE), ON_HOST));
        // A session nobody isolated, and the same name on another machine.
        assert_eq!(panes.begins_closed(None, "pane-5"), None);
        assert!(!panes.begins_isolated(None, "pane-5"));
        assert_eq!(panes.begins_closed(None, ON_HOST), None);
    }
}

/// An entry holds the pane, its session, its machine, the times and how
/// the isolation came and ended, and nothing else. Fails if a field is
/// added to `PaneEntry` without a look at this list: nothing out of a pane
/// has a place in it.
#[test]
fn an_entry_names_the_pane_and_holds_nothing_out_of_it() {
    let place = tempfile::tempdir().unwrap();
    let panes = opened(place.path());
    told(
        &panes,
        7,
        ON_HOST,
        Some(PROFILE),
        Some(IsolatedHow::User),
        1_000,
    );
    let made = Made {
        at: 1_766_000_000,
        id: Some(4),
    };
    assert!(panes.write(&panes.set_made(7, made)));
    told(&panes, 7, ON_HOST, Some(PROFILE), None, 2_000);

    assert_eq!(
        values(place.path()),
        [serde_json::json!({
            "pane": 7,
            "held_in": ON_HOST,
            "profile": PROFILE,
            "session_made": 1_766_000_000u64,
            "session_id": 4,
            "since_ms": 1_000,
            "until_ms": 2_000,
            "ended": "lifted",
            "lifted_ms": 2_000,
            "how": "user",
        })],
        "one entry for one isolation, with exactly these fields"
    );
    let read = pane_records::read(&Store::open(place.path()).unwrap()).unwrap();
    assert_eq!(read.kept.len(), 1);
    assert!(read.kept[0].entry.marks());
    let whole = Interval {
        since_ms: 1_000,
        until_ms: Some(2_000),
    };
    assert_eq!(read.intervals(Some(PROFILE)), [whole]);
    assert_eq!(read.intervals(None), []);
}

/// Finding IK-4: every pane that was isolated for a moment while a pane of
/// a server was on its way got an entry "lifted by the user", and its
/// session a mark. Fails if `note` writes a provisional isolation down, or
/// forgets one the window places afterwards.
#[test]
fn an_isolation_that_only_stands_until_the_pane_is_placed_is_no_entry_and_no_mark() {
    let place = tempfile::tempdir().unwrap();
    let panes = opened(place.path());
    let provisional = Some(IsolatedHow::Provisional);
    let session = Some("pane-2".to_owned());

    assert_eq!(
        panes.note(2, session.clone(), None, provisional, 1_000),
        [""; 0]
    );
    // Isolated all the same, for the look at who runs inside it.
    assert_eq!(panes.isolated_now(), [2]);
    assert_eq!(panes.note(2, session.clone(), None, None, 1_100), [""; 0]);
    assert_eq!(panes.isolated_now(), [0u64; 0]);
    assert_eq!(panes.begins_closed(None, "pane-2"), None);
    assert!(values(place.path()).is_empty());

    // One that turns out to be a pane of a server is written down from
    // the moment it was isolated.
    assert_eq!(
        panes.note(5, None, Some(PROFILE.to_owned()), provisional, 2_000),
        [""; 0]
    );
    let placed = panes.note(
        5,
        None,
        Some(PROFILE.to_owned()),
        Some(IsolatedHow::Profile),
        2_050,
    );
    assert!(panes.write(&placed));
    let written = values(place.path());
    assert_eq!(written.len(), 1);
    assert_eq!(written[0]["since_ms"], 2_000);
    assert_eq!(written[0]["how"], "profile");
}

/// Finding IK-3: marks never retired, and a new session that got the name
/// of an old one came back isolated. Fails if `retire` leaves the entries
/// marking, or takes them away as what was.
#[test]
fn a_session_mimir_ended_marks_nothing_and_stays_as_what_was() {
    let place = tempfile::tempdir().unwrap();
    let panes = opened(place.path());
    told(&panes, 3, "pane-3", None, Some(IsolatedHow::User), 1_000);
    // The pane is closed while it is isolated: the session ends with it.
    assert!(panes.write(&panes.gone(3, 2_000)));
    assert!(panes.begins_isolated(None, "pane-3"));
    assert!(panes.write(&panes.retire(None, "pane-3", (2_500, 3_000), &[])));

    for panes in [opened(place.path()), panes] {
        assert_eq!(panes.begins_closed(None, "pane-3"), None);
        assert!(!panes.begins_isolated(None, "pane-3"));
        let entries = panes.entries();
        assert_eq!(entries.kept.len(), 1, "what was is still written");
        assert_eq!(entries.kept[0].entry.session_over_ms, Some(3_000));
        assert_eq!(entries.intervals(None).len(), 1);
    }
}

/// Finding IK3-4 of the third review: the marks were asked of the last
/// reading of the disk, so an entry of an earlier run that was removed or
/// rewritten while Mimir ran stopped marking its session in the middle of
/// the run. Fails if `Known::read` lets a reading replace or remove a mark
/// the run knows (in `known.rs`, insert without the look at what is known,
/// or clear the marks first).
#[test]
fn what_the_disk_loses_or_rewrites_during_a_run_takes_no_mark_from_the_run() {
    let place = tempfile::tempdir().unwrap();
    let before = opened(place.path());
    told(&before, 3, "pane-3", None, Some(IsolatedHow::User), 1_000);
    assert!(before.write(&before.gone(3, 2_000)));
    drop(before);

    // This run only read the entry: it wrote nothing.
    let panes = opened(place.path());
    let marked = |panes: &IsolatedPanes| {
        panes.begins_closed(None, "pane-3") == Some(ClosedWhy::Entered)
            && panes.begins_isolated(None, "pane-3")
    };
    assert!(marked(&panes));
    let store = Store::open(place.path()).unwrap();
    let listing = store.list::<PaneEntry>(KIND).unwrap();
    let found = listing.live().next().expect("the entry");
    let id = found.id.clone();
    let mut entry = found.value.clone().expect("it reads");

    // Rewritten on the disk: lifted, and its session declared over.
    entry.ended = Some(Ended::Lifted);
    entry.lifted_ms = entry.until_ms;
    entry.session_over_ms = Some(9_000);
    store.put(KIND, &id, &entry).unwrap();
    panes.refresh();
    assert!(marked(&panes), "a rewritten entry took the mark");

    // Removed from the disk.
    store.delete(KIND, &id).unwrap();
    panes.refresh();
    assert!(marked(&panes), "a removed entry took the mark");

    // What the disk adds, counts.
    let added = serde_json::json!({"pane": 8, "held_in": "pane-8", "since_ms": 5});
    store.put(KIND, &Store::new_id().unwrap(), &added).unwrap();
    panes.refresh();
    assert!(panes.begins_closed(None, "pane-8").is_some());

    // Only this run takes a mark out (whether the disk takes the entry
    // back after its removal is not the point here).
    let _ = panes.write(&panes.retire(None, "pane-3", (9_400, 9_500), &[]));
    panes.refresh();
    assert_eq!(panes.begins_closed(None, "pane-3"), None);
}

/// Finding IK3-2 (a) of the third review: "did the isolation stand" was
/// said by the entry with the newest `since_ms`. Run 1 isolates and lifts;
/// the machine comes up with its clock behind; run 2 isolates again and
/// the pane goes; the session came back open, because the older lifting
/// had the later time. Fails if the times of the entries follow the wall
/// clock back again (`Known::tick` handing `now_ms` on as it is), or if
/// `Known::stood` asks the newest `since_ms` again.
#[test]
fn a_clock_set_back_between_two_runs_does_not_make_an_older_lifting_the_last_word() {
    let place = tempfile::tempdir().unwrap();
    // Run 1, late by its clock: isolated, and lifted.
    let first = opened(place.path());
    told(&first, 2, "pane-2", None, Some(IsolatedHow::User), 50_000);
    told(&first, 2, "pane-2", None, None, 51_000);
    drop(first);

    // Run 2, with the clock set back: isolated again, and the pane goes
    // while the isolation stands.
    let second = opened(place.path());
    told(&second, 5, "pane-2", None, Some(IsolatedHow::User), 17_000);
    assert!(second.write(&second.gone(5, 18_000)));
    assert!(second.begins_isolated(None, "pane-2"));
    drop(second);

    // Run 3 has the disk alone to go by.
    let third = opened(place.path());
    assert!(
        third.begins_isolated(None, "pane-2"),
        "an older lifting was taken for the last word"
    );
    let again = third
        .entries()
        .kept
        .into_iter()
        .find(|kept| kept.entry.pane == 5)
        .expect("the entry of run 2");
    assert!(
        again.entry.since_ms > 51_000,
        "an entry began before one that was there: {:?}",
        again.entry
    );
    // A pane takes the session up isolated, and the user lifts: that is
    // the last word then, in this run and in the next.
    told(
        &third,
        6,
        "pane-2",
        None,
        Some(IsolatedHow::Carried),
        19_000,
    );
    assert!(third.begins_isolated(None, "pane-2"));
    told(&third, 6, "pane-2", None, None, 19_500);
    assert!(!third.begins_isolated(None, "pane-2"));
    drop(third);
    assert!(!opened(place.path()).begins_isolated(None, "pane-2"));
}

/// Finding IK3-2 (b): an entry put on the disk with a later time and the
/// end "lifted" switched the carry-over off, also against an isolation the
/// run itself had noted. Fails if what this run noted last of a session no
/// longer outranks the disk (in `Known::stood`, take out the look at
/// `written`).
#[test]
fn an_entry_put_on_the_disk_does_not_lift_what_this_run_noted() {
    let place = tempfile::tempdir().unwrap();
    let panes = opened(place.path());
    told(&panes, 3, "pane-3", None, Some(IsolatedHow::User), 1_000);
    assert!(panes.write(&panes.gone(3, 2_000)));

    let planted = serde_json::json!({
        "pane": 9,
        "held_in": "pane-3",
        "since_ms": 9_000_000u64,
        "until_ms": 9_000_001u64,
        "ended": "lifted",
        "lifted_ms": 9_000_001u64,
        "how": "user",
    });
    let store = Store::open(place.path()).unwrap();
    store
        .put(KIND, &Store::new_id().unwrap(), &planted)
        .unwrap();
    panes.refresh();
    assert!(
        panes.begins_isolated(None, "pane-3"),
        "a file lifted what this run noted"
    );
}

/// Finding IK3-1 of the third review: the mark belonged to the name, so
/// ending the old name of a renamed session retired the mark of a session
/// that lives on. Fails if `retire` lets go of an entry whose session tmux
/// still shows (take the look at `alive` out), or if two sessions made in
/// the same second are taken for one although tmux gave them different
/// ids (`Made::could_be` comparing the second alone).
#[test]
fn a_session_tmux_still_shows_under_another_name_keeps_its_mark_when_its_name_is_ended() {
    let made = Made {
        at: 100,
        id: Some(2),
    };
    let panes = IsolatedPanes::of(Place::NoPlace);
    let session = Some("pane-3".to_owned());
    let noted = panes.note(3, session, None, Some(IsolatedHow::User), 1_000);
    assert_eq!(noted.len(), 1);
    assert_eq!(panes.set_made(3, made).len(), 1);
    assert_eq!(panes.gone(3, 2_000).len(), 1);
    assert_eq!(
        panes.marked(None),
        [Marked {
            held_in: "pane-3".to_owned(),
            made: Some(made),
            stood: true,
        }]
    );

    // tmux still shows that session, whatever it is called now.
    let times = (2_500, 3_000);
    assert!(panes.retire(None, "pane-3", times, &[made]).is_empty());
    assert!(panes.begins_closed(None, "pane-3").is_some());
    // Where tmux gave no id, the second it was made in is all there is.
    let without_id = Made { at: 100, id: None };
    assert!(panes
        .retire(None, "pane-3", times, &[without_id])
        .is_empty());
    // Another session made in the same second is another session.
    let sibling = Made {
        at: 100,
        id: Some(7),
    };
    assert_eq!(panes.retire(None, "pane-3", times, &[sibling]).len(), 1);
    assert_eq!(panes.begins_closed(None, "pane-3"), None);
    assert!(panes.marked(None).is_empty());
}

/// Finding IK3-6 of the third review: the retiring runs a moment after the
/// end of a session, and took every mark the name had by then, also that
/// of a new pane that got the name and was isolated in between. Fails if
/// `retire` takes an entry that began after the end was asked, or the
/// entry of an isolation that stands.
#[test]
fn what_a_pane_notes_of_a_name_after_its_end_was_asked_is_not_retired_with_it() {
    let panes = IsolatedPanes::of(Place::NoPlace);
    let session = || Some("pane-3".to_owned());
    let noted = panes.note(3, session(), None, Some(IsolatedHow::User), 1_000);
    assert_eq!(noted.len(), 1);
    assert_eq!(panes.gone(3, 2_000), noted);
    // A pane that was isolated before the end was asked, and stands.
    let stands = panes.note(5, session(), None, Some(IsolatedHow::User), 2_100);
    assert_eq!(stands.len(), 1);
    // Mimir asks for the end of the session.
    let asked = panes.tick();
    // A new session gets the name, and its pane is isolated and goes,
    // before the retiring runs.
    let new = panes.note(8, session(), None, Some(IsolatedHow::User), 5_000);
    assert_eq!(panes.gone(8, 5_500), new);

    let retired = panes.retire(None, "pane-3", (asked, 6_000), &[]);
    assert_eq!(retired, noted, "only the entry of the session that ended");
    assert_eq!(panes.isolated_now(), [5]);
    let left: Vec<u64> = panes
        .entries()
        .kept
        .iter()
        .filter(|kept| kept.entry.marks())
        .map(|kept| kept.entry.pane)
        .collect();
    assert_eq!(left.len(), 2, "{left:?}");
    assert!(left.contains(&5) && left.contains(&8));
    assert!(panes.begins_isolated(None, "pane-3"));
}

/// Fails if an entry that does not read is passed over, or if one of them
/// opens anything (`Known::left_isolated` asking `stood` alone: a damaged
/// record would then read as "not isolated"), or is not told (finding IK-1
/// of the review).
#[test]
fn an_entry_that_does_not_read_isolates_what_it_could_concern_and_is_told() {
    let place = tempfile::tempdir().unwrap();
    let panes = opened(place.path());
    told(&panes, 3, "pane-3", None, Some(IsolatedHow::User), 1_000);
    told(&panes, 3, "pane-3", None, None, 2_000);
    assert_eq!(panes.unread_to_say(), None);
    let store = Store::open(place.path()).unwrap();

    // An entry of a later Mimir with a field this one does not know, and
    // one with a field of a form it does not read: the first reads, the
    // second counts for the session it names and for no other.
    let later = serde_json::json!({"pane": 8, "held_in": "pane-8", "since_ms": 5, "new": [1]});
    let odd = serde_json::json!({"pane": "nine", "held_in": "pane-9", "since_ms": 5});
    for value in [later, odd] {
        store.put(KIND, &Store::new_id().unwrap(), &value).unwrap();
    }
    let again = opened(place.path());
    assert_eq!(
        again.begins_closed(None, "pane-8"),
        Some(ClosedWhy::Entered)
    );
    assert_eq!(
        again.begins_closed(None, "pane-9"),
        Some(ClosedWhy::Entered)
    );
    assert!(
        again.begins_isolated(None, "pane-9"),
        "nobody can say it was lifted"
    );
    assert_eq!(again.begins_closed(None, "pane-5"), None);
    assert!(!again.begins_isolated(None, "pane-3"));
    assert_eq!(again.unread_to_say(), Some(1));
    // Not said before the window took the word (finding IK3-10).
    assert_eq!(again.unread_to_say(), Some(1));
    again.said_unread(1);
    assert_eq!(again.unread_to_say(), None, "said once");

    // One that names no session could concern any: every session that is
    // entered is closed and isolated, and it is told.
    let nameless = serde_json::json!({"pane": "ten"});
    store
        .put(KIND, &Store::new_id().unwrap(), &nameless)
        .unwrap();
    again.refresh();
    assert_eq!(
        again.begins_closed(None, "pane-5"),
        Some(ClosedWhy::Unjudged)
    );
    assert!(again.begins_isolated(None, "pane-5"));
    // Also one whose entry says that it was lifted: the one that does not
    // read may be of a later isolation.
    assert!(again.begins_isolated(None, "pane-3"));
    assert!(again.asks_first(None, "pane-5"), "is the session new?");
    assert_eq!(again.unread_to_say(), Some(2));
    // What the user lifts in this run is known without the disk.
    told(
        &again,
        11,
        "pane-5",
        None,
        Some(IsolatedHow::Carried),
        9_000,
    );
    assert!(again.begins_isolated(None, "pane-5"));
    told(&again, 11, "pane-5", None, None, 9_500);
    assert!(!again.begins_isolated(None, "pane-5"));
}

/// Finding IK-7: a place that cannot be used keeps nothing, and still an
/// isolation can be set and lifted in such a run; what the run is told
/// holds in memory. Fails if `write` answers "not written" for a place
/// that takes nothing at all.
#[test]
fn a_place_that_cannot_be_used_closes_what_is_entered_and_lets_the_user_lift() {
    let panes = IsolatedPanes::of(Place::Unusable);
    assert_eq!(panes.unread_to_say(), Some(0));
    assert_eq!(
        panes.begins_closed(None, "pane-3"),
        Some(ClosedWhy::Unjudged)
    );
    assert!(panes.begins_isolated(None, "pane-3"), "nobody can say");

    let session = Some("pane-3".to_owned());
    let isolated = panes.note(3, session.clone(), None, Some(IsolatedHow::User), 1_000);
    assert!(panes.write(&isolated));
    assert!(panes.begins_isolated(None, "pane-3"));
    let lifted = panes.note(3, session, None, None, 2_000);
    assert!(panes.write(&lifted));
    assert!(!panes.begins_isolated(None, "pane-3"));
    assert_eq!(
        panes.begins_closed(None, "pane-3"),
        Some(ClosedWhy::Entered)
    );
}

/// Fails if the oldest entries are let go whatever they are: one that
/// marks a session, or one that stands, never goes.
#[test]
fn only_entries_that_have_ended_and_mark_nothing_are_let_go() {
    let entry =
        |pane: u64, held_in: Option<&str>, until: Option<u64>, over: Option<u64>| PaneEntry {
            pane,
            held_in: held_in.map(str::to_owned),
            profile: None,
            session_made: None,
            session_id: None,
            since_ms: pane,
            until_ms: until,
            ended: until.map(|_| Ended::Lifted),
            lifted_ms: until,
            how: IsolatedHow::User,
            session_over_ms: over,
        };
    let here: BTreeMap<String, PaneEntry> = [
        ("a", entry(1, Some("pane-1"), Some(9), None)),
        ("b", entry(2, None, Some(9), None)),
        ("c", entry(3, None, None, None)),
        ("d", entry(4, Some("pane-4"), Some(9), Some(9))),
        ("e", entry(5, None, Some(9), None)),
    ]
    .into_iter()
    .map(|(id, entry)| (id.to_owned(), entry))
    .collect();
    let entries = Entries::default().with(&here);

    let going = |most: usize| -> Vec<String> {
        let going = entries.to_prune(most);
        going.into_iter().map(|(id, _)| id).collect()
    };
    assert_eq!(going(5), [""; 0]);
    assert_eq!(going(3), ["b", "d"]);
    // More cannot go than have ended and mark nothing.
    assert_eq!(going(0), ["b", "d", "e"]);
}

/// A core without a place for data keeps nothing and is unsure of
/// nothing; what it is told still counts while it runs.
#[test]
fn without_a_place_for_data_only_this_run_counts() {
    let panes = IsolatedPanes::of(Place::NoPlace);
    assert_eq!(panes.begins_closed(None, "pane-3"), None);
    assert_eq!(panes.unread_to_say(), None);

    let session = Some("pane-3".to_owned());
    let ids = panes.note(3, session.clone(), None, Some(IsolatedHow::User), 1_000);
    assert!(panes.write(&ids));
    assert!(panes.begins_closed(None, "pane-3").is_some());
    assert_eq!(panes.isolated_now(), [3]);
    // Told twice is once.
    let again = panes.note(3, session, None, Some(IsolatedHow::User), 1_500);
    assert_eq!(again, [""; 0]);
}

/// Finding IK2-11 of the second review: a host can offer a session whose
/// name ends in words of its choosing. Fails if such a name is written
/// into an entry, or if the session is not found again under what was
/// written.
#[test]
fn only_a_name_of_mimirs_own_making_is_written_and_another_as_its_digest() {
    for own in ["pane-3", ON_HOST] {
        assert_eq!(pane_records::held_as(own), own);
    }
    let offered = "mimir-01234567-0123456789ab-and words of the host";
    let written = pane_records::held_as(offered);
    assert!(
        written.starts_with("sha256-") && written.len() == 7 + 32,
        "{written}"
    );
    assert!(!written.contains("host"));
    for other in [
        "pane-03",
        "mimir-0123456-0123456789ab",
        "mimir-01234567-0123456789AB",
        "work",
    ] {
        assert_ne!(pane_records::held_as(other), other, "{other}");
    }

    let place = tempfile::tempdir().unwrap();
    let panes = opened(place.path());
    told(
        &panes,
        4,
        offered,
        Some(PROFILE),
        Some(IsolatedHow::User),
        1_000,
    );
    let text = format!("{:?}", values(place.path()));
    assert!(!text.contains("words of the host"), "{text}");
    for panes in [opened(place.path()), panes] {
        assert!(panes.begins_closed(Some(PROFILE), offered).is_some());
        assert!(panes.begins_isolated(Some(PROFILE), offered));
    }
}

/// Finding IK2-6: a run that ended without a word (a crash) left entries
/// without an end, and a pane without a session then counted as isolated
/// for good. Fails if the start does not give them the end "the pane
/// went", or if that end lifts the isolation of a session.
#[test]
fn an_entry_a_run_left_without_an_end_gets_the_end_that_its_pane_went() {
    let place = tempfile::tempdir().unwrap();
    let crashed = opened(place.path());
    told(&crashed, 3, "pane-3", None, Some(IsolatedHow::User), 1_000);
    let plain = crashed.note(4, None, None, Some(IsolatedHow::User), 1_000);
    assert!(crashed.write(&plain));
    drop(crashed);

    let next = opened(place.path());
    let entries = next.entries();
    assert_eq!(entries.kept.len(), 2);
    for kept in &entries.kept {
        assert_eq!(kept.entry.ended, Some(Ended::Gone));
        assert!(kept.entry.until_ms.is_some());
    }
    // The session's isolation stood, and counts as standing on.
    assert!(next.begins_isolated(None, "pane-3"));
    let spans = entries.intervals(None);
    let ended: Vec<bool> = spans.iter().map(|span| span.until_ms.is_some()).collect();
    assert!(ended.contains(&true) && ended.contains(&false), "{spans:?}");
}

/// Finding IK2-9: in a run whose place cannot be used, only a pane that
/// is new in the run can be freed. Fails if the core lifts the isolation
/// of a pane that came back from before in such a run.
#[test]
fn in_a_run_without_a_usable_place_only_a_pane_new_in_the_run_is_freed() {
    let unusable = IsolatedPanes::of(Place::Unusable);
    unusable.entered(3);
    assert!(!unusable.may_lift(3), "it came back from before");
    assert!(unusable.may_lift(4), "new in this run");

    let place = tempfile::tempdir().unwrap();
    let usable = opened(place.path());
    usable.entered(3);
    assert!(usable.may_lift(3));
}

/// An empty folder is not "no pane ever ran isolated": the panes may have
/// run before Mimir kept this record, or somebody emptied it. Fails if the
/// start does not write down since when the entries are whole
/// (`begin_the_record` taken out of `keeping`), if a later start moves that
/// time although nothing went, or if it stays after everything was removed.
#[test]
fn the_record_says_since_when_it_is_whole_and_begins_anew_when_it_was_emptied() {
    let place = tempfile::tempdir().unwrap();
    let since = |panes: &IsolatedPanes| {
        let told = panes.records().expect("known");
        assert!(told.records.is_empty());
        told.known_since_ms.expect("a time")
    };
    let before = crate::record_clock::now_ms();
    let first = since(&opened(place.path()));
    assert!(first >= before, "{first} is before this run");
    assert_eq!(since(&opened(place.path())), first);

    std::thread::sleep(std::time::Duration::from_millis(5));
    std::fs::remove_dir_all(place.path().join(KIND)).unwrap();
    assert!(
        since(&opened(place.path())) > first,
        "emptied, and still whole"
    );
}

/// Two writes of one entry: the later state stays on the disk. Fails if
/// `write` takes the entry from memory without holding its turn, or
/// writes what its caller saw instead of what is known now.
#[test]
fn a_late_write_puts_the_entry_there_as_it_is_now() {
    let place = tempfile::tempdir().unwrap();
    let panes = opened(place.path());
    let session = || Some("pane-3".to_owned());
    let isolated = panes.note(3, session(), None, Some(IsolatedHow::User), 1_000);
    let lifted = panes.note(3, session(), None, None, 2_000);
    // Written in the wrong order.
    assert!(panes.write(&lifted));
    assert!(panes.write(&isolated));
    let written = values(place.path());
    assert_eq!(written.len(), 1);
    assert_eq!(written[0]["ended"], "lifted");
}

/// Finding M1 of the review of 27 December 2026: an entry that goes missing
/// without a note, as a folder does that is restored from a copy, or one
/// somebody puts there. Fails if `Entries::is_whole` does not compare the
/// count, or if such a start is not told.
#[test]
fn an_entry_that_is_missing_or_was_put_there_makes_the_record_begin_anew() {
    let place = tempfile::tempdir().unwrap();
    let first = opened(place.path());
    assert!(!first.begun_anew_to_say(), "the first start of all");
    told(&first, 3, "pane-3", None, Some(IsolatedHow::User), 1_000);
    told(&first, 4, "pane-4", None, Some(IsolatedHow::User), 1_500);
    drop(first);
    let whole = opened(place.path());
    let since = whole.speaks_since().expect("whole");
    assert!(!whole.begun_anew_to_say());
    assert!(whole.records().is_ok());
    drop(whole);

    std::thread::sleep(std::time::Duration::from_millis(5));
    let store = Store::open(place.path()).unwrap();
    let listing = store.list::<serde_json::Value>(KIND).unwrap();
    let entry = listing
        .live()
        .find(|entry| entry.id != pane_records::HORIZON_ID)
        .expect("an entry");
    let file = place.path().join(KIND).join(format!("{}.json", entry.id));
    std::fs::remove_file(file).unwrap();
    let after = opened(place.path());
    assert!(after.begun_anew_to_say());
    after.said_begun_anew();
    assert!(!after.begun_anew_to_say(), "said once");
    let anew = after.speaks_since().expect("whole from here on");
    assert!(anew > since, "what was before is not known");
    drop(after);

    std::thread::sleep(std::time::Duration::from_millis(5));
    let planted = serde_json::json!({
        "pane": 9, "held_in": "pane-3", "since_ms": 5, "until_ms": 6,
        "ended": "lifted", "lifted_ms": 6, "how": "user",
    });
    store
        .put(KIND, &Store::new_id().unwrap(), &planted)
        .unwrap();
    let after = opened(place.path());
    assert!(after.begun_anew_to_say());
    assert!(after.speaks_since() > Some(anew));
}

/// Finding L1 of that review: a pane the core began isolated counts as
/// isolated before the window has said a word of it, and not any more once
/// the user lifted it. Fails if `isolated_now` lists what the window said
/// alone.
#[test]
fn a_pane_the_core_began_isolated_is_isolated_at_once() {
    let panes = IsolatedPanes::of(Place::NoPlace);
    panes.carried(6, false);
    assert_eq!(panes.isolated_now(), [6]);
    let session = || Some("pane-6".to_owned());
    let _ = panes.note(6, session(), None, Some(IsolatedHow::Carried), 1_000);
    assert_eq!(panes.isolated_now(), [6]);
    let _ = panes.note(6, session(), None, None, 2_000);
    assert_eq!(panes.isolated_now(), [0u64; 0]);
}
