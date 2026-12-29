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

/// Fails if a lifting or the end of a session that only the disk says lets
/// the agent of that session in beside a vault (`unsealed` left empty, or
/// `Known::read` passing over an entry whose session is over), or if anything
/// changes without a vault.
#[test]
fn beside_a_vault_the_disk_alone_frees_no_session_that_was_left_isolated() {
    type Change = fn(&mut PaneEntry);
    for (what, change) in [("lifted", lifted as Change), ("over", over as Change)] {
        for (vault, counts) in [
            (MemorySeals::locked(), true),
            (MemorySeals::not_set_up(), false),
        ] {
            let place = tempfile::tempdir().unwrap();
            left_and_changed(place.path(), Some(OLD), change);
            let left = run(place.path(), &vault).left_here(Vec::new());
            assert_eq!(left.could_be("pane-3", Some(OLD)), counts, "{what}");
            assert_eq!(left.could_be("pane-9", Some(OLD)), counts, "renamed");
            assert_eq!(left.is_empty(), !counts, "{what}");
            // A new session under the old name is another one.
            assert!(!left.could_be("pane-3", Some(NEW)), "{what}");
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

/// An entry without a time finds its session by the name. Fails if a session
/// this run made itself under that name counts as it (`known_here`).
#[test]
fn an_entry_without_a_time_counts_by_its_name_and_not_for_a_session_of_this_run() {
    let place = tempfile::tempdir().unwrap();
    left_and_changed(place.path(), None, over);
    let panes = run(place.path(), &MemorySeals::locked());
    let left = panes.left_here(vec![NEW]);
    assert!(left.could_be("pane-3", Some(OLD)));
    assert!(!left.could_be("pane-3", Some(NEW)), "made in this run");
    assert!(!left.could_be("pane-5", Some(OLD)));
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
        _ => panes.speaks().1,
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

/// Fails if what nobody has looked at yet counts as vouched for
/// (`Known::new`).
#[test]
fn what_nobody_has_looked_at_is_not_vouched_for() {
    assert!(!super::Known::new().vouched);
    let panes = IsolatedPanes::of(Place::NoPlace);
    assert!(panes.was_vouched(), "looked at by the start");
}
