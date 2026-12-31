//! The workspace: the user's one switch, "AI may work" (`docs/SPEC.md`,
//! "Zwei Arten von Panes: offen und geschlossen"). On only after one bar
//! that names everything it switches, off at once, and while it is on every
//! pane that is not isolated is told to the gate, once.
//!
//! The fake core and the helpers are shared with the other
//! `workspace_*.rs` programs; not every program uses every one of them.
#![allow(dead_code, unused_imports)]

include!("support/workspace.rs");

use mimir_core::access::{PaneSite, Widening};
use mimir_proto::control::{Level, Levels};
use mimir_ui::ai_page::{AiPageEvent, AiState};
use mimir_ui::workspace::{EndAllAutoMode, ToggleAutoMode};

/// The owner tells the workspace this state.
fn says(setup: &mut Setup, state: AiState) {
    setup.workspace.update_in(setup.cx, |workspace, _, cx| {
        workspace.set_ai_state(state, 1_766_160_000_000, cx)
    });
    setup.cx.run_until_parked();
}

fn all_levels() -> Levels {
    Levels {
        read: true,
        navigate: true,
        write: true,
        run: true,
    }
}

/// The switch is on, and these panes are open by it.
fn open_with(panes: &[u64]) -> AiState {
    AiState {
        open: true,
        levels: all_levels(),
        auto_mode: panes.iter().copied().collect(),
        ..access_on()
    }
}

fn asked_all(setup: &mut Setup) -> Vec<Widening> {
    setup
        .workspace
        .read_with(setup.cx, |workspace, _| workspace.lift_asked_all())
}

fn note(setup: &mut Setup) -> String {
    setup
        .workspace
        .read_with(setup.cx, |workspace, _| {
            workspace.notice().map(str::to_owned)
        })
        .expect("the window says something")
}

fn takes(pane: u64) -> WorkspaceEvent {
    WorkspaceEvent::OpenTakes {
        pane: PaneId(pane),
        site: PaneSite::Local,
    }
}

/// The production change this fails for: the switch going on at a key
/// press, a bar that does not name every level it switches on, the levels
/// reaching the gate after the switch, or "off" waiting for a question.
#[gpui::test]
fn it_goes_on_after_one_bar_for_everything_and_off_at_once(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    // Access on, level 1 on, the others off.
    says(
        &mut setup,
        AiState {
            levels: Levels {
                read: true,
                navigate: false,
                write: false,
                run: false,
            },
            ..access_on()
        },
    );
    let events = told(&mut setup);

    setup.cx.dispatch_action(ToggleAutoMode);
    setup.cx.dispatch_action(ToggleAutoMode);
    assert_eq!(decided(&events), [], "nothing at a key press");
    let wanted = vec![
        Widening::LevelOn(Level::Navigate),
        Widening::LevelOn(Level::Write),
        Widening::LevelOn(Level::Run),
        Widening::Open,
    ];
    assert_eq!(asked_all(&mut setup), wanted);
    confirm_lift(&mut setup);
    assert_eq!(
        decided(&events),
        [
            confirmed_by_click(Widening::LevelOn(Level::Navigate)),
            WorkspaceEvent::Ai(AiPageEvent::LevelsOn(vec![
                Level::Navigate,
                Level::Write,
                Level::Run
            ])),
            WorkspaceEvent::OpenMode { on: true },
        ]
    );

    // The gate says it is on: both panes are told to it, each once.
    events.borrow_mut().clear();
    says(&mut setup, open_with(&[]));
    assert_eq!(decided(&events), [takes(1), takes(2)]);
    says(&mut setup, open_with(&[1, 2]));
    assert_eq!(decided(&events).len(), 2, "nothing is told twice");
    assert!(painted_at(&mut setup, "pane-simple-1").is_some());
    assert!(painted_at(&mut setup, "pane-simple-2").is_some());

    events.borrow_mut().clear();
    setup.cx.dispatch_action(ToggleAutoMode);
    assert_eq!(asked_all(&mut setup), []);
    assert_eq!(decided(&events), [WorkspaceEvent::OpenMode { on: false }]);
    // None of this is anything for a program.
    assert_eq!(setup.core.take(), []);
}

/// The production change this fails for: access being asked for although it
/// is on, or left out although it is off.
#[gpui::test]
fn the_bar_asks_for_access_only_where_it_is_off(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    says(
        &mut setup,
        AiState {
            enabled: false,
            levels: all_levels(),
            ..access_on()
        },
    );
    setup.cx.dispatch_action(ToggleAutoMode);
    assert_eq!(
        asked_all(&mut setup),
        [Widening::AccessOn, Widening::Open]
    );
}

/// The production change this fails for: a bar whose yes could only come to
/// nothing, because the vault is there and not open.
#[gpui::test]
fn with_the_vault_locked_it_says_why_and_asks_nothing(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    says(
        &mut setup,
        AiState {
            seals: Some(mimir_core::seal::SealState::Locked),
            levels: all_levels(),
            ..access_on()
        },
    );
    let events = told(&mut setup);
    setup.cx.dispatch_action(ToggleAutoMode);
    assert_eq!(asked_all(&mut setup), []);
    assert_eq!(decided(&events), []);
    assert!(!note(&mut setup).is_empty());
}

/// The production change this fails for: an isolated pane being told to the
/// gate as an open one, or not being told once its isolation ended.
#[gpui::test]
fn a_closed_pane_is_never_told_to_the_gate(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    // Pane 2 has the keyboard: isolating it needs no bar.
    setup.cx.simulate_keystrokes("ctrl-shift-i");
    setup.cx.run_until_parked();
    let events = told(&mut setup);
    says(&mut setup, open_with(&[]));
    let told_of = |events: &Rc<RefCell<Vec<WorkspaceEvent>>>| -> Vec<WorkspaceEvent> {
        decided(events)
            .into_iter()
            .filter(|event| matches!(event, WorkspaceEvent::OpenTakes { .. }))
            .collect()
    };
    assert_eq!(told_of(&events), [takes(1)]);
}

/// The production change this fails for: "all off" not ending the switch,
/// or the window going on telling the gate of panes behind it.
#[gpui::test]
fn all_off_ends_it_and_nothing_is_told_any_more(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    says(&mut setup, open_with(&[1, 2]));
    let events = told(&mut setup);
    setup.cx.dispatch_action(EndAllAutoMode);
    assert_eq!(decided(&events), [WorkspaceEvent::AutoModeAllOff]);
    // The gate says it is off: nothing more goes out.
    events.borrow_mut().clear();
    says(
        &mut setup,
        AiState {
            levels: all_levels(),
            ..access_on()
        },
    );
    assert_eq!(decided(&events), []);
    assert!(!setup
        .workspace
        .read_with(setup.cx, |workspace, _| workspace.ai_may_work()));
}
