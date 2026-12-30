//! After a run that was lost: how long the strictness holds
//! (`pane_records::Horizon::lost_before_ms`, `Known::is_unproven`), and the
//! word an isolation gets that Mimir made because it could not prove
//! otherwise (`IsolatedHow::Unproven`). `docs/SPEC.md`, "Isolation: was über
//! ein Terminal hinaus gilt".

use std::path::Path;

use mimir_proto::{IsolatedHow, RecordIncomplete};

use super::pane_records::{self, horizon_of, Made, AHEAD_MS, HORIZON_ID, KIND};
use super::{IsolatedPanes, Place};
use crate::store::Store;

const PROFILE: &str = "0123456789abcdef0123456789abcdef";
const ON_HOST: &str = "mimir-01234567-0123456789ab";
/// Two sessions of long before.
const OLD: Made = Made {
    at: 100,
    id: Some(3),
};
const OTHER: Made = Made {
    at: 100,
    id: Some(4),
};

fn opened(directory: &Path) -> IsolatedPanes {
    IsolatedPanes::of(Place::of_directory(Some(directory)))
}

/// A run that is killed.
fn lost_run(directory: &Path) {
    let panes = opened(directory);
    panes.run.is_killed();
}

/// What a pane does that enters a session and begins isolated because
/// nothing proves otherwise: the core begins it so, the window says so, and,
/// if `lifts`, the user lifts it.
fn enters(
    panes: &IsolatedPanes,
    pane: u64,
    session: &str,
    profile: Option<&str>,
    made: Option<Made>,
    lifts: bool,
) {
    let now_ms = crate::record_clock::now_ms();
    let note = |how: Option<IsolatedHow>| {
        let profile = profile.map(str::to_owned);
        let ids = panes.note(pane, Some(session.to_owned()), profile, how, now_ms);
        assert!(panes.write(&ids));
    };
    panes.carried(pane, true);
    note(Some(IsolatedHow::Carried));
    if let Some(made) = made {
        assert!(panes.write(&panes.set_made(pane, made)));
    }
    if lifts {
        note(None);
    }
    assert!(panes.write(&panes.gone(pane, now_ms)));
}

/// Whether a session of this machine counts as isolated for want of proof.
fn is_unproven(panes: &IsolatedPanes, made: Made) -> bool {
    let entered = !panes.speaks(Some(made)).1;
    let as_client = panes.left_here(Vec::new()).could_be("pane-3", Some(made));
    assert_eq!(entered, as_client, "one rule for both");
    entered
}

/// Three starts after a crash, without a vault. Fails if the strictness is
/// only in the memory of the run that began the record anew
/// (`begin_the_record` not writing `lost_before_ms`, `Known::read` not taking
/// it), if an entry of the time since does not end it for its session
/// (`Known::is_unproven`), or if it ends it for another one.
#[test]
fn a_session_of_before_a_lost_run_stays_unproven_until_an_entry_since_says_how_it_stands() {
    let place = tempfile::tempdir().unwrap();
    lost_run(place.path());

    let first = opened(place.path());
    let why = first.why_begun_anew();
    assert_eq!(why, Some(RecordIncomplete::EndedWithoutAWord));
    assert!(first.lost_a_run() && first.lost_now());
    assert!(is_unproven(&first, OLD) && is_unproven(&first, OTHER));
    first.ends();
    drop(first);

    // Nobody entered it in that run.
    let second = opened(place.path());
    assert_eq!(second.why_begun_anew(), None, "said by one start");
    assert!(second.lost_a_run() && !second.lost_now());
    assert!(is_unproven(&second, OLD) && is_unproven(&second, OTHER));
    enters(&second, 7, "pane-3", None, Some(OLD), true);
    enters(&second, 8, "pane-4", None, Some(OTHER), false);
    second.ends();
    drop(second);

    let third = opened(place.path());
    assert!(!is_unproven(&third, OLD), "lifted since");
    assert!(!third.begins_isolated(None, "pane-3"));
    // The other one was left isolated: by its own entry now.
    assert!(third.speaks(Some(OTHER)).1);
    assert!(third.begins_isolated(None, "pane-4"));
    let another = Made { at: 100, id: None };
    assert!(is_unproven(&third, another), "not exactly that session");
    assert!(!third.speaks(None).1, "nor one tmux gives no time for");
}

/// The same on a host, where the name is what is known. Fails if
/// `begins_isolated_on_host` asks what this run noted alone.
#[test]
fn a_session_on_a_host_is_proven_by_an_entry_of_its_name_since() {
    let place = tempfile::tempdir().unwrap();
    lost_run(place.path());
    let first = opened(place.path());
    assert!(first.begins_isolated_on_host(PROFILE, ON_HOST));
    first.ends();
    drop(first);
    let second = opened(place.path());
    assert!(second.begins_isolated_on_host(PROFILE, ON_HOST));
    enters(&second, 7, ON_HOST, Some(PROFILE), None, true);
    second.ends();
    drop(second);
    let third = opened(place.path());
    assert!(!third.begins_isolated_on_host(PROFILE, ON_HOST));
    let another = "mimir-01234567-ba9876543210";
    assert!(third.begins_isolated_on_host(PROFILE, another));
}

/// The time goes through every later beginning, and never back. Fails if
/// `begin_the_record` or `prune` writes the entry without it.
#[test]
fn a_later_beginning_and_the_tidying_up_keep_the_time_of_the_lost_run() {
    let place = tempfile::tempdir().unwrap();
    let store = Store::open(place.path()).unwrap();
    lost_run(place.path());
    let first = opened(place.path());
    // Entries that mark nothing, for the tidying up.
    for pane in 1..4 {
        let ids = first.note(pane, None, None, Some(IsolatedHow::User), 1_000);
        assert!(first.write(&ids));
        assert!(first.write(&first.gone(pane, 2_000)));
    }
    first.ends();
    drop(first);
    let lost = horizon_of(&store).expect("whole").lost_before_ms;
    assert!(lost.is_some());

    // Too many entries.
    let tidied = IsolatedPanes::keeping(Place::of_directory(Some(place.path())), 1);
    assert_eq!(tidied.entries().kept.len(), 1);
    tidied.ends();
    drop(tidied);
    assert_eq!(horizon_of(&store).expect("whole").lost_before_ms, lost);

    // Somebody puts an entry there: the record begins anew.
    let planted = serde_json::json!({"pane": 9, "since_ms": 5, "until_ms": 6});
    let id = Store::new_id().unwrap();
    store.put(KIND, &id, &planted).unwrap();
    let anew = opened(place.path());
    assert_eq!(anew.why_begun_anew(), Some(RecordIncomplete::Changed));
    assert!(!anew.lost_now(), "that is no lost run");
    assert_eq!(horizon_of(&store).expect("whole").lost_before_ms, lost);
    assert!(is_unproven(&anew, OLD));
    drop(anew);

    // A second lost run is later.
    lost_run(place.path());
    drop(opened(place.path()));
    assert!(horizon_of(&store).expect("whole").lost_before_ms > lost);
}

/// The entry that would say so is gone, and the folder is not: nobody knows
/// whether a run was lost. Fails if that counts as "none was"
/// (`begin_the_record`), or if the first start of all counts as such.
#[test]
fn where_the_entry_that_says_so_is_missing_a_run_counts_as_lost() {
    let place = tempfile::tempdir().unwrap();
    let store = Store::open(place.path()).unwrap();
    let first = opened(place.path());
    assert!(!first.lost_a_run(), "the first start of all");
    first.ends();
    drop(first);
    let whole = horizon_of(&store).expect("whole");
    assert_eq!(whole.lost_before_ms, None);
    store.withdraw(KIND, HORIZON_ID).unwrap();

    let next = opened(place.path());
    assert_eq!(next.why_begun_anew(), Some(RecordIncomplete::Changed));
    assert!(next.lost_a_run() && next.lost_now());
    assert!(is_unproven(&next, OLD));
    assert!(horizon_of(&store).expect("anew").lost_before_ms.is_some());
}

/// An entry of before the lost run whose time lies ahead (the clock was set
/// back since) proves nothing. Fails if `lost_before_ms` is the time of the
/// new beginning alone, and not later than every time an entry names.
#[test]
fn an_entry_of_before_the_lost_run_proves_nothing_whatever_its_time() {
    let place = tempfile::tempdir().unwrap();
    let ahead = crate::record_clock::now_ms() + AHEAD_MS / 2;
    let lost = opened(place.path());
    let note = |how: Option<IsolatedHow>| {
        let ids = lost.note(3, Some("pane-3".to_owned()), None, how, ahead);
        assert!(lost.write(&ids));
    };
    note(Some(IsolatedHow::User));
    assert!(lost.write(&lost.set_made(3, OLD)));
    note(None);
    lost.run.is_killed();
    drop(lost);

    let next = opened(place.path());
    assert!(is_unproven(&next, OLD), "lifted, as only the lost run says");
    enters(&next, 7, "pane-3", None, Some(OLD), true);
    next.ends();
    drop(next);
    assert!(!is_unproven(&opened(place.path()), OLD), "said since");
}

/// The agent of a session of before puts an entry on the disk while Mimir
/// runs: of the time since the lost run, and lifted. Fails if
/// `Known::is_unproven` or `Known::stood` goes by an entry that was not there
/// when this run read the disk first (`Known::may_loosen` answering yes), also
/// where it takes the file of one that was there and marked nothing.
#[test]
fn an_entry_that_appears_during_the_run_proves_nothing_and_ends_nothing() {
    let place = tempfile::tempdir().unwrap();
    let store = Store::open(place.path()).unwrap();
    // An entry whose session is over, and one that stood.
    let before = opened(place.path());
    enters(&before, 5, "pane-5", None, Some(OTHER), false);
    let over = before.note(
        6,
        Some("pane-6".to_owned()),
        None,
        Some(IsolatedHow::User),
        1,
    );
    assert!(before.write(&over));
    assert!(before.write(&before.gone(6, 2)));
    let now = before.tick() + 1;
    assert!(before.write(&before.retire(None, "pane-6", (now, now), &[])));
    before.run.is_killed();
    drop(before);

    let panes = opened(place.path());
    assert!(is_unproven(&panes, OLD));
    assert!(panes.begins_isolated(None, "pane-5"));
    let lost = horizon_of(&store).expect("whole").lost_before_ms;
    let since = lost.expect("a lost run");
    let planted = |session: &str, profile: Option<&str>, made: Made| {
        serde_json::json!({
            "pane": 9, "held_in": session, "profile": profile,
            "session_made": made.at, "session_id": made.id,
            "since_ms": since + 1, "until_ms": since + 2,
            "ended": "lifted", "lifted_ms": since + 2, "how": "user",
        })
    };
    let new = || Store::new_id().unwrap();
    for (id, entry) in [
        (new(), planted("pane-3", None, OLD)),
        (over[0].clone(), planted("pane-3", None, OLD)),
        (new(), planted("pane-5", None, OTHER)),
        (new(), planted(ON_HOST, Some(PROFILE), OLD)),
    ] {
        store.put(KIND, &id, &entry).unwrap();
    }
    panes.refresh();
    assert!(is_unproven(&panes, OLD), "a file proved it");
    assert!(panes.begins_isolated_on_host(PROFILE, ON_HOST));
    assert!(panes.begins_isolated(None, "pane-5"), "a file lifted it");
    assert!(panes.left_here(Vec::new()).could_be("pane-5", Some(OTHER)));
    assert!(panes.says_it_stood(None, "pane-5", Some(OTHER)));
    // What this run notes itself counts all the same.
    enters(&panes, 7, "pane-3", None, Some(OLD), true);
    assert!(panes.speaks(Some(OLD)).1);
}

/// A start that does not get the turn of all runs cannot look at what the runs
/// before it left. Fails if sessions of before count as proven then
/// (`starts` without `lost_before`), or at the first start of all.
#[test]
fn a_start_that_cannot_look_at_the_runs_before_it_proves_nothing() {
    let place = tempfile::tempdir().unwrap();
    let store = Store::open(place.path()).unwrap();
    opened(place.path()).ends();
    let held = super::all_runs::Turn::take(&store).expect("nobody has it");
    let panes = opened(place.path());
    drop(held);
    assert!(panes.lost_a_run() && !panes.lost_now());
    assert!(is_unproven(&panes, OLD));
    assert!(panes.begins_isolated_on_host(PROFILE, ON_HOST));
}

/// Another Mimir on the same directory was running when this one was started
/// and found the lost run. Fails if `Known::read` does not take the time up.
#[test]
fn a_run_that_was_there_already_learns_of_the_lost_one() {
    let place = tempfile::tempdir().unwrap();
    let one = opened(place.path());
    assert!(!is_unproven(&one, OLD));
    lost_run(place.path());
    let other = opened(place.path());
    assert!(other.lost_now());
    assert!(is_unproven(&one, OLD));
}

/// The entry of a Mimir that did not know the time reads, and says that no
/// run was lost. Fails if the field is asked for.
#[test]
fn an_entry_of_an_older_mimir_without_the_time_reads() {
    let old = serde_json::json!({"known_since_ms": 5, "accounted_ms": 5, "entries": 2});
    let read: pane_records::Horizon = serde_json::from_value(old.clone()).unwrap();
    assert_eq!(read.lost_before_ms, None);
    // And is written as that one reads it.
    assert_eq!(serde_json::to_value(read).unwrap(), old);
}

/// What is written of how an isolation came.
fn how_written(directory: &Path) -> Vec<IsolatedHow> {
    let store = Store::open(directory).unwrap();
    let kept = pane_records::read(&store).unwrap().kept;
    kept.into_iter().map(|one| one.entry.how).collect()
}

/// Fails if the core's own reason for beginning a pane isolated does not go
/// before what the window made of it (`IsolatedPanes::note`), or if it goes
/// before the word of the user or of a server.
#[test]
fn the_entry_says_unproven_exactly_where_nothing_said_that_the_isolation_stood() {
    use IsolatedHow::{Carried, Profile, Provisional, Unproven, User};
    for (begun, said, wanted) in [
        (Some(true), Carried, Unproven),
        (Some(true), Provisional, Unproven),
        (Some(false), Carried, Carried),
        (Some(false), Unproven, Carried),
        (Some(true), Profile, Profile),
        (Some(true), User, User),
        // The window alone knows it: a session that is resumed isolated.
        (None, Unproven, Unproven),
        (None, Carried, Carried),
    ] {
        let place = tempfile::tempdir().unwrap();
        let panes = opened(place.path());
        if let Some(is_unproven) = begun {
            panes.carried(3, is_unproven);
        }
        let ids = panes.note(3, Some("pane-3".to_owned()), None, Some(said), 1_000);
        assert!(panes.write(&ids));
        assert_eq!(how_written(place.path()), [wanted], "{begun:?} {said:?}");
    }
}

/// Whether an isolation is carried on: only what an entry says. Fails if
/// `says_it_stood` counts a lifting that nobody vouches for as one that
/// stood, or does not find a renamed session.
#[test]
fn an_isolation_is_carried_on_only_where_an_entry_says_that_it_stood() {
    let place = tempfile::tempdir().unwrap();
    let panes = opened(place.path());
    enters(&panes, 7, "pane-3", None, Some(OLD), false);
    enters(&panes, 8, "pane-4", None, Some(OTHER), true);
    assert!(panes.says_it_stood(None, "pane-3", None));
    assert!(panes.says_it_stood(None, "pane-9", Some(OLD)), "renamed");
    assert!(!panes.says_it_stood(None, "pane-4", Some(OTHER)));
    assert!(!panes.says_it_stood(None, "pane-9", None));
    assert!(!panes.says_it_stood(Some(PROFILE), "pane-3", Some(OLD)));
}

/// A word a later Mimir writes and this one does not know, as an older one
/// meets `unproven`: the session the entry names counts as isolated and never
/// lifted. Fails if such an entry is passed over, or read as another word.
#[test]
fn an_entry_with_a_word_nobody_knows_keeps_its_session_isolated() {
    let place = tempfile::tempdir().unwrap();
    opened(place.path()).ends();
    let store = Store::open(place.path()).unwrap();
    let entry = serde_json::json!({
        "pane": 3, "held_in": "pane-3", "since_ms": 5, "until_ms": 6,
        "ended": "lifted", "lifted_ms": 6, "how": "a word of tomorrow",
    });
    store.put(KIND, &Store::new_id().unwrap(), &entry).unwrap();
    let panes = opened(place.path());
    assert_eq!(panes.unread_to_say(), Some(1), "and it is said");
    assert!(panes.begins_isolated(None, "pane-3"));
    assert!(
        !panes.begins_isolated(None, "pane-4"),
        "it names its session"
    );
}
