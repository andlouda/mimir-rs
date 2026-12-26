//! The register of what the user restricted does not read, and is made anew
//! (`docs/SPEC.md`, "Eine Einschränkung endet nur durch deinen Klick";
//! findings M1 and M2 of the review of 26 December 2026).
//!
//! What only the register knew is lost then, and a loss is never "nothing
//! was restricted": whoever damages one file while Mimir does not run must
//! not lead the user to a click that gives something back.

mod takings;

use std::collections::BTreeSet;
use std::sync::Arc;

use mimir_core::access::{
    AccessSettings, Carried, ClientInfo, Confirmation, Executor, Gate, PaneSession, Refusal, Reply,
    Role, Service, UserChange,
};
use mimir_core::limits::register::{Kept, Register, LIMITS_NAME};
use mimir_core::limits::{Place, Shown, Take};
use mimir_core::seal::{SealState, PROFILE_KIND};
use mimir_core::sets::REVIEW;
use mimir_proto::control::{Level, Levels, PaneInfo, RefusalCode, ServerMessage, Tool};
use mimir_proto::ssh::{SshProfile, SshPurpose};
use takings::{set_is_on, Setup, Vault, MADE};

const PROFILE: &str = "aa11aa11aa11aa11aa11aa11aa11aa11";
/// The pane whose session is known, on the host, and one of plain SSH, which
/// is in no session.
const KNOWN: u64 = 1;
const WITHOUT: u64 = 9;

/// A window with these two panes.
struct Panes;

impl Executor for Panes {
    fn panes(&self) -> Reply<'_, Result<Vec<PaneInfo>, Refusal>> {
        let panes = [KNOWN, WITHOUT]
            .into_iter()
            .map(|pane| PaneInfo {
                pane,
                title: String::new(),
                host: String::new(),
                active: false,
                minimized: false,
                zoomed: false,
                name: None,
                agent: None,
                tmux: pane == KNOWN,
                folder: None,
                simple_commands_unasked: false,
            })
            .collect();
        Box::pin(async move { Ok(panes) })
    }

    fn carry_out(&self, _tool: Tool) -> Reply<'_, Result<Carried, Refusal>> {
        Box::pin(async { Ok(Carried::Done) })
    }

    fn confirm(&self, _question: Confirmation) -> Reply<'_, bool> {
        Box::pin(async { true })
    }

    fn shell_waits(&self, _pane: u64) -> Reply<'_, Option<bool>> {
        Box::pin(async { Some(true) })
    }
}

/// A gate over the data of this setup, with every level on.
fn gate_over(setup: &Setup) -> Gate {
    let gate = Gate::with_clock(Arc::new(Panes), setup.log.clone(), || 1_000_000);
    gate.set_settings_unticketed(AccessSettings {
        enabled: true,
        levels: Levels {
            read: true,
            navigate: true,
            write: true,
            run: true,
        },
    });
    gate.use_seals(setup.seals.clone());
    gate.use_store(setup.store.clone(), setup.directory.path().to_owned());
    gate
}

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
    let content = serde_json::to_value(&profile).unwrap();
    assert!(setup.seals.seal_written(PROFILE_KIND, PROFILE, &content));
}

fn place(session: &str) -> Place {
    Place {
        profile: Some(PROFILE.to_owned()),
        session: session.to_owned(),
    }
}

/// The pane shows this session of the host.
fn show(gate: &Gate, pane: u64, session: &str) {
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

/// The user switched "Review" off in the session `S` of the host. The host
/// started again since and `S` was made anew: its choice and the seal of it
/// went, and the register alone keeps the set off.
fn off_in_the_register_alone() -> Setup {
    let mut setup = Setup::new(Vault::Open);
    agent_host(&setup);
    let gate = setup.start_without_session();
    show(&gate, KNOWN, "S");
    gate.settle_seals();
    let off = Take::SetOff(
        Shown {
            place: place("S"),
            made: Some(MADE),
            ours: false,
            by_profile: BTreeSet::from([REVIEW.to_owned()]),
        },
        REVIEW.to_owned(),
    );
    Register::new(setup.place.clone()).take(&off).unwrap();
    let gate = setup.restart_whole();
    show(&gate, KNOWN, "S");
    gate.settle_seals();
    assert!(!set_is_on(&gate, KNOWN, REVIEW));
    assert_eq!(gate.pane_level(KNOWN), Level::Run);
    setup
}

/// Finding M1. Fails if `Seals::limits_anew` begins from the seals alone
/// where nobody read the register before: "Review" is on again by the one
/// click the page offers.
#[test]
fn a_register_made_anew_gives_back_nothing_nobody_remembers() {
    let mut setup = off_in_the_register_alone();
    // One file damaged while Mimir does not run.
    setup.place.take_away(LIMITS_NAME);
    let gate = setup.restart_whole();
    show(&gate, KNOWN, "S");
    gate.settle_seals();
    assert_eq!(gate.seal_state(), SealState::Unreadable);
    assert!(setup.seals.start_anew());
    let strict = |gate: &Gate, when: &str| {
        assert!(!set_is_on(gate, KNOWN, REVIEW), "{when}");
        assert_eq!(gate.pane_level(KNOWN), Level::Read, "{when}");
    };
    strict(&gate, "after the click");
    gate.settle_seals();
    strict(&gate, "after the seals were settled");
    // And in the next run, also for a session nobody named so far.
    let gate = setup.restart_whole();
    show(&gate, KNOWN, "S");
    gate.settle_seals();
    strict(&gate, "after a restart");
    show(&gate, 2, "another");
    assert_eq!(gate.pane_level(2), Level::Read);
    assert!(!set_is_on(&gate, 2, REVIEW));

    // The user's own word lifts it, one thing at a time, for good.
    assert!(gate.set_pane_level_unticketed(KNOWN, Level::Run));
    assert!(!set_is_on(&gate, KNOWN, REVIEW), "only the level was named");
    assert!(gate.set_pane_set_unticketed(KNOWN, REVIEW, true));
    let gate = setup.restart_whole();
    show(&gate, KNOWN, "S");
    gate.settle_seals();
    assert_eq!(gate.pane_level(KNOWN), Level::Run);
    assert!(set_is_on(&gate, KNOWN, REVIEW));
}

/// A session Mimir makes itself after the loss is none of those nobody knows
/// anything of, unless one of that name is kept. Fails without
/// `Gate::session_begun` (every new pane would stay at level 1), and if
/// `Give::Began` lifts what is kept.
#[test]
fn only_a_session_mimir_makes_after_the_loss_begins_without_a_restriction() {
    let mut setup = off_in_the_register_alone();
    setup.place.take_away(LIMITS_NAME);
    let gate = setup.restart_whole();
    assert!(setup.seals.start_anew());
    let made = |gate: &Gate, pane: u64, session: &str| {
        gate.set_pane_profile(pane, PROFILE.to_owned());
        assert!(gate.finish(gate.begin_unticketed(UserChange::PanePlace {
            pane,
            profile: Some(PROFILE.to_owned()),
            session: session.to_owned(),
            new: true,
        })));
        show(gate, pane, session);
    };
    made(&gate, KNOWN, "new");
    assert_eq!(gate.pane_level(KNOWN), Level::Run);
    assert!(set_is_on(&gate, KNOWN, REVIEW), "by its profile");
    assert!(gate.set_pane_level_unticketed(KNOWN, Level::Navigate));
    let gate = setup.restart_whole();
    made(&gate, KNOWN, "new");
    assert_eq!(
        gate.pane_level(KNOWN),
        Level::Navigate,
        "what the user restricted there since holds"
    );
    // Found running, not made: nobody knows.
    show(&gate, 2, "found");
    assert_eq!(gate.pane_level(2), Level::Read);
}

/// Without a loss the word that a session is new changes nothing at all.
#[test]
fn a_new_session_is_no_entry_in_a_register_that_was_never_lost() {
    let setup = off_in_the_register_alone();
    let read = || Register::new(setup.place.clone()).read(true);
    let before = read();
    let gate = gate_over(&setup);
    let begun = gate.begin_unticketed(UserChange::PanePlace {
        pane: KNOWN,
        profile: Some(PROFILE.to_owned()),
        session: "S".to_owned(),
        new: true,
    });
    assert!(gate.finish(begun));
    assert!(matches!(before, Kept::Is(_)));
    assert_eq!(read(), before);
    show(&gate, KNOWN, "S");
    assert!(!set_is_on(&gate, KNOWN, REVIEW));
}

/// Finding M2, through the call of a client. Fails if `caps_every_pane` asks
/// for the entries alone: the pane without a session took the text.
#[tokio::test]
async fn while_the_register_does_not_read_no_pane_takes_text() {
    let mut setup = Setup::new(Vault::Open);
    let gate = setup.start();
    gate.settle_seals();
    let write = |pane| Tool::WriteText {
        pane,
        text: "ls".to_owned(),
    };
    let client = ClientInfo {
        role: Role::Test,
        name: "test".to_owned(),
    };
    for (lost, wanted) in [(false, None), (true, Some(RefusalCode::Level))] {
        if lost {
            setup.place.take_away(LIMITS_NAME);
        }
        let _ = setup.restart_whole();
        let gate = gate_over(&setup);
        gate.set_pane_place(KNOWN, None, takings::SESSION.to_owned());
        for pane in [KNOWN, WITHOUT] {
            let refused = match gate.call(&client, 1, write(pane)).await {
                ServerMessage::Refused { code, .. } => Some(code),
                _ => None,
            };
            assert_eq!(refused, wanted, "pane {pane}, lost: {lost}");
        }
        let rights = gate.call(&client, 2, Tool::ListPaneRights {}).await;
        let ServerMessage::PaneRights { panes, .. } = rights else {
            panic!("no rights: {rights:?}");
        };
        for one in panes {
            assert_eq!(one.highest, lost.then_some(Level::Read), "{}", one.pane);
        }
    }
}
