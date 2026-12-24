//! The marks of the sessions panes ran isolated in
//! (`crate::closed_sessions`; `docs/SPEC.md`, "Isolation: was über ein
//! Terminal hinaus gilt", finding I1 of the audit of the isolation).

use super::*;

const PROFILE: &str = "0123456789abcdef0123456789abcdef";
const ON_HOST: &str = "mimir-01234567-0123456789ab";

fn opened(directory: &Path) -> ClosedSessions {
    ClosedSessions::open(Some(directory), None, VaultSeen::new())
}

/// Notes and writes, as the core does.
fn told(
    sessions: &ClosedSessions,
    pane: u64,
    held_in: &str,
    profile: Option<&str>,
    isolated: bool,
    now_ms: u64,
) {
    let change = sessions.note(
        pane,
        Some(held_in.to_owned()),
        profile.map(str::to_owned),
        isolated,
        now_ms,
    );
    let change = change.expect("something to write");
    assert!(sessions.write(&change));
}

/// Scenarios A and B of the audit, as far as the marks go: the pane that
/// was isolated is gone (the connection dropped, it was detached, Mimir
/// was started anew), and whoever opens the data next has to know its
/// session. Fails if `note` keeps the mark in memory alone, or if a
/// lifting takes it away (`ran` built from the entries without an end
/// only).
#[test]
fn a_session_a_pane_ran_isolated_in_stays_marked_also_after_the_lifting() {
    let place = tempfile::tempdir().unwrap();
    let first = opened(place.path());
    assert!(!first.begins_closed(None, "pane-3"));
    told(&first, 3, "pane-3", None, true, 1_000);
    told(&first, 4, ON_HOST, Some(PROFILE), true, 1_000);
    // In the run that was told, at once.
    assert!(first.begins_closed(None, "pane-3"));
    assert!(first.begins_isolated(None, "pane-3"));

    // The user lifts one of the two.
    told(&first, 3, "pane-3", None, false, 2_000);
    assert!(
        first.begins_closed(None, "pane-3"),
        "a lifting opens nothing"
    );
    assert!(!first.begins_isolated(None, "pane-3"));

    // Another run, or the same one after the pane is gone.
    first.gone(4);
    for sessions in [opened(place.path()), first] {
        assert!(sessions.begins_closed(None, "pane-3"));
        assert!(!sessions.begins_isolated(None, "pane-3"));
        assert!(sessions.begins_closed(Some(PROFILE), ON_HOST));
        assert!(sessions.begins_isolated(Some(PROFILE), ON_HOST));
        // A session nobody isolated, and the same name on another machine.
        assert!(!sessions.begins_closed(None, "pane-5"));
        assert!(!sessions.begins_isolated(None, "pane-5"));
        assert!(!sessions.begins_closed(None, ON_HOST));
    }
}

/// An entry holds the pane, its session, its machine and the times, and
/// nothing else. Fails if a field is added to `IsolatedPane` without a
/// look at this list: nothing out of a pane has a place in it.
#[test]
fn an_entry_names_the_pane_and_holds_nothing_out_of_it() {
    let place = tempfile::tempdir().unwrap();
    let sessions = opened(place.path());
    told(&sessions, 7, ON_HOST, Some(PROFILE), true, 1_000);
    told(&sessions, 7, ON_HOST, Some(PROFILE), false, 2_000);

    let listing = Store::open(place.path())
        .unwrap()
        .list::<serde_json::Value>(KIND)
        .unwrap();
    let values: Vec<_> = listing
        .live()
        .filter_map(|entry| entry.value.clone())
        .collect();
    assert_eq!(
        values,
        [serde_json::json!({
            "pane": 7,
            "held_in": ON_HOST,
            "profile": PROFILE,
            "since_ms": 1_000,
            "until_ms": 2_000,
            "by": "user",
        })],
        "one entry for one isolation, with exactly these fields"
    );
}

/// Fails if `read_disk` passes over a file that does not read (`damaged`
/// not looked at), or if `begins_closed` takes "cannot be read" for "no
/// pane ran isolated".
#[test]
fn an_entry_that_does_not_read_closes_every_session_that_is_entered() {
    let place = tempfile::tempdir().unwrap();
    let sessions = opened(place.path());
    told(&sessions, 3, "pane-3", None, true, 1_000);
    // Somebody damages the one entry.
    let mut damaged = 0;
    for file in std::fs::read_dir(place.path().join(KIND)).unwrap() {
        std::fs::write(file.unwrap().path(), "{").unwrap();
        damaged += 1;
    }
    assert_eq!(damaged, 1);

    let again = opened(place.path());
    for session in ["pane-3", "pane-5"] {
        assert!(again.begins_closed(None, session), "{session}");
        assert!(again.begins_isolated(None, session), "{session}");
    }
    // An entry that reads and cannot be Mimir's counts the same.
    let other = tempfile::tempdir().unwrap();
    let planted = IsolatedPane {
        pane: 1,
        held_in: Some("a name\nwith a line break".to_owned()),
        profile: None,
        since_ms: 1,
        until_ms: None,
        by: None,
    };
    let store = Store::open(other.path()).unwrap();
    store
        .put(KIND, &Store::new_id().unwrap(), &planted)
        .unwrap();
    assert!(opened(other.path()).begins_closed(None, "pane-5"));
}

/// The sealed witness: a vault that is there and cannot be read marks
/// every session; one that reads marks the sessions its record names.
/// Fails if `begins_closed` goes by the plain entries alone while there is
/// a vault (`Sealed::Unknown` answered like `Sealed::NoVault`).
#[test]
fn what_the_vault_says_counts_beside_the_entries_and_a_locked_vault_closes() {
    let place = tempfile::tempdir().unwrap();
    let sessions = opened(place.path());
    assert!(
        !sessions.begins_closed(None, "pane-3"),
        "no vault, no entry"
    );

    sessions.known().sealed = Sealed::Unknown;
    assert!(sessions.begins_closed(None, "pane-3"));
    // Whether the isolation still stood is the entries' to say.
    assert!(!sessions.begins_isolated(None, "pane-3"));

    // The record as the earlier sessions write it, with fields this
    // module passes over.
    let record = serde_json::json!({
        "version": 1,
        "panes": [
            {"id": "00", "pane": 3, "held_in": "pane-3", "since_ms": 1, "until_ms": 2,
             "changed_ms": 2, "device": "d", "fingerprints": ["ab"],
             "lifted": [{"at_ms": 2, "by": "user"}]},
            {"id": "01", "pane": 4, "held_in": ON_HOST, "profile": PROFILE, "since_ms": 1,
             "changed_ms": 1, "device": "d", "fingerprints": []},
            {"id": "02", "pane": 5, "since_ms": 1, "changed_ms": 1, "device": "d",
             "fingerprints": []},
        ],
        "older": ["cd"],
    });
    let named = sessions_of_record(&serde_json::to_vec(&record).unwrap()).unwrap();
    sessions.known().sealed = Sealed::Known(named);
    assert!(sessions.begins_closed(None, "pane-3"));
    assert!(sessions.begins_closed(Some(PROFILE), ON_HOST));
    assert!(!sessions.begins_closed(None, "pane-5"));

    // Another version, or no record at all, is one that does not open.
    assert!(sessions_of_record(br#"{"version":2,"panes":[]}"#).is_none());
    assert!(sessions_of_record(b"not json").is_none());
}

/// A core without a place for data keeps nothing and is unsure of
/// nothing; what it is told still counts while it runs.
#[test]
fn without_a_place_for_data_only_this_run_counts() {
    let sessions = ClosedSessions::open(None, None, VaultSeen::new());
    assert!(!sessions.begins_closed(None, "pane-3"));
    assert!(!sessions.begins_isolated(None, "pane-3"));

    let change = sessions.note(3, Some("pane-3".to_owned()), None, true, 1_000);
    assert!(change.is_some_and(|change| sessions.write(&change)));
    assert!(sessions.begins_closed(None, "pane-3"));
    assert_eq!(sessions.isolated_now(), [3]);
    // Told twice is once.
    assert_eq!(
        sessions.note(3, Some("pane-3".to_owned()), None, true, 1_500),
        None
    );
}
