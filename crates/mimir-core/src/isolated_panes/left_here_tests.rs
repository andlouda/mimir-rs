//! Which sessions count as left isolated for a program that connects
//! (`super`). With a real tmux and a real vault: `tests/peer_in_pane.rs`.

use std::path::Path;
use std::sync::Arc;

use mimir_proto::IsolatedHow;

use crate::isolated_panes::pane_records::{self, Ended, Made, PaneEntry, KIND};
use crate::isolated_panes::{IsolatedPanes, Place};
use crate::seal::{MemorySeals, Seals};
use crate::store::Store;

const OLD: Made = Made {
    at: 100,
    id: Some(3),
};
const NEW: Made = Made {
    at: 200,
    id: Some(4),
};

fn run(directory: &Path, vault: &Arc<MemorySeals>) -> IsolatedPanes {
    let panes = IsolatedPanes::of(Place::of_directory(Some(directory)));
    panes.beside(Seals::new(vault.clone()))
}

/// A run in which a pane ran isolated in `pane-3` and was left so, and then
/// what somebody made of its entry.
fn left_and_changed(directory: &Path, made: Option<Made>, change: impl Fn(&mut PaneEntry)) {
    let panes = IsolatedPanes::of(Place::of_directory(Some(directory)));
    let how = Some(IsolatedHow::User);
    let ids = panes.note(3, Some("pane-3".to_owned()), None, how, 1_000);
    assert!(panes.write(&ids));
    if let Some(made) = made {
        assert!(panes.write(&panes.set_made(3, made)));
    }
    let _ = panes.gone(3, 2_000);
    panes.ends();
    let store = Store::open(directory).unwrap();
    for kept in pane_records::read(&store).unwrap().kept {
        let mut entry = kept.entry;
        change(&mut entry);
        store.put(KIND, &kept.id, &entry).unwrap();
    }
}

fn lifted(entry: &mut PaneEntry) {
    entry.ended = Some(Ended::Lifted);
    entry.lifted_ms = entry.until_ms;
}

fn over(entry: &mut PaneEntry) {
    entry.session_over_ms = entry.until_ms;
}

/// Removes every entry of a pane, and corrects the count: nothing is left to
/// see it by.
fn removed(directory: &Path) {
    let store = Store::open(directory).unwrap();
    for kept in pane_records::read(&store).unwrap().kept {
        let file = directory.join(KIND).join(format!("{}.json", kept.id));
        std::fs::remove_file(file).unwrap();
    }
    let mut horizon = pane_records::horizon_of(&store).expect("whole");
    horizon.entries = 0;
    store
        .put(KIND, pane_records::HORIZON_ID, &horizon)
        .unwrap();
}

/// Fails if a lifting, the end of a session or a missing entry that only the
/// disk says lets the agent of that session in beside a vault
/// (`Known::is_unproven` not asked in `left_here`, or without `vouched`), or
/// if anything changes without a vault. Beside one every session this run
/// neither made nor noted counts, whatever it is called.
#[test]
fn beside_a_vault_the_disk_alone_frees_no_session_that_was_left_isolated() {
    type Change = fn(&mut PaneEntry);
    for (what, change) in [
        ("lifted", Some(lifted as Change)),
        ("over", Some(over as Change)),
        ("removed", None),
    ] {
        for (vault, counts) in [
            (MemorySeals::locked(), true),
            (MemorySeals::not_set_up(), false),
        ] {
            let place = tempfile::tempdir().unwrap();
            left_and_changed(place.path(), Some(OLD), |entry| {
                if let Some(change) = change {
                    change(entry);
                }
            });
            if change.is_none() {
                removed(place.path());
            }
            let panes = run(place.path(), &vault);
            assert_eq!(panes.why_begun_anew(), None, "unnoticed: {what}");
            let left = panes.left_here(Vec::new());
            assert_eq!(left.could_be("pane-3", Some(OLD)), counts, "{what}");
            assert_eq!(left.could_be("pane-9", Some(OLD)), counts, "renamed");
            assert_eq!(left.is_empty(), !counts, "{what}");
            // An entry that is there names a session, whatever it says of it
            // (`Known::names_no_session_here` looking at those that stood).
            assert_eq!(left.names_none(), change.is_none(), "{what}");
            // One this run made is nobody's past; any other one may be.
            let left = panes.left_here(vec![NEW]);
            assert!(!left.could_be("pane-3", Some(NEW)), "{what}");
            assert_eq!(left.could_be("pane-3", None), counts, "{what}");
        }
    }
    // What the entries themselves say counts with and without.
    for vault in [MemorySeals::locked(), MemorySeals::not_set_up()] {
        let place = tempfile::tempdir().unwrap();
        left_and_changed(place.path(), Some(OLD), |_| {});
        let left = run(place.path(), &vault).left_here(vec![OLD]);
        assert!(left.could_be("pane-3", Some(OLD)));
    }
}

/// An entry without a time finds its session by the name, also without a
/// vault. Fails if `could_be` passes over a mark that has no time.
#[test]
fn an_entry_without_a_time_counts_by_its_name() {
    let place = tempfile::tempdir().unwrap();
    left_and_changed(place.path(), None, |_| {});
    let panes = run(place.path(), &MemorySeals::not_set_up());
    let left = panes.left_here(Vec::new());
    assert!(left.could_be("pane-3", Some(OLD)));
    assert!(!left.could_be("pane-5", Some(OLD)));
    assert!(!left.names_none());
}

/// Fails if the look at clients passes over an entry that does not read
/// (`Known::is_doubted_here` without `half_reads` or without
/// `unread_could_say_so`): the agent of an isolated session could damage its
/// entry and come in, although a pane that enters the session is isolated.
#[test]
fn an_entry_that_does_not_read_keeps_the_agent_of_what_it_could_concern_out() {
    for (damaged, names_it) in [
        (
            serde_json::json!({"pane": "x", "held_in": "pane-3", "since_ms": 5}),
            true,
        ),
        (serde_json::json!({"pane": "x", "since_ms": 5}), false),
    ] {
        let place = tempfile::tempdir().unwrap();
        run(place.path(), &MemorySeals::not_set_up()).ends();
        let store = Store::open(place.path()).unwrap();
        store
            .put(KIND, &Store::new_id().unwrap(), &damaged)
            .unwrap();
        let panes = run(place.path(), &MemorySeals::not_set_up());
        let left = panes.left_here(vec![NEW]);
        assert!(!left.is_empty());
        assert!(!left.names_none(), "nobody can say that: {damaged}");
        assert!(left.could_be("pane-3", Some(OLD)), "{damaged}");
        assert_eq!(left.could_be("pane-5", Some(OLD)), !names_it, "{damaged}");
        assert!(!left.could_be("pane-3", Some(NEW)), "made in this run");
    }
}

/// Beside a vault: an undated entry whose session is said to be over, and a
/// new session under its name. Fails if one this run made itself counts as
/// it (`known_here`).
#[test]
fn an_undated_entry_does_not_count_for_a_session_this_run_made_under_its_name() {
    let place = tempfile::tempdir().unwrap();
    left_and_changed(place.path(), None, over);
    let panes = run(place.path(), &MemorySeals::locked());
    let left = panes.left_here(vec![NEW]);
    assert!(left.could_be("pane-3", Some(OLD)));
    assert!(!left.could_be("pane-3", Some(NEW)), "made in this run");
}

/// Sessions on hosts say nothing of this machine: a machine without tmux
/// whose user works in sessions on hosts names none here. Fails if
/// `names_no_session_here` counts them, or if a session noted in this run
/// alone does not count.
#[test]
fn only_a_session_of_this_machine_is_one_that_is_named_here() {
    let place = tempfile::tempdir().unwrap();
    let panes = run(place.path(), &MemorySeals::locked());
    let how = Some(IsolatedHow::User);
    let on_host = Some("mimir-01234567-0123456789ab".to_owned());
    let profile = Some("0123456789abcdef0123456789abcdef".to_owned());
    assert!(panes.write(&panes.note(3, on_host, profile, how, 1_000)));
    assert!(panes.left_here(Vec::new()).names_none());
    // Not written yet.
    let _ = panes.note(4, Some("pane-4".to_owned()), None, how, 1_000);
    assert!(!panes.left_here(Vec::new()).names_none());
}

/// A core without a place for its data never kept a record, so none is
/// missing. Fails if `left_here` doubts there (`keeps` not asked).
#[test]
fn a_core_that_keeps_no_record_doubts_no_session() {
    let panes = IsolatedPanes::of(Place::NoPlace).beside(Seals::new(MemorySeals::locked()));
    let left = panes.left_here(Vec::new());
    assert!(left.is_empty());
    assert!(!left.could_be("pane-3", Some(OLD)));
}

/// Fails if what this run noted last of a session does not count: the user
/// could let no client in there any more.
#[test]
fn what_this_run_noted_of_a_session_counts_before_what_the_disk_says_of_it() {
    let place = tempfile::tempdir().unwrap();
    left_and_changed(place.path(), Some(OLD), over);
    let panes = run(place.path(), &MemorySeals::locked());
    let note = |how: Option<IsolatedHow>, now_ms: u64| {
        let _ = panes.note(7, Some("pane-3".to_owned()), None, how, now_ms);
    };
    note(Some(IsolatedHow::Carried), 3_000);
    let _ = panes.set_made(7, OLD);
    assert!(panes.left_here(Vec::new()).could_be("pane-3", Some(OLD)));
    note(None, 4_000);
    let left = panes.left_here(Vec::new());
    assert!(!left.could_be("pane-3", Some(OLD)), "lifted in this run");
}

/// A vault that is made while Mimir runs. Fails if anything that opens goes
/// by an older look (`IsolatedPanes::vouched` not asked in `left_here`,
/// `begins_isolated_on_host` or `speaks`). Nothing else looks in between here.
#[test]
fn a_vault_made_during_the_run_counts_from_the_next_question_on() {
    const PROFILE: &str = "0123456789abcdef0123456789abcdef";
    const ON_HOST: &str = "mimir-01234567-0123456789ab";
    let ask = |which: usize, panes: &IsolatedPanes| match which {
        0 => !panes.left_here(Vec::new()).could_be("pane-3", Some(OLD)),
        1 => !panes.begins_isolated_on_host(PROFILE, ON_HOST),
        _ => panes.speaks(Some(OLD)).1,
    };
    for which in 0..3 {
        let place = tempfile::tempdir().unwrap();
        left_and_changed(place.path(), Some(OLD), lifted);
        let vault = MemorySeals::not_set_up();
        let panes = run(place.path(), &vault);
        assert!(ask(which, &panes), "{which}: no vault");
        vault.unlock();
        assert!(!ask(which, &panes), "{which}: a vault since");
    }
}

/// A run left something unsaid: what ran isolated in it is not known, so any
/// session of its time may have, also where there never was a vault. Fails if
/// `Known::is_unproven` leaves the lost run out, if `left_here` or
/// `begins_isolated_on_host` do not ask it, if `begin_the_record` does not
/// note the run, or if what this run knows itself does not count. How long
/// that holds: `lost_tests.rs`.
#[test]
fn a_session_of_the_time_of_a_run_nobody_knows_everything_of_counts_as_left_isolated() {
    let now_s = crate::record_clock::now_ms() / 1_000;
    let later = Some(Made {
        at: now_s + 1_000,
        id: Some(9),
    });
    for owes in [false, true] {
        let place = tempfile::tempdir().unwrap();
        let vault = MemorySeals::not_set_up();
        let lost = run(place.path(), &vault);
        if owes {
            // It ended in order, but something is owed.
            let store = Store::open(place.path()).unwrap();
            lost.known().withdrawn = pane_records::horizon_of(&store);
            lost.run.ends_in_order();
        } else {
            lost.run.is_killed();
        }
        drop(lost);

        let panes = run(place.path(), &vault);
        assert!(panes.lost_a_run(), "{owes}");
        assert!(!panes.speaks(Some(OLD)).1, "entered isolated");
        assert!(!panes.speaks(None).1, "nobody can say that it came later");
        assert!(panes.speaks(later).1, "made since");
        assert!(panes.begins_isolated_on_host("a profile", "a session"));
        let left = panes.left_here(Vec::new());
        assert!(!left.is_empty());
        assert!(left.could_be("pane-3", Some(OLD)) && left.could_be("pane-3", None));
        assert!(!left.could_be("pane-3", later));
        assert!(!panes.left_here(vec![OLD]).could_be("pane-3", Some(OLD)));
    }
    // Nothing of that where the runs before ended as they should.
    let place = tempfile::tempdir().unwrap();
    let vault = MemorySeals::not_set_up();
    run(place.path(), &vault).ends();
    let panes = run(place.path(), &vault);
    assert!(!panes.lost_a_run() && panes.speaks(Some(OLD)).1);
    assert!(panes.left_here(Vec::new()).is_empty());
}

/// Two runs on one directory: the second isolates a session the first knows
/// nothing of. Fails if the looks go by what the run read at its start
/// (`refresh` taken out of `speaks` or of `left_here`).
#[test]
fn a_run_learns_what_another_isolated_before_it_opens_anything() {
    for looks_for_a_client in [true, false] {
        let place = tempfile::tempdir().unwrap();
        let vault = MemorySeals::not_set_up();
        let one = run(place.path(), &vault);
        let other = run(place.path(), &vault);
        let how = Some(IsolatedHow::User);
        let ids = other.note(3, Some("pane-3".to_owned()), None, how, 1_000);
        assert!(other.write(&ids));
        assert!(other.write(&other.set_made(3, OLD)));
        assert!(!one.begins_isolated(None, "pane-3"), "not read yet");
        if looks_for_a_client {
            assert!(one.left_here(Vec::new()).could_be("pane-3", Some(OLD)));
        } else {
            // The look behind the start of a pane; then the core asks.
            let _ = one.speaks(Some(OLD));
            assert!(one.begins_isolated(None, "pane-3"));
            assert!(one.marked(None).iter().any(|mark| mark.stood));
        }
    }
}

/// Fails if what nobody has looked at yet counts as vouched for
/// (`Known::new`).
#[test]
fn what_nobody_has_looked_at_is_not_vouched_for() {
    assert!(!crate::isolated_panes::known::Known::new().vouched);
    let panes = IsolatedPanes::of(Place::NoPlace);
    assert!(panes.was_vouched(), "looked at by the start");
}
