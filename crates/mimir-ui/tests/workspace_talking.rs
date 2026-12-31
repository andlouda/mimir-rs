//! The workspace: talking to the program of a pane in auto mode
//! (`docs/SPEC.md`, "Mit dem Programm im Pane sprechen"). On only in a pane
//! in auto mode and only after its own bar, off at once, marked where auto
//! mode is marked.
//!
//! The fake core and the helpers are shared with the other
//! `workspace_*.rs` programs; not every program uses every one of them.
#![allow(dead_code, unused_imports)]

include!("support/workspace.rs");

use mimir_core::access::Widening;
use mimir_ui::ai_page::AiState;
use mimir_ui::workspace::{ToggleAutoMode, ToggleTalking};

/// The owner tells the workspace this state.
fn says(setup: &mut Setup, state: AiState) {
    setup.workspace.update_in(setup.cx, |workspace, _, cx| {
        workspace.set_ai_state(state, 1_766_160_000_000, cx)
    });
    setup.cx.run_until_parked();
}

fn auto_in(panes: &[u64], talking: &[u64]) -> AiState {
    AiState {
        auto_mode: panes.iter().copied().collect(),
        auto_talking: talking.iter().copied().collect(),
        ..access_on()
    }
}

fn talks(pane: u64, on: bool) -> WorkspaceEvent {
    WorkspaceEvent::Talking {
        pane: PaneId(pane),
        on,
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

fn in_talking(setup: &mut Setup, pane: u64) -> bool {
    setup
        .workspace
        .read_with(setup.cx, |workspace, _| workspace.in_talking(PaneId(pane)))
}

/// The production change this fails for: talking going on at a key press,
/// with the bar of auto mode, or going off only after a question.
#[gpui::test]
fn it_goes_on_after_its_own_bar_and_off_at_once(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    says(&mut setup, auto_in(&[2], &[]));
    let events = told(&mut setup);

    setup.cx.dispatch_action(ToggleTalking);
    setup.cx.dispatch_action(ToggleTalking);
    assert_eq!(decided(&events), [], "nothing at a key press");
    assert_eq!(asked(&mut setup), Some(Widening::Talking { pane: 2 }));
    confirm_lift(&mut setup);
    assert_eq!(
        decided(&events),
        [
            confirmed_by_click(Widening::Talking { pane: 2 }),
            talks(2, true),
        ]
    );
    // The window only asks: nothing counts before the gate says it.
    assert!(!in_talking(&mut setup, 2));

    says(&mut setup, auto_in(&[2], &[2]));
    assert!(in_talking(&mut setup, 2));
    assert!(!in_talking(&mut setup, 1));
    assert!(note(&mut setup).contains('2'));

    setup.cx.dispatch_action(ToggleTalking);
    assert_eq!(asked(&mut setup), None);
    assert_eq!(events.borrow().last(), Some(&talks(2, false)));
    says(&mut setup, auto_in(&[2], &[]));
    assert!(!in_talking(&mut setup, 2));
    // None of this is anything for a program.
    assert_eq!(setup.core.take(), []);
}

/// The production change this fails for: a bar for talking in a pane that is
/// not in auto mode, or the bar of auto mode switching talking on with it.
#[gpui::test]
fn without_auto_mode_there_is_no_bar_and_auto_mode_brings_no_talking(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    says(&mut setup, access_on());
    let events = told(&mut setup);

    setup.cx.dispatch_action(ToggleTalking);
    assert_eq!(asked(&mut setup), None);
    assert_eq!(decided(&events), []);
    assert!(note(&mut setup).contains('2'));

    setup.cx.dispatch_action(ToggleAutoMode);
    assert_eq!(asked(&mut setup), Some(Widening::AutoMode { pane: 2 }));
    confirm_lift(&mut setup);
    let said = decided(&events);
    assert!(
        said.iter()
            .all(|event| !matches!(event, WorkspaceEvent::Talking { .. })),
        "{said:?}"
    );
}

/// The production change this fails for: the mark of talking standing
/// without the auto mode it rests on, or a bar for it outliving that.
#[gpui::test]
fn talking_is_never_shown_without_auto_mode(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    // A state no gate gives: the window must not make anything of it.
    says(&mut setup, auto_in(&[], &[2]));
    assert!(!in_talking(&mut setup, 2));

    says(&mut setup, auto_in(&[2], &[]));
    setup.cx.dispatch_action(ToggleTalking);
    assert_eq!(asked(&mut setup), Some(Widening::Talking { pane: 2 }));
    // Auto mode of the pane ends while the bar stands: the bar goes.
    says(&mut setup, auto_in(&[], &[]));
    assert_eq!(asked(&mut setup), None);
}

/// The production change this fails for: the bar saying less than the two
/// things the user has to know before the yes.
#[gpui::test]
fn the_bar_says_what_mimir_cannot_know(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    says(&mut setup, auto_in(&[2], &[]));
    setup.cx.dispatch_action(ToggleTalking);
    assert!(painted_at(&mut setup, "lift-text").is_some());
    // The words of the bar, in both languages: that Mimir cannot read what
    // the program does, that the fixed list does not hold, and that a
    // prompt of the shell stays as it was.
    for (language, cannot_read, no_list, prompt) in [
        ("en", "cannot read", "does not hold there", "run_command"),
        ("de", "nicht lesen", "gilt dort nicht", "run_command"),
    ] {
        let said = rust_i18n::t!("lift.talking", locale = language, pane = 2);
        for words in [cannot_read, no_list, prompt, "rm"] {
            assert!(said.contains(words), "{language}: {words}");
        }
    }
}
