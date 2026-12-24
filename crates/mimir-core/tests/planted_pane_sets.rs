//! A choice of sets for a pane that nobody made in the window (`docs/SPEC.md`,
//! "Bestätigen sagt, was es einschaltet"; findings L1 and L2 of the review of
//! 24 December 2026 of what had landed).

mod takings;

use mimir_core::access::SealedKind;
use mimir_core::sets::{PANE_SETS_KIND, REVIEW, SET_KIND};
use serde_json::json;

use takings::{set_is_on, words, Setup, Vault, MADE, PLANTED, SESSION};

/// Finding L1: such an entry was listed with the name of the session alone,
/// "the sets are off until you confirm them", and one yes switched a set on
/// that never was. The log said only that something was confirmed.
///
/// Fails if `unconfirmed_sets` does not say which sets, if `Gate::confirm`
/// seals without an entry `approval_set_on` for each, or if it does so for a
/// session no pane shows only where a pane is known.
#[test]
fn a_planted_choice_names_what_it_switches_on_and_the_yes_is_in_the_log() {
    for shown in [true, false] {
        let setup = Setup::new(Vault::Open);
        let gate = setup.start();
        let set = gate.add_set("deploy").expect("a set");
        assert!(gate.add_set_rule(&set, &words("git diff")));
        let gone = "cc11cc11cc11cc11cc11cc11cc11cc11";
        let session = if shown { SESSION } else { "pane-9" };
        setup.plant(
            PANE_SETS_KIND,
            PLANTED,
            &json!({
                "profile": null,
                "session": session,
                "created": MADE,
                "sets": [&set, REVIEW, gone],
            }),
        );
        assert!(!set_is_on(&gate, 1, &set));

        let listed = gate.unconfirmed();
        let entry = listed
            .iter()
            .find(|entry| entry.kind == SealedKind::PaneSets)
            .expect("listed");
        let on = entry.switches_on.as_ref().expect("what it switches on");
        assert_eq!(on.host, None, "this machine");
        let mut names = on.sets.clone();
        names.sort();
        let mut expected = vec![
            (set.clone(), Some("deploy".to_owned())),
            (REVIEW.to_owned(), None),
            (gone.to_owned(), None),
        ];
        expected.sort();
        assert_eq!(names, expected);

        let before = setup.said().len();
        assert!(gate.confirm(entry));
        let said = setup.said()[before..].to_vec();
        let count = said.iter().filter(|said| **said == "approval_set_on");
        assert_eq!(count.count(), 3, "{said:?}");
        assert_eq!(set_is_on(&gate, 1, &set), shown);
        assert_eq!(setup.live(SET_KIND).len(), 1);
    }
}

/// Finding L2: a pane that was isolated before its session was known kept
/// the sets of its profile, or a choice that stood from before, for the
/// moment the isolation ends. Isolating takes them away for good, as it does
/// with the switch of simple commands.
///
/// Fails if `Gate::settle_pane_sets` does not ask whether the pane is
/// isolated.
#[test]
fn an_isolation_that_came_before_the_session_takes_the_sets_away_all_the_same() {
    use mimir_core::access::{PaneSession, UserChange};

    for vault in [Vault::Open, Vault::Absent] {
        let mut setup = Setup::new(vault);
        let gate = setup.start();
        let set = gate.add_set("deploy").expect("a set");
        assert!(gate.add_set_rule(&set, &words("git diff")));
        assert!(gate.set_pane_set(1, &set, true));
        drop(gate);

        // The pane comes back isolated in the next run, before the window
        // knows its session.
        let gate = setup.restart_without_session();
        let isolated = |isolated| UserChange::Isolated { pane: 1, isolated };
        let _ = gate.finish(gate.begin(isolated(true)));
        gate.set_pane_session(
            1,
            PaneSession {
                profile: None,
                session: SESSION.to_owned(),
                created: MADE,
            },
        );
        let _ = gate.finish(gate.begin(isolated(false)));
        assert!(!set_is_on(&gate, 1, &set), "{vault:?}: it came back");
    }
}
