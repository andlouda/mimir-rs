//! The entries of the panes that ran isolated and the marks of their
//! sessions (`crate::isolated_panes`; `docs/SPEC.md`, "Isolation: was über
//! ein Terminal hinaus gilt", finding I1 of the audit of the isolation and
//! IK-1 to IK-4 of the review).

use super::pane_records::{self, Interval};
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

fn values(directory: &Path) -> Vec<serde_json::Value> {
    let listing = Store::open(directory)
        .unwrap()
        .list::<serde_json::Value>(KIND)
        .unwrap();
    listing
        .live()
        .filter_map(|entry| entry.value.clone())
        .collect()
}

/// Scenarios A and B of the audit, as far as the marks go: the pane that
/// was isolated is gone (the connection dropped, it was detached, Mimir
/// was started anew), and whoever opens the data next has to know its
/// session. Fails if `note` keeps the mark in memory alone, or if a
/// lifting takes it away (`Entries::ran_isolated` asking for entries that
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
    assert!(panes.write(&panes.set_made(7, 1_766_000_000)));
    told(&panes, 7, ON_HOST, Some(PROFILE), None, 2_000);

    assert_eq!(
        values(place.path()),
        [serde_json::json!({
            "pane": 7,
            "held_in": ON_HOST,
            "profile": PROFILE,
            "session_made": 1_766_000_000u64,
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
    assert!(read.ran_isolated(Some(PROFILE), ON_HOST));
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
    assert!(panes.write(&panes.retire(None, "pane-3", 2_000)));

    for panes in [opened(place.path()), panes] {
        assert_eq!(panes.begins_closed(None, "pane-3"), None);
        assert!(!panes.begins_isolated(None, "pane-3"));
        let entries = panes.entries();
        assert_eq!(entries.kept.len(), 1, "what was is still written");
        assert_eq!(entries.kept[0].entry.session_over_ms, Some(2_000));
        assert_eq!(entries.intervals(None).len(), 1);
    }
}

/// Fails if an entry that does not read is passed over, or if one of them
/// closes and isolates every session for good and without a word (finding
/// IK-1 and the last point of IK-14 of the review).
#[test]
fn an_entry_that_does_not_read_closes_what_it_could_concern_and_is_told() {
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
    assert_eq!(again.unread_to_say(), None, "said once");

    // One that names no session could concern any: every session that is
    // entered is closed, none is isolated on its account, and it is told.
    let nameless = serde_json::json!({"pane": "ten"});
    store
        .put(KIND, &Store::new_id().unwrap(), &nameless)
        .unwrap();
    again.refresh();
    assert_eq!(
        again.begins_closed(None, "pane-5"),
        Some(ClosedWhy::Unjudged)
    );
    assert!(!again.begins_isolated(None, "pane-5"));
    assert!(!again.begins_isolated(None, "pane-3"));
    assert_eq!(again.unread_to_say(), Some(2));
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
    assert!(!panes.begins_isolated(None, "pane-3"));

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

    assert_eq!(entries.to_prune(5), [""; 0]);
    assert_eq!(entries.to_prune(3), ["b", "d"]);
    // More cannot go than have ended and mark nothing.
    assert_eq!(entries.to_prune(0), ["b", "d", "e"]);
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
