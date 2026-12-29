//! What the disk alone says of the isolated panes, beside a vault and without
//! one (`super::vouched`; finding M1 of the review of 28 December 2026): the
//! entries carry no seal, so beside a vault they only make things stricter.
//! The whole way with a real tmux is in `tests/closed_sessions.rs`, the rule
//! for a session of this machine in `core/entered_tests.rs`.

use std::path::Path;

use mimir_proto::IsolatedHow;

use super::pane_records::{self, Ended, Made, HORIZON_ID, KIND};
use super::{IsolatedPanes, Place};
use crate::seal::{MemorySeals, Seals};
use crate::store::Store;

const PROFILE: &str = "0123456789abcdef0123456789abcdef";
const ON_HOST: &str = "mimir-01234567-0123456789ab";
const MADE: Made = Made {
    at: 100,
    id: Some(3),
};

/// A later run on this directory, beside a vault nobody has opened or
/// without any.
fn next_run(directory: &Path, has_vault: bool) -> IsolatedPanes {
    let vault = if has_vault {
        MemorySeals::locked()
    } else {
        MemorySeals::not_set_up()
    };
    IsolatedPanes::of(Place::of_directory(Some(directory))).beside(Seals::new(vault))
}

/// How somebody who can write the user's files makes an isolation unsaid.
#[derive(Debug, Clone, Copy)]
enum Forgery {
    Lifted,
    SessionOver,
    Removed,
}

/// A run in which a pane ran isolated in a session on this machine and one on
/// a host, both left so; then what somebody did to the files.
fn left_isolated_and_forged(directory: &Path, forgery: Forgery) {
    let panes = IsolatedPanes::of(Place::of_directory(Some(directory)));
    for (pane, session, profile) in [(3, "pane-3", None), (4, ON_HOST, Some(PROFILE))] {
        let how = Some(IsolatedHow::User);
        let profile = profile.map(str::to_owned);
        let ids = panes.note(pane, Some(session.to_owned()), profile, how, 1_000);
        assert!(panes.write(&ids));
        assert!(panes.write(&panes.set_made(pane, MADE)));
        assert!(panes.write(&panes.gone(pane, 2_000)));
    }
    panes.ends();
    drop(panes);

    let store = Store::open(directory).unwrap();
    let entries = pane_records::read(&store).unwrap();
    assert_eq!(entries.kept.len(), 2);
    for kept in entries.kept {
        let mut entry = kept.entry;
        match forgery {
            Forgery::Lifted => {
                entry.ended = Some(Ended::Lifted);
                entry.lifted_ms = entry.until_ms;
            }
            Forgery::SessionOver => entry.session_over_ms = entry.until_ms,
            Forgery::Removed => {
                let file = directory.join(KIND).join(format!("{}.json", kept.id));
                std::fs::remove_file(file).unwrap();
                continue;
            }
        }
        store.put(KIND, &kept.id, &entry).unwrap();
    }
    if matches!(forgery, Forgery::Removed) {
        let mut horizon = pane_records::horizon_of(&store).expect("whole");
        horizon.entries = 0;
        store.put(KIND, HORIZON_ID, &horizon).unwrap();
    }
}

/// Fails if a session on a host is entered as the disk has it
/// (`begins_isolated_on_host` without the look at `vouched`), if a forged
/// lifting ends an isolation beside a vault (`Word::stands` without it), or
/// if anything changes where there never was a vault.
#[test]
fn beside_a_vault_no_forged_entry_ends_an_isolation_and_without_one_nothing_changes() {
    for forgery in [Forgery::Lifted, Forgery::SessionOver, Forgery::Removed] {
        for has_vault in [true, false] {
            let place = tempfile::tempdir().unwrap();
            left_isolated_and_forged(place.path(), forgery);
            let panes = next_run(place.path(), has_vault);
            let what = format!("{forgery:?}, a vault: {has_vault}");
            assert_eq!(panes.why_begun_anew(), None, "unnoticed: {what}");
            let (since, vouched) = panes.speaks(Some(MADE));
            assert_eq!((since.is_some(), vouched), (!has_vault, !has_vault));
            assert_eq!(
                panes.begins_isolated_on_host(PROFILE, ON_HOST),
                has_vault,
                "{what}"
            );
            // On this machine the rule needs that this run said nothing of
            // the session itself.
            assert!(!panes.spoke_of("pane-3", Some(MADE)), "{what}");
            if let Forgery::Lifted = forgery {
                for profile in [None, Some(PROFILE)] {
                    let marked = panes.marked(profile);
                    assert_eq!(marked.len(), 1, "{what}");
                    assert_eq!(marked[0].stood, has_vault, "{what}");
                }
            }
        }
    }
}

/// Fails if what this run noted itself no longer counts beside a vault: the
/// user could not lift anything for longer than its pane is open.
#[test]
fn beside_a_vault_a_lifting_of_this_run_counts_in_this_run_and_not_in_the_next() {
    let place = tempfile::tempdir().unwrap();
    left_isolated_and_forged(place.path(), Forgery::Removed);
    let panes = next_run(place.path(), true);
    for (pane, session, profile) in [(7, "pane-3", None), (8, ON_HOST, Some(PROFILE))] {
        let note = |how: Option<IsolatedHow>, now_ms: u64| {
            let profile = profile.map(str::to_owned);
            let ids = panes.note(pane, Some(session.to_owned()), profile, how, now_ms);
            assert!(panes.write(&ids));
        };
        note(Some(IsolatedHow::Carried), 3_000);
        assert!(panes.write(&panes.set_made(pane, MADE)));
        note(None, 4_000);
        let _ = panes.gone(pane, 5_000);
    }
    assert!(!panes.begins_isolated_on_host(PROFILE, ON_HOST));
    assert!(panes.spoke_of("pane-3", Some(MADE)));
    assert!(panes.spoke_of("pane-9", Some(MADE)), "renamed since");
    assert!(panes.marked(None).iter().all(|mark| !mark.stood));
    // By its name alone nobody can say that it is that session.
    assert!(!panes.spoke_of("pane-3", None));
    let another = Made {
        at: 100,
        id: Some(9),
    };
    assert!(!panes.spoke_of("pane-3", Some(another)));
    panes.ends();
    drop(panes);

    let next = next_run(place.path(), true);
    assert!(next.begins_isolated_on_host(PROFILE, ON_HOST));
    assert!(!next.spoke_of("pane-3", Some(MADE)));
    assert!(next.marked(None).iter().all(|mark| mark.stood));
}

/// Fails if a session this run made on a host is entered isolated when its
/// pane comes back: nothing of before is in it.
#[test]
fn a_session_this_run_made_on_a_host_is_none_of_before() {
    let place = tempfile::tempdir().unwrap();
    let panes = next_run(place.path(), true);
    assert!(panes.begins_isolated_on_host(PROFILE, ON_HOST));
    panes.made_on_host(ON_HOST);
    assert!(!panes.begins_isolated_on_host(PROFILE, ON_HOST));
    // A core that never kept a record misses none.
    let without = IsolatedPanes::of(Place::NoPlace).beside(Seals::new(MemorySeals::locked()));
    assert!(!without.begins_isolated_on_host(PROFILE, ON_HOST));
}
