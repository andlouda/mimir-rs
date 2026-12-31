//! The workspace: auto mode of a pane (`docs/SPEC.md`, "Automodus eines
//! Panes"). Off everywhere with one key, marked where the pane is seen, and
//! what the window does with a pane an AI client opened. Since 31 December
//! 2026 nobody chooses it for a single pane any more: its key and its menu
//! entry are those of the one switch (`workspace_open_mode.rs`), and what
//! the tests here guarded of them is guarded for that switch.
//!
//! The fake core and the helpers are shared with the other
//! `workspace_*.rs` programs; not every program uses every one of them.
#![allow(dead_code, unused_imports)]

include!("support/workspace.rs");

use mimir_core::access::{AutoEnd, DeveloperMode, PaneSite, Widening};
use mimir_ui::ai_page::AiState;
use mimir_ui::overview_page::PaneMark;
use mimir_ui::workspace::{EndAllAutoMode, ToggleAutoMode};

/// The owner tells the workspace this state.
fn says(setup: &mut Setup, state: AiState) {
    setup.workspace.update_in(setup.cx, |workspace, _, cx| {
        workspace.set_ai_state(state, 1_766_160_000_000, cx)
    });
    setup.cx.run_until_parked();
}

fn auto_in(panes: &[u64]) -> AiState {
    AiState {
        auto_mode: panes.iter().copied().collect(),
        ..access_on()
    }
}

fn switched(pane: u64, on: bool, site: PaneSite) -> WorkspaceEvent {
    WorkspaceEvent::AutoMode {
        pane: PaneId(pane),
        on,
        site,
    }
}

fn asked(setup: &mut Setup) -> Option<Widening> {
    setup
        .workspace
        .read_with(setup.cx, |workspace, _| workspace.lift_asked())
}

fn note(setup: &mut Setup) -> String {
    setup
        .workspace
        .read_with(setup.cx, |workspace, _| {
            workspace.notice().map(str::to_owned)
        })
        .expect("the window says something")
}

/// Before, this guarded that the key puts one pane into auto mode only after
/// the bar, ends it at once, and that no mark comes before the gate says it.
/// It guards the last still, and that the key never asks for one pane alone.
///
/// The production change this fails for: a mark on a pane the gate did not
/// name, or auto mode of a single pane coming back to the key.
#[gpui::test]
fn the_mark_follows_the_gate_and_the_key_names_no_single_pane(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    says(&mut setup, access_on());
    let events = told(&mut setup);

    setup.cx.dispatch_action(ToggleAutoMode);
    assert_eq!(decided(&events), [], "nothing at a key press");
    let all = setup
        .workspace
        .read_with(setup.cx, |workspace, _| workspace.lift_asked_all());
    assert_eq!(all.last(), Some(&Widening::Open));
    assert!(!all
        .iter()
        .any(|what| matches!(what, Widening::AutoMode { .. })));
    press(&mut setup, "lift-keep");
    // The window only asks: no mark before the gate says it.
    assert!(painted_at(&mut setup, "pane-simple-2").is_none());

    says(&mut setup, auto_in(&[2]));
    assert!(painted_at(&mut setup, "pane-simple-2").is_some());
    assert!(painted_at(&mut setup, "sidebar-simple-2").is_some());
    assert!(painted_at(&mut setup, "pane-simple-1").is_none());
    assert!(note(&mut setup).contains('2'));

    says(&mut setup, auto_in(&[]));
    assert!(painted_at(&mut setup, "pane-simple-2").is_none());
    assert!(painted_at(&mut setup, "sidebar-simple-2").is_none());
    assert!(!events
        .borrow()
        .iter()
        .any(|event| matches!(event, WorkspaceEvent::AutoMode { .. })));
    // None of this is anything for a program.
    assert_eq!(setup.core.take(), []);
}

/// Before, for auto mode of one pane; now for the one switch. The production
/// change this fails for: the no of the user being held back by a state the
/// window shows (a locked vault, access off).
#[gpui::test]
fn a_no_goes_out_whatever_the_window_knows(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    says(
        &mut setup,
        AiState {
            enabled: false,
            open: true,
            seals: Some(mimir_core::seal::SealState::Locked),
            ..auto_in(&[1, 2])
        },
    );
    let events = told(&mut setup);
    setup.cx.dispatch_action(ToggleAutoMode);
    assert_eq!(
        *events.borrow(),
        [WorkspaceEvent::OpenMode { on: false }],
        "without a question"
    );
}

/// The production change this fails for: "off everywhere" asking, going to
/// one pane only, or being told to the gate only if the window knows of one.
#[gpui::test]
fn one_key_ends_it_in_every_pane(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    says(&mut setup, auto_in(&[1, 2]));
    let events = told(&mut setup);
    setup.cx.simulate_keystrokes("ctrl-shift-alt-t");
    assert_eq!(*events.borrow(), [WorkspaceEvent::AutoModeAllOff]);
    says(&mut setup, auto_in(&[]));
    let said = note(&mut setup);
    assert!(said.contains('1') && said.contains('2'), "{said}");
    setup.cx.dispatch_action(EndAllAutoMode);
    assert_eq!(events.borrow().len(), 2, "the gate is told all the same");
}

/// Before, the first of the two entries was for the pane of the menu; now it
/// is the one switch, for every open pane. The production change this fails
/// for: the menu of a pane without the two entries, or a no that waits for a
/// question.
#[gpui::test]
fn the_menu_of_a_pane_has_the_one_switch_and_all_off(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    says(
        &mut setup,
        AiState {
            open: true,
            ..auto_in(&[1, 2])
        },
    );
    let events = told(&mut setup);
    for (entry, says) in [
        ("menu-auto-mode", WorkspaceEvent::OpenMode { on: false }),
        ("menu-auto-all-off", WorkspaceEvent::AutoModeAllOff),
    ] {
        let at = setup.grid(1).center();
        setup
            .cx
            .simulate_mouse_down(at, MouseButton::Right, Modifiers::none());
        setup
            .cx
            .simulate_mouse_up(at, MouseButton::Right, Modifiers::none());
        let entry = painted_at(&mut setup, entry).expect("the entry");
        setup.cx.simulate_click(entry.center(), Modifiers::none());
        assert_eq!(events.borrow().last(), Some(&says));
    }
}

/// The production change this fails for: a pane in auto mode without its
/// mark on the overview.
#[gpui::test]
fn the_overview_marks_it(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    says(&mut setup, auto_in(&[2]));
    choose_in_sidebar(&mut setup, SidebarEvent::OverviewRequested);
    let page = overview_page(&mut setup).expect("shown");
    let marks: Vec<(PaneId, bool)> = page.read_with(setup.cx, |page, _| {
        page.rows()
            .terminals
            .iter()
            .map(|row| (row.pane, row.marks.contains(&PaneMark::AutoMode)))
            .collect()
    });
    assert_eq!(marks, [(PaneId(1), false), (PaneId(2), true)]);
}

/// The production change this fails for: a pane losing auto mode without a
/// word of why, where it was not the user's own key.
#[gpui::test]
fn the_window_says_why_it_ended(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    for (end, key) in [
        (AutoEnd::Vault, "notice.auto_off_vault"),
        (AutoEnd::Client, "notice.auto_off_client"),
        (AutoEnd::Origin(1), "notice.auto_off_origin"),
    ] {
        says(&mut setup, auto_in(&[2]));
        let ended = AiState {
            auto_ended: [(2, end)].into(),
            ..auto_in(&[])
        };
        says(&mut setup, ended);
        let expected = mimir_ui::text(key, "en")
            .replace("%{pane}", "2")
            .replace("%{from}", "1");
        assert_eq!(note(&mut setup), expected);
    }
}

/// The production change this fails for: the window asking about a pane the
/// gate lets take auto mode over, or telling the gate twice.
#[gpui::test]
fn a_pane_that_takes_it_over_is_told_to_the_gate_once(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    let events = told(&mut setup);
    let state = AiState {
        auto_inherit: vec![2],
        ..auto_in(&[1])
    };
    says(&mut setup, state.clone());
    says(&mut setup, state);
    assert_eq!(
        *events.borrow(),
        [WorkspaceEvent::AutoInherit { pane: PaneId(2) }]
    );
    assert_eq!(asked(&mut setup), None);
}

/// The production change this fails for: a pane a client opened going on
/// without the user, being asked about twice, or a no not staying one.
#[gpui::test]
fn a_pane_that_is_offered_is_asked_about_once(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    let events = told(&mut setup);
    let state = AiState {
        auto_offer: vec![2],
        ..access_on()
    };
    says(&mut setup, state.clone());
    assert_eq!(asked(&mut setup), Some(Widening::AutoMode { pane: 2 }));
    assert_eq!(
        decided(&events),
        [WorkspaceEvent::AutoOfferSettled { pane: PaneId(2) }],
        "asked, and nothing switched"
    );
    press(&mut setup, "lift-keep");
    assert_eq!(asked(&mut setup), None);
    says(&mut setup, state);
    assert_eq!(asked(&mut setup), None, "one question a pane");
    assert!(!events
        .borrow()
        .iter()
        .any(|event| matches!(event, WorkspaceEvent::AutoMode { .. })));
}

/// Finding M7. The production change this fails for: a bar about a pane on a
/// host whose yes could come to nothing.
#[gpui::test]
fn a_barred_pane_gets_a_line_and_no_bar(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    connect_to_build_box(&mut setup);
    let events = told(&mut setup);
    says(
        &mut setup,
        AiState {
            auto_barred: vec![3],
            ..access_on()
        },
    );
    assert_eq!(asked(&mut setup), None);
    let said = note(&mut setup);
    assert!(said.contains("SSH") && said.contains('3'), "{said}");
    assert_eq!(
        decided(&events),
        [WorkspaceEvent::AutoOfferSettled { pane: PaneId(3) }]
    );
}

/// Before, this guarded that a pane on a host goes into auto mode only with
/// the developer mode's switch SSH, and never as if it were local. The owner's
/// one switch names those panes itself (31 December 2026), so it guards the
/// second, and that a pane a client opened there is still asked about on its
/// own.
///
/// The production change this fails for: a pane on a host told to the gate as
/// a local one, or one a client opened there going on without its question.
#[gpui::test]
fn a_pane_on_a_host_is_told_as_one_and_a_clients_is_asked_about(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    connect_to_build_box(&mut setup);
    let events = told(&mut setup);
    let on = AiState {
        open: true,
        ..auto_in(&[1, 2])
    };
    says(&mut setup, on.clone());
    assert_eq!(
        decided(&events),
        [WorkspaceEvent::OpenTakes {
            pane: PaneId(3),
            site: PaneSite::Ssh,
        }]
    );
    events.borrow_mut().clear();
    says(
        &mut setup,
        AiState {
            auto_offer: vec![3],
            ..on
        },
    );
    assert_eq!(asked(&mut setup), Some(Widening::AutoMode { pane: 3 }));
    confirm_lift(&mut setup);
    assert_eq!(
        events.borrow().last(),
        Some(&switched(3, true, PaneSite::Ssh))
    );
}

fn bar_says(setup: &mut Setup) -> String {
    setup
        .workspace
        .read_with(setup.cx, |workspace, _| workspace.lift_says())
        .expect("a bar")
}

/// Findings M4 and L1 of the second review. The production change this fails
/// for: the bar not saying that a client opened the pane, or when the vault
/// locks by itself, and auto mode with it.
#[gpui::test]
fn the_bar_says_who_opened_the_pane_and_when_the_vault_locks(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    let by_client = mimir_ui::text("lift.auto_opened_by_client", "en").replace("%{pane}", "2");
    let minutes = mimir_ui::text("lift.auto_vault_minutes", "en").replace("%{minutes}", "30");
    let open = AiState {
        seals: Some(mimir_core::seal::SealState::Open {
            rollback_checked: true,
        }),
        ..access_on()
    };
    says(&mut setup, open.clone());
    // The user's own switch: nothing of a client.
    setup.cx.dispatch_action(ToggleAutoMode);
    let said = bar_says(&mut setup);
    assert!(said.contains(&minutes), "{said}");
    assert!(!said.contains(&by_client), "{said}");
    press(&mut setup, "lift-keep");

    says(
        &mut setup,
        AiState {
            auto_offer: vec![2],
            ..open
        },
    );
    let said = bar_says(&mut setup);
    assert!(said.starts_with(&by_client), "{said}");
    assert!(said.contains(&minutes), "{said}");
}

/// The owner's observation: a pane a client opened beside one in a project
/// began at home. The production change this fails for: the directory the gate
/// says not reaching the core, or staying for the next pane.
#[gpui::test]
fn a_clients_pane_begins_where_the_gate_says(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    let open = || Tool::OpenPane {
        beside: Some(1),
        side: None,
        name: None,
    };
    let begins_in = |setup: &mut Setup| -> Vec<Option<String>> {
        let requests = setup.core.take().into_iter();
        requests
            .filter_map(|request| match request {
                Request::OpenPane { directory, .. } | Request::OpenPaneIn { directory, .. } => {
                    Some(directory)
                }
                _ => None,
            })
            .collect()
    };
    setup.core.take();
    let (reply, _answer) = tokio::sync::oneshot::channel();
    let ask = Ask::OpenIn {
        tool: open(),
        directory: "/home/dev/jarvis".to_owned(),
        reply,
    };
    setup
        .workspace
        .update_in(setup.cx, |workspace, window, cx| {
            workspace.handle_ask(ask, window, cx)
        });
    setup.cx.run_until_parked();
    assert_eq!(begins_in(&mut setup), [Some("/home/dev/jarvis".to_owned())]);

    let (reply, _answer) = tokio::sync::oneshot::channel();
    setup
        .workspace
        .update_in(setup.cx, |workspace, window, cx| {
            workspace.handle_ask(Ask::CarryOut(open(), reply), window, cx)
        });
    setup.cx.run_until_parked();
    assert_eq!(begins_in(&mut setup), [None]);
}

/// The production change this fails for: the bar promising less than auto
/// mode lets through, or not saying what keeps being asked and how it ends.
#[test]
fn the_bar_says_what_it_allows_what_it_keeps_and_how_it_ends() {
    for (locale, words) in [
        (
            "en",
            ["curl", "ssh", "rm", "sudo", "script", "box", "vault", "log"],
        ),
        (
            "de",
            [
                "curl",
                "ssh",
                "rm",
                "sudo",
                "Skript",
                "Box",
                "Tresor",
                "Protokoll",
            ],
        ),
    ] {
        let text = mimir_ui::text("lift.auto_local", locale);
        for word in words {
            assert!(text.contains(word), "{locale} {word}: {text}");
        }
    }
}

/// Finding M4 of the review of `cee393bc`. The production change this fails
/// for: a bar that asks to switch auto mode on staying after "all off".
#[gpui::test]
fn all_off_takes_the_bar_that_asks_for_it_along(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    // Both bars that ask for it: the one switch, and the question about a
    // pane a client opened.
    says(&mut setup, access_on());
    setup.cx.dispatch_action(ToggleAutoMode);
    assert!(asked(&mut setup).is_some());
    setup.cx.dispatch_action(EndAllAutoMode);
    assert_eq!(asked(&mut setup), None, "the bar of the one switch");
    says(
        &mut setup,
        AiState {
            auto_offer: vec![2],
            ..access_on()
        },
    );
    let events = told(&mut setup);
    assert_eq!(asked(&mut setup), Some(Widening::AutoMode { pane: 2 }));
    setup.cx.dispatch_action(EndAllAutoMode);
    assert_eq!(asked(&mut setup), None);
    assert_eq!(
        events.borrow().last(),
        Some(&WorkspaceEvent::AutoModeAllOff),
        "the gate is told all the same"
    );
}

/// Finding M5 of the review of `cee393bc`. The production change this fails
/// for: a pane whose session is isolated in another window without its mark on
/// the overview, or listed on the page "AI" as one a client reaches; or either
/// staying as it was when the gate says so later.
#[gpui::test]
fn a_pane_isolated_elsewhere_is_marked_on_the_overview_and_the_page_about_ai(
    cx: &mut TestAppContext,
) {
    use mimir_ui::ai_page::PaneReach;
    let mut setup = open_two(cx);
    let elsewhere = AiState {
        isolated_elsewhere: [1].into(),
        ..access_on()
    };
    says(&mut setup, access_on());
    choose_in_sidebar(&mut setup, SidebarEvent::OverviewRequested);
    says(&mut setup, elsewhere);
    let page = overview_page(&mut setup).expect("shown");
    let marks: Vec<Vec<PaneMark>> = page.read_with(setup.cx, |page, _| {
        page.rows()
            .terminals
            .iter()
            .map(|row| row.marks.clone())
            .collect()
    });
    assert_eq!(marks, [vec![PaneMark::IsolatedElsewhere], vec![]]);

    choose_in_sidebar(&mut setup, SidebarEvent::AiRequested);
    let reach = |setup: &mut Setup| -> Vec<PaneReach> {
        setup.workspace.read_with(setup.cx, |workspace, cx| {
            let page = workspace.ai_page().expect("shown").read(cx);
            page.panes().iter().map(|row| row.reach).collect()
        })
    };
    assert_eq!(
        reach(&mut setup),
        [PaneReach::IsolatedElsewhere, PaneReach::Reached]
    );
    // What the user isolates here is said as that.
    setup.cx.simulate_resize(gpui::size(px(1200.), px(14000.)));
    unfold_ai(&mut setup);
    press(&mut setup, "ai-pane-1-isolated");
    assert_eq!(reach(&mut setup)[0], PaneReach::Isolated);
}
