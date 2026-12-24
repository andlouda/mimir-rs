//! What of the earlier sessions of an agent is kept from clients of the
//! control interface (`docs/SPEC.md`, "Isolierte Panes und frühere
//! Sitzungen"): every session of a machine on which a pane was isolated in
//! this run or is kept from clients now; that the list is whole or empty,
//! so that nothing in it counts what is kept (finding RS-10 of the review);
//! and which answers of the window are not passed on.
//!
//! The window behind the gate is a small one that remembers what it was
//! asked (`support/session_window.rs`). Above each test stands the line of
//! the program to revert to see it fail.

use std::collections::BTreeSet;

use mimir_core::access::Carried;
use mimir_proto::control::{AgentSessionInfo, RefusalCode, ServerMessage, THIS_MACHINE};
use mimir_proto::MAX_PAST_SESSIONS;

#[path = "support/session_window.rs"]
mod window;
use window::{
    call, code_of, info, list, listing, setup, Setup, ALL, ID, OPENED, OTHER_PROJECT, PROFILE,
    PROJECT, SESSION, SHOWN_SESSION,
};

/// The id of another profile.
const OTHER_PROFILE: &str = "fedcba9876543210fedcba9876543210";

/// What a client is told of a machine whose sessions are kept from it: the
/// answer of a machine that has none.
fn none() -> ServerMessage {
    ServerMessage::AgentSessions {
        id: ID,
        connected: true,
        readable: true,
        sessions: Vec::new(),
        more: 0,
    }
}

/// The list as the window gives it, passed on whole.
fn whole(sessions: Vec<AgentSessionInfo>) -> ServerMessage {
    ServerMessage::AgentSessions {
        id: ID,
        connected: true,
        readable: true,
        sessions,
        more: 3,
    }
}

/// Two sessions that no pane shows.
fn unshown() -> Vec<AgentSessionInfo> {
    vec![
        info(PROJECT, SESSION, None),
        info(OTHER_PROJECT, SHOWN_SESSION, None),
    ]
}

/// A gate whose window lists two sessions no pane shows, on every machine.
fn with_unshown() -> Setup {
    let setup = setup(ALL);
    setup.window.lists(Ok(listing(unshown())));
    setup
}

// Fails if the arm for `Expected::AgentSessions` in `Gate::perform`
// (`src/access.rs`) passes the list on as the window gave it instead of
// through `told_sessions`, or if `told_sessions` in
// `src/access/past_sessions.rs` no longer looks at `shown_by_kept`.
#[tokio::test]
async fn the_list_is_whole_until_a_pane_is_isolated_and_then_empty() {
    let setup = setup(ALL);

    // Before: both sessions, with the pane that shows one of them.
    let before = call(&setup, list(THIS_MACHINE)).await;
    assert_eq!(
        before,
        whole(vec![
            info(PROJECT, SESSION, None),
            info(OTHER_PROJECT, SHOWN_SESSION, Some(2)),
        ])
    );

    setup.gate.set_isolated(2, true);

    // Not one of them, not even the one in another directory, and the
    // answer is that of a machine without sessions.
    assert_eq!(call(&setup, list(THIS_MACHINE)).await, none());
    // The window says a pane kept from clients shows a session of the
    // list of a host: that list is empty too, wherever the gate takes the
    // pane to be.
    assert_eq!(call(&setup, list(PROFILE)).await, none());
}

// Fails if `state.once_isolated.insert(*pane)` is taken out of
// `Gate::begin` in `src/access.rs`, or if `keeps_all` in
// `src/access/past_sessions.rs` no longer looks at `once`: a pane that was
// isolated and is released or closed would hide nothing.
#[tokio::test]
async fn a_pane_that_was_isolated_keeps_the_sessions_of_its_machine_for_the_run() {
    // Released.
    let setup = with_unshown();
    setup.gate.set_isolated(2, true);
    setup.gate.set_isolated(2, false);
    assert_eq!(call(&setup, list(THIS_MACHINE)).await, none());

    // Closed while isolated, and closed after it was released.
    for release_first in [false, true] {
        let setup = with_unshown();
        setup.gate.set_isolated(2, true);
        if release_first {
            setup.gate.set_isolated(2, false);
        }
        setup.gate.forget_pane(2);
        assert_eq!(
            call(&setup, list(THIS_MACHINE)).await,
            none(),
            "{release_first}"
        );
        // It was a pane of this machine: a host keeps its list.
        assert_eq!(call(&setup, list(PROFILE)).await, whole(unshown()));
    }

    // Without any isolation the list is the window's.
    let setup = with_unshown();
    assert_eq!(call(&setup, list(THIS_MACHINE)).await, whole(unshown()));
}

// Fails if `Gate::forget_in` in `src/access.rs` no longer keeps the
// profile of a pane that was isolated (`state.once_profiles.insert`), or if
// `told_sessions` reads the place of a pane from the panes that are open
// alone: the sessions of a host would come back when its isolated pane is
// closed, or go to this machine's account.
#[tokio::test]
async fn an_isolated_pane_on_a_host_keeps_the_sessions_of_that_host_and_no_other() {
    // The profile is told before the isolation, and after it.
    for profile_first in [true, false] {
        let setup = with_unshown();
        if profile_first {
            setup.gate.set_pane_profile(3, PROFILE.to_owned());
            setup.gate.set_isolated(3, true);
        } else {
            setup.gate.set_isolated(3, true);
            setup.gate.set_pane_profile(3, PROFILE.to_owned());
        }
        for closed in [false, true] {
            if closed {
                setup.gate.forget_pane(3);
            }
            let way = format!("profile first {profile_first}, closed {closed}");
            assert_eq!(call(&setup, list(PROFILE)).await, none(), "{way}");
            assert_eq!(
                call(&setup, list(OTHER_PROFILE)).await,
                whole(unshown()),
                "{way}"
            );
            assert_eq!(
                call(&setup, list(THIS_MACHINE)).await,
                whole(unshown()),
                "{way}"
            );
        }
    }
}

// Fails if the arm `None if agents.remote.contains(&pane) => Place::Unknown`
// is taken out of `told_sessions`: an isolated pane on a host nobody named
// would count for this machine alone.
#[tokio::test]
async fn an_isolated_pane_on_a_host_nobody_named_keeps_the_sessions_of_every_machine() {
    let setup = with_unshown();
    let remote: BTreeSet<u64> = [3].into_iter().collect();
    setup.gate.set_agents(Vec::new(), remote);
    setup.gate.set_isolated(3, true);

    for profile in [THIS_MACHINE, PROFILE, OTHER_PROFILE] {
        assert_eq!(call(&setup, list(profile)).await, none(), "{profile}");
    }
}

// Finding RS-10. Fails if `told_sessions` takes single sessions out of the
// list again (filter instead of whole or none), or hands `more` on where
// it empties the list: 200 minus the length, or `more`, would count what
// is kept from a client.
#[tokio::test]
async fn two_worlds_that_differ_in_how_much_is_kept_give_the_same_answer() {
    let world = |kept: usize, more: u32| async move {
        let setup = setup(ALL);
        // A full list: `kept` sessions shown by the isolated pane 2, the
        // rest by nobody.
        let sessions: Vec<AgentSessionInfo> = (0..MAX_PAST_SESSIONS)
            .map(|number| {
                let id = format!("00000000-0000-4000-8000-{number:012}");
                info(PROJECT, &id, (number < kept).then_some(2))
            })
            .collect();
        setup.window.lists(Ok(Carried::AgentSessions {
            connected: true,
            readable: true,
            sessions,
            more,
        }));
        setup.gate.set_isolated(2, true);
        // As it goes over the wire: that is all a client has.
        serde_json::to_string(&call(&setup, list(THIS_MACHINE)).await).unwrap()
    };

    let one = world(1, 0).await;
    assert_eq!(one, serde_json::to_string(&none()).unwrap());
    for (kept, more) in [(2, 0), (50, 7), (MAX_PAST_SESSIONS, 1000), (0, 5)] {
        assert_eq!(world(kept, more).await, one, "{kept} kept, {more} more");
    }
}

// Fails if the guard `sessions_fit` is taken from the arm for
// `Expected::AgentSessions` in `Gate::perform`, or if that arm takes
// another answer of the window for a list.
#[tokio::test]
async fn an_answer_of_the_window_that_is_no_list_in_form_reaches_no_client() {
    let not_lists = [
        // What the window would say if it had resumed a session.
        Carried::Resumed {
            pane: OPENED,
            typed: true,
            was_open: false,
        },
        Carried::Opened { pane: OPENED },
        Carried::Done,
        // Names that are no project and no id.
        listing(vec![info("../../etc", SESSION, None)]),
        listing(vec![info(PROJECT, "0b7d1c9e;reboot", None)]),
        listing(vec![
            info(PROJECT, SESSION, None);
            MAX_PAST_SESSIONS + 1
        ]),
    ];
    for answer in not_lists {
        let setup = setup(ALL);
        setup.window.lists(Ok(answer.clone()));
        let told = call(&setup, list(THIS_MACHINE)).await;
        assert_eq!(code_of(&told), RefusalCode::Busy, "{answer:?}");
        let wire = serde_json::to_string(&told).unwrap();
        assert!(!wire.contains("reboot") && !wire.contains("../"), "{wire}");
    }
}
