//! What the user restricted, and what ends it (`docs/SPEC.md`, "Eine
//! Einschränkung endet nur durch deinen Klick"; decision 18 of 25 December
//! 2026, findings N1, N2, N4, H1, H3, M1 and M5 of the review of that day).
//!
//! Every sequence ends with a whole restart: what holds then is what counts.

mod takings;

use std::os::unix::fs::PermissionsExt;
use std::sync::mpsc::channel;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use mimir_core::access::{Gate, PaneSession, PaneSite, SealedKind, UserChange};
use mimir_core::seal::{INDEX_NAME, PROFILE_KIND};
use mimir_core::sets::{PANE_SETS_KIND, REVIEW};
use mimir_core::store::Store;
use mimir_proto::control::Level;
use mimir_proto::ssh::{SshProfile, SshPurpose};
use serde_json::json;

use takings::{set_is_on, Setup, Vault, EVERY_VAULT, MADE, PLANTED};

const PROFILE: &str = "aa11aa11aa11aa11aa11aa11aa11aa11";
const HOST_SESSION: &str = "mimir-work";

/// A profile of an agent host whose panes have the set that comes with Mimir.
fn agent_host(setup: &Setup) {
    let profile = SshProfile {
        id: PROFILE.to_owned(),
        host: "10.0.0.5".to_owned(),
        user: "dev".to_owned(),
        purpose: Some(SshPurpose::AgentHost),
        agent_host: true,
        approval_sets: vec![REVIEW.to_owned()],
        ..SshProfile::default()
    };
    setup.store.put(PROFILE_KIND, PROFILE, &profile).unwrap();
    // As the window saves it: with its seal, or as the user's word without
    // a vault.
    let content = serde_json::to_value(&profile).unwrap();
    assert!(setup.seals.seal_written(PROFILE_KIND, PROFILE, &content));
}

/// Pane `pane` shows this session on the host, as the window reports it.
fn show_on_host(gate: &Gate, pane: u64, session: &str) {
    gate.set_pane_profile(pane, PROFILE.to_owned());
    gate.set_pane_session(
        pane,
        PaneSession {
            profile: Some(PROFILE.to_owned()),
            session: session.to_owned(),
            created: MADE,
        },
    );
}

fn show_here(gate: &Gate, pane: u64, session: &str) {
    gate.set_pane_session(
        pane,
        PaneSession {
            profile: None,
            session: session.to_owned(),
            created: MADE,
        },
    );
}

/// The window lets a pane go whose session runs on: what it does for
/// `detach_pane` of a client and for a click of the user's alike.
fn let_go(gate: &Gate, pane: u64, profile: Option<&str>, session: &str) {
    gate.forget_pane(pane);
    gate.end_switch(pane, profile, session);
}

/// Finding H3: "B on", then "A off" while the older choice is on its way
/// out. The click met two choices, did nothing on the disk, and A was on
/// again after the next start.
///
/// The second click comes from another thread at the very moment both
/// entries stand: the store asks for the time before it writes the mark of
/// a deletion. Either it gets through there and then (what was wrong), or it
/// waits for its turn; the write goes on in both cases.
///
/// Fails if `Gate::write_pane_sets` ends the older choice outside
/// `Gate::gives`.
#[test]
fn two_clicks_on_then_off_keep_the_off_after_a_restart() {
    type Hook = Box<dyn FnOnce() + Send>;
    for vault in [Vault::Open, Vault::Absent] {
        let mut setup = Setup::new(vault);
        let hook: Arc<Mutex<Option<Hook>>> = Arc::default();
        let looks = Store::open(setup.directory.path()).unwrap();
        let armed = hook.clone();
        let store = Store::open_with_clock(setup.directory.path(), move || {
            if live_choices(&looks) > 1 {
                let click = armed.lock().unwrap().take();
                if let Some(click) = click {
                    click();
                }
            }
            1_000_000
        });
        setup.store = Arc::new(store.unwrap());
        let gate = Arc::new(setup.start());
        let a = gate.add_set(gate.clicked(), "A").expect("a set");
        let b = gate.add_set(gate.clicked(), "B").expect("a set");
        assert!(gate.set_pane_set_unticketed(1, &a, true));

        let clicks: Arc<Mutex<Option<thread::JoinHandle<()>>>> = Arc::default();
        let (second, off, joins) = (gate.clone(), a.clone(), clicks.clone());
        *hook.lock().unwrap() = Some(Box::new(move || {
            let (done, waits) = channel();
            *joins.lock().unwrap() = Some(thread::spawn(move || {
                let begun = second.begin_unticketed(UserChange::PaneSet {
                    pane: 1,
                    set: off,
                    on: false,
                });
                let _ = done.send(());
                second.finish(begun);
            }));
            let _ = waits.recv_timeout(Duration::from_millis(500));
        }));
        gate.set_pane_set_unticketed(1, &b, true);
        let click = clicks.lock().unwrap().take();
        click.expect("the second click came").join().unwrap();

        assert!(!set_is_on(&gate, 1, &a), "{vault:?}: in this run");
        let gate = setup.restart_whole();
        show_here(&gate, 1, takings::SESSION);
        assert!(!set_is_on(&gate, 1, &a), "{vault:?}: after the start");
        assert!(set_is_on(&gate, 1, &b), "{vault:?}: B was not taken");
        assert_eq!(setup.live(PANE_SETS_KIND).len(), 1, "{vault:?}");
    }
}

fn live_choices(store: &Store) -> usize {
    use mimir_core::store::testing::RawStore;
    store
        .raw_list::<serde_json::Value>(PANE_SETS_KIND)
        .map_or(0, |listing| listing.live().count())
}

/// Finding N1 (decision 18): a client detaches a pane, which is not asked
/// about, and opens its session again. The highest level and the set the
/// user switched off were gone with the pane. What gave ends with it still.
///
/// Fails if `Gate::end_switch` ends levels, or ends a choice of sets instead
/// of what it gives.
#[test]
fn a_session_let_go_and_opened_again_has_the_same_limits_and_none_of_the_grants() {
    for vault in EVERY_VAULT {
        let mut setup = Setup::new(vault);
        agent_host(&setup);
        let gate = setup.start_without_session();
        show_on_host(&gate, 2, HOST_SESSION);
        show_on_host(&gate, 3, "mimir-other");
        show_here(&gate, 1, takings::SESSION);
        let own = gate.add_set(gate.clicked(), "own").expect("a set");
        assert!(gate.set_simple_commands_unticketed(1, PaneSite::Local, true));
        assert!(gate.set_pane_set_unticketed(1, &own, true));
        assert!(gate.set_pane_level_unticketed(1, Level::Write));
        assert!(gate.set_pane_level_unticketed(2, Level::Navigate));
        // The set of the profile off, one of the user's on.
        assert!(set_is_on(&gate, 2, REVIEW), "{vault:?}: by its profile");
        assert!(gate.set_pane_set_unticketed(2, &own, true));
        assert!(!gate.set_pane_set_unticketed(2, REVIEW, false));
        // And one where the set of the profile stays on beside it.
        assert!(gate.set_pane_set_unticketed(3, &own, true));
        setup.lock_if_locked();

        let_go(&gate, 1, None, takings::SESSION);
        let_go(&gate, 2, Some(PROFILE), HOST_SESSION);
        let_go(&gate, 3, Some(PROFILE), "mimir-other");

        let holds = |gate: &Gate, when: &str| {
            assert_eq!(gate.pane_level(11), Level::Write, "{vault:?}, {when}");
            assert_eq!(gate.pane_level(12), Level::Navigate, "{vault:?}, {when}");
            assert!(!set_is_on(gate, 12, REVIEW), "{vault:?}, {when}: was off");
            for pane in [11, 12, 13] {
                assert!(!set_is_on(gate, pane, &own), "{vault:?}, {when}, {pane}");
            }
            assert!(!gate.simple_commands_unasked(11), "{vault:?}, {when}");
        };
        let show_again = |gate: &Gate| {
            show_here(gate, 11, takings::SESSION);
            show_on_host(gate, 12, HOST_SESSION);
            show_on_host(gate, 13, "mimir-other");
        };
        show_again(&gate);
        holds(&gate, "opened again");
        setup.open_again();
        gate.settle_seals();
        holds(&gate, "the vault open");
        // The set of the profile was never switched off there. With the
        // vault locked nobody could tell, and nothing is on.
        assert_eq!(
            set_is_on(&gate, 13, REVIEW),
            vault != Vault::Locked,
            "{vault:?}"
        );
        let gate = setup.restart_whole();
        show_again(&gate);
        holds(&gate, "after a start");
    }
}

/// A choice changed outside the window: what stays when its pane goes must
/// not take the place of what the seal keeps.
///
/// Fails if the choice of a pane that goes is written with what an unsealed
/// entry says.
#[test]
fn a_changed_choice_gives_nothing_when_its_pane_goes() {
    let mut setup = Setup::new(Vault::Open);
    agent_host(&setup);
    let gate = setup.start_without_session();
    show_on_host(&gate, 2, HOST_SESSION);
    assert!(!gate.set_pane_set_unticketed(2, REVIEW, false));
    let id = setup.live(PANE_SETS_KIND).remove(0);
    let mut said = setup.on_disk(PANE_SETS_KIND, &id).unwrap();
    // More than the profile switches on, so that something of it would go.
    said["sets"] = json!([PLANTED, REVIEW]);
    setup.plant(PANE_SETS_KIND, &id, &said);

    let_go(&gate, 2, Some(PROFILE), HOST_SESSION);
    setup.store.delete(PANE_SETS_KIND, &id).unwrap();

    let gate = setup.restart_whole();
    show_on_host(&gate, 2, HOST_SESSION);
    assert!(!set_is_on(&gate, 2, REVIEW));
}

/// Findings H1 and N2: a session on a host whose own entry could not be
/// written, or was removed, was "gone" at the next start, and with it its
/// limits. One other session in the list was enough.
///
/// Fails if `Gate::end_gone_switches` ends levels or choices of sessions on
/// hosts.
#[test]
fn a_session_that_was_not_written_down_keeps_its_limits() {
    for vault in EVERY_VAULT {
        let mut setup = Setup::new(vault);
        agent_host(&setup);
        let gate = setup.start_without_session();
        show_on_host(&gate, 2, HOST_SESSION);
        show_here(&gate, 1, "pane-gone");
        assert!(gate.set_pane_level_unticketed(1, Level::Read));
        assert!(gate.set_pane_level_unticketed(2, Level::Read));
        assert!(!gate.set_pane_set_unticketed(2, REVIEW, false));
        setup.lock_if_locked();

        // The start: the list names another session of that host only.
        let gate = setup.restart_whole();
        let listed = [(PROFILE.to_owned(), "mimir-other".to_owned())];
        gate.end_gone_switches(Some(&["pane-3".to_owned()]), Some(&listed));
        setup.open_again();
        gate.settle_seals();

        let gate = setup.restart_whole();
        show_on_host(&gate, 2, HOST_SESSION);
        show_here(&gate, 1, "pane-gone");
        assert_eq!(gate.pane_level(2), Level::Read, "{vault:?}");
        assert!(!set_is_on(&gate, 2, REVIEW), "{vault:?}");
        // On this machine tmux itself gave the list.
        assert_eq!(gate.pane_level(1), Level::Run, "{vault:?}");
    }
}

/// Finding M1, first half: the store takes no entry while the user switches
/// a set off. It was off in this run and on again after the next start.
///
/// Fails if `Gate::lower_pane_sets` does not seal an empty choice where the
/// entry cannot be written.
#[test]
fn an_off_click_the_store_refuses_holds_after_a_restart() {
    for chosen_before in [true, false] {
        let mut setup = Setup::new(Vault::Open);
        agent_host(&setup);
        let gate = setup.start_without_session();
        show_on_host(&gate, 2, HOST_SESSION);
        let own = gate.add_set(gate.clicked(), "own").expect("a set");
        if chosen_before {
            assert!(gate.set_pane_set_unticketed(2, &own, true));
        } else {
            // The directory of the kind has to be there to be shut.
            show_here(&gate, 1, takings::SESSION);
            assert!(gate.set_pane_set_unticketed(1, &own, true));
        }
        let kind = setup.directory.path().join(PANE_SETS_KIND);
        let mode = |bits| {
            std::fs::set_permissions(&kind, std::fs::Permissions::from_mode(bits)).unwrap();
        };
        mode(0o500);
        gate.set_pane_set_unticketed(2, REVIEW, false);
        assert!(!set_is_on(&gate, 2, REVIEW), "in this run");
        mode(0o700);

        let gate = setup.restart_whole();
        show_on_host(&gate, 2, HOST_SESSION);
        assert!(!set_is_on(&gate, 2, REVIEW), "before: {chosen_before}");
        // Nobody is locked out: the next choice holds.
        assert!(gate.set_pane_set_unticketed(2, &own, true));
        let gate = setup.restart_whole();
        show_on_host(&gate, 2, HOST_SESSION);
        assert!(set_is_on(&gate, 2, &own));
        assert!(!set_is_on(&gate, 2, REVIEW));
    }
}

/// A choice the vault does not seal changes nothing: the one before stays,
/// with its seal.
///
/// Fails if `Gate::write_pane_sets` ends the older choice although the new
/// one has no seal, or leaves the new one behind.
#[test]
fn a_choice_without_its_seal_leaves_the_one_before() {
    let mut setup = Setup::new(Vault::Open);
    agent_host(&setup);
    let gate = setup.start_without_session();
    show_on_host(&gate, 2, HOST_SESSION);
    let own = gate.add_set(gate.clicked(), "own").expect("a set");
    assert!(!gate.set_pane_set_unticketed(2, REVIEW, false));

    setup.place.set_refuse_writes(true);
    assert!(!gate.set_pane_set_unticketed(2, &own, true));
    setup.place.set_refuse_writes(false);

    assert_eq!(setup.live(PANE_SETS_KIND).len(), 1);
    let gate = setup.restart_whole();
    show_on_host(&gate, 2, HOST_SESSION);
    assert!(!set_is_on(&gate, 2, &own));
    // Also once the entries are gone: the seal of the older one keeps it.
    for id in setup.live(PANE_SETS_KIND) {
        setup.store.delete(PANE_SETS_KIND, &id).unwrap();
    }
    assert!(!set_is_on(&gate, 2, REVIEW));
}

/// A set was switched off while the vault was locked, and somebody put the old
/// choice back, whose seal still stands: the register alone holds it off. The
/// user switches it on, which writes the seal of the choice first and the
/// register last, and the vault takes neither of the two, or only the
/// first. Fails if `Gate::write_pane_sets` lifts the register before the
/// choice has its seal, or leaves that seal in force where the register was not
/// lifted: the set is on then, although the click said that it is not.
#[test]
fn a_set_whose_choice_gets_no_seal_stays_off_in_the_register() {
    for sealed in [false, true] {
        let mut setup = Setup::new(Vault::Open);
        let gate = setup.start();
        gate.settle_seals();
        let own = gate.add_set(gate.clicked(), "own").expect("a set");
        assert!(gate.set_pane_set_unticketed(1, &own, true));
        let id = setup.live(PANE_SETS_KIND).remove(0);
        let old = setup.on_disk(PANE_SETS_KIND, &id).unwrap();
        setup.place.lock();
        gate.set_pane_set_unticketed(1, &own, false);
        drop(gate);
        let gate = setup.restart_whole();
        show_here(&gate, 1, takings::SESSION);
        setup.plant(PANE_SETS_KIND, &id, &old);
        setup.place.unlock();
        gate.settle_seals();
        assert!(!set_is_on(&gate, 1, &own), "by the register");

        let place = setup.place.clone();
        let refuse = move || place.set_refuse_writes(true);
        if sealed {
            setup.place.after_put(INDEX_NAME, refuse);
        } else {
            refuse();
        }
        assert!(!gate.set_pane_set_unticketed(1, &own, true), "{sealed}");
        assert!(!set_is_on(&gate, 1, &own), "{sealed}: in this run");
        setup.place.set_refuse_writes(false);
        let gate = setup.restart_whole();
        show_here(&gate, 1, takings::SESSION);
        assert!(!set_is_on(&gate, 1, &own), "{sealed}: after a start");
        // The next yes, taken whole, is one.
        assert!(gate.set_pane_set_unticketed(1, &own, true), "{sealed}");
        assert!(set_is_on(&gate, 1, &own), "{sealed}");
    }
}

/// Finding N4: a second entry for the session, put there by somebody else,
/// had the click do nothing. With that entry gone the sets were on again.
///
/// Fails if `Gate::lower_pane_sets` leaves two choices for a session as they
/// are.
#[test]
fn a_planted_second_choice_does_not_disarm_the_click() {
    for vault in EVERY_VAULT {
        for isolated in [true, false] {
            let mut setup = Setup::new(vault);
            agent_host(&setup);
            let gate = setup.start_without_session();
            show_on_host(&gate, 2, HOST_SESSION);
            let own = gate.add_set(gate.clicked(), "own").expect("a set");
            assert!(gate.set_pane_set_unticketed(2, &own, true));
            let id = setup.live(PANE_SETS_KIND).remove(0);
            let said = setup.on_disk(PANE_SETS_KIND, &id).unwrap();
            setup.plant(PANE_SETS_KIND, PLANTED, &said);
            setup.lock_if_locked();

            if isolated {
                gate.set_isolated_unticketed(2, true);
                gate.set_isolated_unticketed(2, false);
            } else {
                gate.set_pane_set_unticketed(2, &own, false);
                gate.set_pane_set_unticketed(2, REVIEW, false);
            }
            let _ = setup.store.delete(PANE_SETS_KIND, PLANTED);
            setup.open_again();
            gate.settle_seals();

            let gate = setup.restart_whole();
            show_on_host(&gate, 2, HOST_SESSION);
            for set in [REVIEW, own.as_str()] {
                assert!(!set_is_on(&gate, 2, set), "{vault:?}, {isolated}, {set}");
            }
        }
    }
}

/// Finding M5: an entry that does not say whose choice it holds switched
/// every set off in every pane, was listed nowhere, and nothing in the
/// window took it away.
///
/// Fails if `unconfirmed_sets` leaves out what does not read, if it can be
/// confirmed, or if taking it away goes past a later no of the user's
/// (`Gate::gives`).
#[test]
fn a_malformed_choice_can_be_taken_away_in_the_window() {
    for vault in [Vault::Open, Vault::Absent] {
        for damaged in [true, false] {
            let mut setup = Setup::new(vault);
            let gate = setup.start();
            let own = gate.add_set(gate.clicked(), "own").expect("a set");
            assert!(gate.set_pane_set_unticketed(1, &own, true));
            setup.plant(PANE_SETS_KIND, PLANTED, &json!({}));
            if damaged {
                let file = setup.directory.path().join(PANE_SETS_KIND);
                std::fs::write(file.join(format!("{PLANTED}.json")), b"{ no entry").unwrap();
            }
            assert!(!set_is_on(&gate, 1, &own), "it could be anybody's");

            let listed: Vec<_> = gate
                .unconfirmed()
                .into_iter()
                .filter(|entry| entry.kind == SealedKind::PaneSetsUnread)
                .collect();
            assert_eq!(listed.len(), 1, "{vault:?}, {damaged}");
            assert!(!listed[0].may_be_confirmed());
            assert!(!gate.confirm(gate.clicked(), &listed[0]));
            assert!(
                !setup.said().contains(&"seal_confirmed"),
                "nor said in the log"
            );
            // It gives: not after a later no of the user's.
            let older = gate.clicked();
            assert!(gate.add_rule(&mimir_core::access::Allows::Tool("focus_pane".to_owned())));
            let rule = gate.rules()[0].id.clone();
            gate.remove_rule(&rule);
            assert!(!gate.discard(older, &listed[0]));
            assert!(!set_is_on(&gate, 1, &own));

            assert!(gate.discard(gate.clicked_away(&listed[0]), &listed[0]));
            assert!(set_is_on(&gate, 1, &own), "{vault:?}, {damaged}");
            let gate = setup.restart_whole();
            show_here(&gate, 1, takings::SESSION);
            assert!(set_is_on(&gate, 1, &own), "{vault:?}, {damaged}");
        }
    }
}
