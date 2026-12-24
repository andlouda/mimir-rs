//! The workspace: lifting the isolation of a pane and letting simple AI
//! commands run unasked never happen at one key press or click
//! (`docs/SPEC.md`, "Aufheben braucht eine Bestätigung"; finding T2 of the
//! threat model, 24 December 2026). The window asks first, says what AI
//! clients will reach, takes a yes only after the rest of every question,
//! and tells its owner how the yes came, for the audit log.
//!
//! The fake core and the helpers are shared with the other
//! `workspace_*.rs` programs; not every program uses every one of them.
#![allow(dead_code, unused_imports)]

include!("support/workspace.rs");

use mimir_core::access::{AnswerWay, Confirmed, DeveloperMode, PaneSite};
use mimir_ui::workspace::ToggleSimpleCommands;

fn lift_asked(setup: &mut Setup) -> Option<(PaneId, Confirmed)> {
    setup
        .workspace
        .read_with(setup.cx, |workspace, _| workspace.lift_asked())
}

/// Lets the bar stand in the active window for as long as it takes no yes.
fn let_the_bar_rest(setup: &mut Setup) {
    setup.cx.update(|window, _| window.activate_window());
    setup.cx.run_until_parked();
    setup
        .cx
        .executor()
        .advance_clock(mimir_ui::workspace::ANSWER_REST);
    setup.cx.run_until_parked();
}

/// The finding. Fails if `Workspace::isolate_by_user` lifts without asking
/// `lift_is_confirmed` (one Ctrl+Shift+I then ends the isolation).
#[gpui::test]
fn one_key_press_does_not_end_an_isolation(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    let events = told(&mut setup);
    // Isolating is one key press, as ever.
    setup.cx.simulate_keystrokes("ctrl-shift-i");
    assert_eq!(isolated(&mut setup), [2]);
    assert_eq!(lift_asked(&mut setup), None);

    setup.cx.simulate_keystrokes("ctrl-shift-i");
    setup.cx.run_until_parked();

    // Still isolated: the window asks, and says for which pane.
    assert_eq!(isolated(&mut setup), [2]);
    assert_eq!(
        lift_asked(&mut setup),
        Some((PaneId(2), Confirmed::IsolationLifted))
    );
    assert!(setup.cx.debug_bounds("lift").is_some());
    // Pressed again, and again: nothing is confirmed by asking.
    setup.cx.simulate_keystrokes("ctrl-shift-i ctrl-shift-i");
    assert_eq!(isolated(&mut setup), [2]);
    // A yes that comes at once, on the heels of the key that asked, does
    // not count: the bar has not stood.
    setup.cx.simulate_keystrokes("ctrl-shift-y ctrl-shift-y");
    setup.cx.run_until_parked();
    assert_eq!(isolated(&mut setup), [2]);
    assert!(lift_asked(&mut setup).is_some());

    // After its rest the key for yes ends the isolation, and the owner
    // hears how the yes came before it hears of the change.
    let_the_bar_rest(&mut setup);
    setup.cx.simulate_keystrokes("ctrl-shift-y");
    setup.cx.run_until_parked();
    assert_eq!(isolated(&mut setup), Vec::<u64>::new());
    assert_eq!(lift_asked(&mut setup), None);
    assert!(setup.cx.debug_bounds("lift").is_none());
    assert_eq!(
        *events.borrow(),
        [
            WorkspaceEvent::Isolated {
                pane: PaneId(2),
                isolated: true
            },
            confirmed_by_key(2, Confirmed::IsolationLifted),
            WorkspaceEvent::Isolated {
                pane: PaneId(2),
                isolated: false
            },
        ]
    );
    // Nothing of this is input for a program.
    assert!(!typed_into_a_pane(&setup.core.take()));
}

/// The safe answer needs nothing and waits for nothing; a click says yes
/// as the key does, and the owner hears that it was a click.
#[gpui::test]
fn no_takes_the_bar_away_at_once_and_a_click_after_its_rest_says_yes(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    setup.cx.dispatch_action(ToggleIsolation);
    let events = told(&mut setup);

    // The key for no, at once.
    setup.cx.dispatch_action(ToggleIsolation);
    setup.cx.simulate_keystrokes("ctrl-shift-n");
    assert_eq!(lift_asked(&mut setup), None);
    assert_eq!(isolated(&mut setup), [2]);

    // The button for no, at once.
    setup.cx.dispatch_action(ToggleIsolation);
    setup.cx.run_until_parked();
    press(&mut setup, "lift-keep");
    assert_eq!(lift_asked(&mut setup), None);
    assert_eq!(isolated(&mut setup), [2]);

    // The button for yes: not before the bar has stood.
    setup.cx.dispatch_action(ToggleIsolation);
    setup.cx.run_until_parked();
    press(&mut setup, "lift-confirm");
    press(&mut setup, "lift-confirm");
    assert_eq!(isolated(&mut setup), [2]);
    let_the_bar_rest(&mut setup);
    press(&mut setup, "lift-confirm");
    assert_eq!(isolated(&mut setup), Vec::<u64>::new());
    assert_eq!(
        *events.borrow(),
        [
            WorkspaceEvent::Confirmed {
                pane: PaneId(2),
                what: Confirmed::IsolationLifted,
                way: AnswerWay::Click,
            },
            WorkspaceEvent::Isolated {
                pane: PaneId(2),
                isolated: false
            },
        ]
    );
}

/// Fails if `toggle_simple_commands_of` asks the gate to switch on without
/// asking `lift_is_confirmed` first. Switching off is one press.
#[gpui::test]
fn one_key_press_does_not_let_simple_commands_run_unasked(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    let events = told(&mut setup);

    setup.cx.dispatch_action(ToggleSimpleCommands);
    setup.cx.dispatch_action(ToggleSimpleCommands);
    setup.cx.run_until_parked();

    assert_eq!(*events.borrow(), []);
    assert_eq!(
        lift_asked(&mut setup),
        Some((PaneId(2), Confirmed::SimpleCommandsUnasked))
    );
    let_the_bar_rest(&mut setup);
    setup.cx.simulate_keystrokes("ctrl-shift-y");
    setup.cx.run_until_parked();
    assert_eq!(
        *events.borrow(),
        [
            confirmed_by_key(2, Confirmed::SimpleCommandsUnasked),
            simple_commands_asked(2, true, PaneSite::Local),
        ]
    );

    // The gate says it is on; asking again is one key press, and the
    // window asks nobody.
    gate_says(&mut setup, &[2], DeveloperMode::default());
    setup.cx.dispatch_action(ToggleSimpleCommands);
    assert_eq!(lift_asked(&mut setup), None);
    assert_eq!(
        events.borrow().last(),
        Some(&simple_commands_asked(2, false, PaneSite::Local))
    );
}

/// The bar goes by itself, as a no, and with its pane: no yes waits for a
/// key press an hour later. Fails if `ask_to_lift` starts no clock.
#[gpui::test]
fn the_bar_goes_with_its_time_and_with_its_pane(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    setup.cx.dispatch_action(ToggleIsolation);
    setup.cx.dispatch_action(ToggleIsolation);
    assert!(lift_asked(&mut setup).is_some());

    setup
        .cx
        .executor()
        .advance_clock(std::time::Duration::from_secs(61));
    setup.cx.run_until_parked();

    assert_eq!(lift_asked(&mut setup), None);
    setup.cx.simulate_keystrokes("ctrl-shift-y");
    assert_eq!(isolated(&mut setup), [2]);

    // Asked again, and the pane closes: the bar goes with it.
    setup.cx.dispatch_action(ToggleIsolation);
    assert!(lift_asked(&mut setup).is_some());
    setup.event(Event::PaneClosed { pane: PaneId(2) });
    assert_eq!(lift_asked(&mut setup), None);
}
