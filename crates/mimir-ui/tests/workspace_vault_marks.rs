//! The workspace: the mark of a pane a seal keeps from AI clients says what
//! is true of the vault now, and the window reads anew what the seals let
//! through after everything that changes the vault (`docs/SPEC.md`, "Siegel
//! über Einträge, die Rechte geben oder etwas verbergen").
//!
//! The fake core and the helpers are shared with the other
//! `workspace_*.rs` programs; not every program uses every one of them.
#![allow(dead_code, unused_imports)]

include!("support/workspace.rs");

use mimir_core::seal::SealState;
use mimir_ui::ai_page::AiState;
use mimir_ui::vault_page::VaultPageEvent;

const OPEN: SealState = SealState::Open {
    rollback_checked: true,
};

/// The gate says how the vault stands and that a seal keeps pane 2 back.
fn pane_2_is_held(setup: &mut Setup, seals: Option<SealState>) {
    let state = AiState {
        seals,
        withheld_panes: [2].into(),
        ..access_on()
    };
    setup.workspace.update_in(setup.cx, |workspace, _, cx| {
        workspace.set_ai_state(state, 1_766_160_000_000, cx)
    });
    redraw(setup);
}

/// What the header and the row in the sidebar of pane 2 say, each.
fn pane_2_says(setup: &mut Setup) -> [Vec<String>; 2] {
    let header = header_tags_of(setup, 2);
    [
        header.into_iter().map(|(text, _)| text).collect(),
        sidebar_tags_of(setup, 2),
    ]
}

fn is_withheld(setup: &mut Setup) -> bool {
    setup
        .workspace
        .read_with(setup.cx, |workspace, _| workspace.is_withheld(PaneId(2)))
}

/// What was seen on 31 December 2026: a pane brought back was isolated in
/// the run, so the entry of its session said "isolated", which the gate
/// releases under no reading of the seals. "Vault shut" stood beside
/// "closed" with the vault open, until a restart. Fails if the mark asks
/// the gate alone. What the window keeps from clients stays the same.
#[gpui::test]
fn a_closed_pane_does_not_say_that_the_vault_is_shut(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    pane_2_is_held(&mut setup, Some(SealState::Locked));
    let shut = mimir_ui::text("tag.withheld", "en");
    let unchecked = mimir_ui::text("tag.unchecked", "en");
    for says in pane_2_says(&mut setup) {
        assert!(says.contains(&shut), "{says:?}");
    }

    setup.cx.dispatch_action(ToggleIsolation);
    assert_eq!(isolated(&mut setup), [2]);
    for seals in [SealState::Locked, OPEN] {
        pane_2_is_held(&mut setup, Some(seals));
        for says in pane_2_says(&mut setup) {
            assert!(
                says.contains(&ISOLATED_TAG.to_owned()),
                "{seals:?}: {says:?}"
            );
            assert!(!says.contains(&shut), "{seals:?}: {says:?}");
            assert!(!says.contains(&unchecked), "{seals:?}: {says:?}");
        }
        assert!(is_withheld(&mut setup), "{seals:?}: still kept back");
    }
}

/// A pane that is not closed and still kept back says "vault shut" only
/// while the vault is, or while nothing is known of it; where a seal is
/// missing in an open vault it says so. It never looks open. The list of
/// the panes stays the same from one state to the next, so this fails as
/// well if a change of the vault alone does not reach the sidebar.
#[gpui::test]
fn the_mark_says_vault_shut_only_while_it_is(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    let open = mimir_ui::text("tag.open", "en");
    for (seals, key, other) in [
        (None, "tag.withheld", "tag.unchecked"),
        (Some(OPEN), "tag.unchecked", "tag.withheld"),
        (Some(SealState::Locked), "tag.withheld", "tag.unchecked"),
        (Some(SealState::Unreadable), "tag.unchecked", "tag.withheld"),
        (Some(SealState::Gone), "tag.withheld", "tag.unchecked"),
        (Some(SealState::AfterVault), "tag.unchecked", "tag.withheld"),
    ] {
        pane_2_is_held(&mut setup, seals);
        for says in pane_2_says(&mut setup) {
            assert!(says.contains(&mimir_ui::text(key, "en")), "{seals:?}");
            assert!(!says.contains(&mimir_ui::text(other, "en")), "{seals:?}");
            assert!(!says.contains(&open), "{seals:?}: {says:?}");
        }
        assert!(is_withheld(&mut setup), "{seals:?}");
    }
}

/// The page asks for this, and the core answers.
fn page_asks(setup: &mut Setup, event: VaultPageEvent) {
    let page = setup
        .workspace
        .read_with(setup.cx, |workspace, _| workspace.vault_page().cloned())
        .expect("the page is shown");
    page.update(setup.cx, |_, cx| cx.emit(event));
    setup.cx.run_until_parked();
}

/// The vault is open before and after each of these. Fails if the owner
/// is told only where the vault went from open to locked or back: the
/// marks of the panes and the page "AI" then show what the seals let
/// through before. A request the core refused changed nothing.
#[gpui::test]
fn every_change_of_an_open_vault_has_the_seals_read_anew(cx: &mut TestAppContext) {
    let ways = vec![master_way(), desk_key()];
    let mut setup = open_vault_with(cx, VaultStatus::Unlocked, ways);
    let events = told(&mut setup);
    let new = || typed("not-the-same-as-the-first");
    for event in [
        VaultPageEvent::TakeOverRequested { proof: by_master() },
        VaultPageEvent::ChangePasswordRequested {
            old: typed(MASTER),
            new: new(),
        },
        VaultPageEvent::SetMasterByKeyRequested {
            way: DESK.to_owned(),
            pin: typed(PIN),
            confirmed: false,
            new: new(),
        },
        VaultPageEvent::AddKeyRequested {
            proof: by_master(),
            name: "Spare key".to_owned(),
            pin: typed(PIN),
            confirmed: false,
        },
        VaultPageEvent::RemoveWayRequested {
            proof: by_master(),
            way: DESK.to_owned(),
        },
        VaultPageEvent::KeepOnlyRequested {
            proof: by_master(),
            drop: Vec::new(),
            new: None,
        },
        VaultPageEvent::SealsAnewRequested { proof: by_master() },
        VaultPageEvent::RecordKeyAnewRequested { proof: by_master() },
    ] {
        events.borrow_mut().clear();
        let what = format!("{event:?}");
        page_asks(&mut setup, event);
        assert_eq!(vault_status(&mut setup), Some(VaultStatus::Unlocked));
        assert!(
            events.borrow().contains(&WorkspaceEvent::VaultChanged),
            "{what}"
        );
    }

    events.borrow_mut().clear();
    let refused = VaultPageEvent::ChangePasswordRequested {
        old: typed("not-the-master-password"),
        new: new(),
    };
    page_asks(&mut setup, refused);
    assert!(!events.borrow().contains(&WorkspaceEvent::VaultChanged));
}

/// Whether the gate releases a pane it holds hangs on the entry of its
/// session, and that is written a while after the user's click. Read from
/// the source, for no test runs `main.rs`. Fails if the state is not asked
/// for again once the entries are written: a pane the user opened then
/// goes on being marked as kept back.
#[test]
fn the_program_asks_the_gate_again_once_the_sessions_are_written() {
    let source = include_str!("../src/main.rs");
    let (_, after) = source
        .split_once("let saved = cx.background_spawn(async move { at.save(&kept) }).await;")
        .expect("where the sessions are written");
    let (written, _) = after.split_once("Err(error)").expect("where that failed");
    assert!(written.contains("sessions_written.try_send(())"));
    assert_eq!(
        source
            .matches("let sessions_written = refresh.clone();")
            .count(),
        1
    );
}
