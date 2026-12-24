//! The workspace: lifting the isolation of a pane and letting simple AI
//! commands run unasked never happen at one key press or click
//! (`docs/SPEC.md`, "Aufheben braucht eine Bestätigung"; finding T2 of the
//! threat model, 24 December 2026). The window asks first, says what AI
//! clients will reach, takes a yes only after the rest of every question,
//! and tells its owner how the yes came, for the audit log. The bar has an
//! answer of its own: a click, never the keys of the questions of AI
//! clients (finding GF-M1 of the review of the branch).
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

/// The finding of T2. Fails if `Workspace::isolate_by_user` lifts without
/// asking `lift_is_confirmed` (one Ctrl+Shift+I then ends the isolation).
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
    setup.cx.run_until_parked();
    assert_eq!(isolated(&mut setup), [2]);
    // A click on the yes that comes at once, on the heels of the key that
    // asked, does not count: the bar has not stood.
    press(&mut setup, "lift-confirm");
    press(&mut setup, "lift-confirm");
    assert_eq!(isolated(&mut setup), [2]);
    assert!(lift_asked(&mut setup).is_some());

    // After its rest the click ends the isolation, and the owner hears
    // how the yes came before it hears of the change.
    let_the_bar_rest(&mut setup);
    press(&mut setup, "lift-confirm");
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
            confirmed_by_click(2, Confirmed::IsolationLifted),
            WorkspaceEvent::Isolated {
                pane: PaneId(2),
                isolated: false
            },
        ]
    );
    // Nothing of this is input for a program.
    assert!(!typed_into_a_pane(&setup.core.take()));
}

/// Finding GF-M1: the bar takes no key at all, rested or not. Fails if
/// `allow_ai` or `refuse_ai` hands a key press to `answer_lift` again.
#[gpui::test]
fn the_keys_of_the_questions_of_clients_do_not_answer_the_bar(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    setup.cx.dispatch_action(ToggleIsolation);
    setup.cx.dispatch_action(ToggleIsolation);
    setup.cx.run_until_parked();
    let_the_bar_rest(&mut setup);

    setup.cx.simulate_keystrokes("ctrl-shift-y");
    setup.cx.run_until_parked();
    assert_eq!(isolated(&mut setup), [2]);
    assert!(lift_asked(&mut setup).is_some());

    // Nor does the key for no take it away: it is not this bar's.
    setup.cx.simulate_keystrokes("ctrl-shift-n");
    setup.cx.run_until_parked();
    assert!(lift_asked(&mut setup).is_some());
}

/// Finding GF-M1, forward: a client keeps a question standing, rested and
/// read; the user asks to lift an isolation and presses the key for yes.
/// Neither is answered by that key, the yes of the bar is not even
/// offered while the question stands, and once the question is answered
/// (by a click) the bar rests anew. Fails if the keys reach the question
/// while the bar stands, or the bar offers its yes beside a question.
#[gpui::test]
fn a_yes_for_the_bar_does_not_answer_a_clients_question_that_stands(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    setup.cx.dispatch_action(ToggleIsolation);
    let mut verdict = ask_the_user(&mut setup, 1, Tool::SendEnter { pane: 1 });
    let_the_question_be_read(&mut setup);

    setup.cx.dispatch_action(ToggleIsolation);
    setup.cx.run_until_parked();
    let_the_bar_rest(&mut setup);
    setup.cx.simulate_keystrokes("ctrl-shift-y");
    setup.cx.run_until_parked();

    // The client's call was not allowed, and the isolation stands.
    assert_eq!(answered(&mut verdict), None);
    assert_eq!(isolated(&mut setup), [2]);
    assert!(lift_asked(&mut setup).is_some());
    // The bar is there and says to answer the question first; its yes is
    // not.
    assert!(setup.cx.debug_bounds("lift").is_some());
    assert!(setup.cx.debug_bounds("lift-confirm").is_none());
    let offered = setup
        .workspace
        .read_with(setup.cx, |workspace, _| workspace.lift_is_offered());
    assert!(!offered);

    // The user refuses the question with a click: now the yes of the bar
    // is offered, and it has to rest anew.
    press(&mut setup, "ai-question-refuse");
    assert_eq!(answered(&mut verdict), Some(false));
    press(&mut setup, "lift-confirm");
    press(&mut setup, "lift-confirm");
    assert_eq!(isolated(&mut setup), [2]);
    let_the_bar_rest(&mut setup);
    press(&mut setup, "lift-confirm");
    assert_eq!(isolated(&mut setup), Vec::<u64>::new());
}

/// Finding GF-M1, reverse: the bar stands, a client's question stands, the
/// user presses the key for yes, and the client takes its question back a
/// moment before. The key lifts nothing. Fails if the keys of the
/// questions answer the bar once no question stands.
#[gpui::test]
fn a_yes_for_a_clients_question_that_was_taken_back_does_not_answer_the_bar(
    cx: &mut TestAppContext,
) {
    let mut setup = open_two(cx);
    setup.cx.dispatch_action(ToggleIsolation);
    setup.cx.dispatch_action(ToggleIsolation);
    setup.cx.run_until_parked();
    let _verdict = ask_the_user(&mut setup, 7, Tool::SendEnter { pane: 1 });
    let_the_question_be_read(&mut setup);
    let_the_bar_rest(&mut setup);

    // The client goes; its question leaves the window.
    setup
        .workspace
        .update_in(setup.cx, |workspace, window, cx| {
            workspace.handle_ask(Ask::Withdraw { id: 7 }, window, cx)
        });
    setup.cx.run_until_parked();
    setup.cx.simulate_keystrokes("ctrl-shift-y");
    setup.cx.run_until_parked();

    assert_eq!(isolated(&mut setup), [2]);
    assert!(lift_asked(&mut setup).is_some());
    // And a click right then does not count either: the questions
    // changed, so the bar rests anew.
    press(&mut setup, "lift-confirm");
    press(&mut setup, "lift-confirm");
    assert_eq!(isolated(&mut setup), [2]);
}

/// While the bar stands, a client's question takes no key; it is answered
/// by a click. Fails if `allow_ai` answers a question while a bar stands.
#[gpui::test]
fn a_clients_question_takes_no_key_while_the_bar_stands(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    setup.cx.dispatch_action(ToggleIsolation);
    setup.cx.dispatch_action(ToggleIsolation);
    setup.cx.run_until_parked();
    let mut verdict = ask_the_user(&mut setup, 1, Tool::SendEnter { pane: 1 });
    let_the_question_be_read(&mut setup);

    setup.cx.simulate_keystrokes("ctrl-shift-y");
    setup.cx.run_until_parked();
    assert_eq!(answered(&mut verdict), None);

    // The user leaves the bar as it is: the keys are the question's again.
    press(&mut setup, "lift-keep");
    assert_eq!(lift_asked(&mut setup), None);
    let_the_question_be_read(&mut setup);
    setup.cx.simulate_keystrokes("ctrl-shift-y");
    setup.cx.run_until_parked();
    assert_eq!(answered(&mut verdict), Some(true));
    assert_eq!(isolated(&mut setup), [2]);
}

/// The safe answer needs nothing and waits for nothing.
#[gpui::test]
fn no_takes_the_bar_away_at_once(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    setup.cx.dispatch_action(ToggleIsolation);
    let events = told(&mut setup);

    setup.cx.dispatch_action(ToggleIsolation);
    setup.cx.run_until_parked();
    press(&mut setup, "lift-keep");

    assert_eq!(lift_asked(&mut setup), None);
    assert_eq!(isolated(&mut setup), [2]);
    assert_eq!(*events.borrow(), []);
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
    press(&mut setup, "lift-confirm");
    assert_eq!(
        *events.borrow(),
        [
            confirmed_by_click(2, Confirmed::SimpleCommandsUnasked),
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
/// click an hour later. Fails if `ask_to_lift` starts no clock.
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
    assert!(setup.cx.debug_bounds("lift-confirm").is_none());
    assert_eq!(isolated(&mut setup), [2]);

    // Asked again, and the pane closes: the bar goes with it.
    setup.cx.dispatch_action(ToggleIsolation);
    assert!(lift_asked(&mut setup).is_some());
    setup.event(Event::PaneClosed { pane: PaneId(2) });
    assert_eq!(lift_asked(&mut setup), None);
}
