//! The question in a pane before it is closed while a program may still run
//! in it (docs/SPEC.md, "Keine verlorenen Sitzungen").

use std::cell::RefCell;
use std::rc::Rc;

use gpui::{Entity, Modifiers, TestAppContext, VisualContext, VisualTestContext};
use mimir_term::Terminal;
use mimir_ui::terminal::{self, CloseChoice, TerminalView, TerminalViewEvent};

type Events = Rc<RefCell<Vec<TerminalViewEvent>>>;

fn open(cx: &mut TestAppContext) -> (Entity<TerminalView>, &mut VisualTestContext, Events) {
    cx.update(terminal::init);
    let mut terminal = Terminal::new(80, 24, 100);
    terminal.feed(b"$ claude");
    let (view, cx) = cx.add_window_view(|_window, cx| TerminalView::new(terminal, cx));
    let events = Events::default();
    cx.update(|_, cx| {
        let events = events.clone();
        cx.subscribe(&view, move |_, event: &TerminalViewEvent, _| {
            events.borrow_mut().push(event.clone())
        })
        .detach();
    });
    cx.focus(&view);
    cx.run_until_parked();
    (view, cx, events)
}

/// The events but the sizes the pane reports when it is painted.
fn said(events: &Events) -> Vec<TerminalViewEvent> {
    events
        .borrow()
        .iter()
        .filter(|event| !matches!(event, TerminalViewEvent::Resize { .. }))
        .cloned()
        .collect()
}

fn ask(view: &Entity<TerminalView>, cx: &mut VisualTestContext, detach: bool) {
    view.update(cx, |view, cx| view.ask_to_close(detach, true, cx));
    cx.run_until_parked();
}

fn choice(view: &Entity<TerminalView>, cx: &mut VisualTestContext) -> Option<CloseChoice> {
    view.read_with(cx, |view, _| view.close_choice())
}

#[gpui::test]
fn the_question_stands_in_the_pane_and_starts_on_cancel(cx: &mut TestAppContext) {
    let (view, cx, events) = open(cx);
    assert!(cx.debug_bounds("close-question").is_none());

    ask(&view, cx, false);

    assert!(cx.debug_bounds("close-question").is_some());
    assert!(cx.debug_bounds("close-answer-close").is_some());
    assert!(cx.debug_bounds("close-answer-cancel").is_some());
    // Without a session to keep there is nothing to detach.
    assert!(cx.debug_bounds("close-answer-detach").is_none());
    assert_eq!(choice(&view, cx), Some(CloseChoice::Cancel));
    assert_eq!(
        view.read_with(cx, |view, _| view.close_choices()),
        [CloseChoice::Close, CloseChoice::Cancel]
    );
    assert_eq!(said(&events), []);
}

#[gpui::test]
fn enter_on_the_fresh_question_closes_nothing(cx: &mut TestAppContext) {
    let (view, cx, events) = open(cx);
    ask(&view, cx, true);

    // Typing that was under way when the question came: the letters and
    // Enter reach neither the program nor the answer "Close".
    cx.simulate_keystrokes("l s enter");

    assert_eq!(said(&events), []);
    assert_eq!(choice(&view, cx), None, "Enter took Cancel");
    assert!(cx.debug_bounds("close-question").is_none());
    // Afterwards keys reach the program again.
    cx.simulate_keystrokes("x");
    assert_eq!(said(&events), [TerminalViewEvent::Input(b"x".to_vec())]);
}

#[gpui::test]
fn escape_cancels_the_question(cx: &mut TestAppContext) {
    let (view, cx, events) = open(cx);
    ask(&view, cx, true);
    cx.simulate_keystrokes("left");

    cx.simulate_keystrokes("escape");

    assert_eq!(said(&events), []);
    assert_eq!(choice(&view, cx), None);
}

#[gpui::test]
fn close_is_chosen_only_after_the_keyboard_was_moved_to_it(cx: &mut TestAppContext) {
    let (view, cx, events) = open(cx);
    ask(&view, cx, true);

    cx.simulate_keystrokes("left");
    assert_eq!(choice(&view, cx), Some(CloseChoice::Detach));
    cx.simulate_keystrokes("left");
    assert_eq!(choice(&view, cx), Some(CloseChoice::Close));
    // At the end the keyboard stays where it is.
    cx.simulate_keystrokes("left");
    assert_eq!(choice(&view, cx), Some(CloseChoice::Close));
    assert_eq!(said(&events), [], "moving chooses nothing");

    cx.simulate_keystrokes("enter");

    assert_eq!(said(&events), [TerminalViewEvent::CloseConfirmed]);
    assert_eq!(choice(&view, cx), None);
}

/// Finding Q9 of the sixth review: Up and then Enter runs the last command
/// once more in a shell; typed while the question comes, it closes nothing.
///
/// On the old code Up moved from "Cancel" to the answer before it.
#[gpui::test]
fn up_and_enter_close_nothing(cx: &mut TestAppContext) {
    let (view, cx, events) = open(cx);
    for detach in [true, false] {
        ask(&view, cx, detach);
        cx.simulate_keystrokes("up down up");
        assert_eq!(choice(&view, cx), Some(CloseChoice::Cancel));
        cx.simulate_keystrokes("enter");
        assert_eq!(said(&events), []);
        assert_eq!(choice(&view, cx), None);
    }
}

#[gpui::test]
fn tab_goes_round_the_answers(cx: &mut TestAppContext) {
    let (view, cx, _events) = open(cx);
    ask(&view, cx, true);

    cx.simulate_keystrokes("tab");
    assert_eq!(choice(&view, cx), Some(CloseChoice::Close));
    cx.simulate_keystrokes("tab");
    assert_eq!(choice(&view, cx), Some(CloseChoice::Detach));
    cx.simulate_keystrokes("shift-tab");
    assert_eq!(choice(&view, cx), Some(CloseChoice::Close));
    cx.simulate_keystrokes("shift-tab");
    assert_eq!(choice(&view, cx), Some(CloseChoice::Cancel));
}

#[gpui::test]
fn detach_is_chosen_with_the_keys_or_a_click(cx: &mut TestAppContext) {
    let (view, cx, events) = open(cx);
    ask(&view, cx, true);
    cx.simulate_keystrokes("left enter");
    assert_eq!(said(&events), [TerminalViewEvent::DetachRequested]);

    events.borrow_mut().clear();
    ask(&view, cx, true);
    let detach = cx
        .debug_bounds("close-answer-detach")
        .expect("detach is offered");
    cx.simulate_click(detach.center(), Modifiers::none());

    assert_eq!(said(&events), [TerminalViewEvent::DetachRequested]);
    assert_eq!(choice(&view, cx), None);
}

#[gpui::test]
fn a_click_on_close_or_cancel_answers_the_question(cx: &mut TestAppContext) {
    let (view, cx, events) = open(cx);
    ask(&view, cx, false);
    let cancel = cx.debug_bounds("close-answer-cancel").expect("cancel");
    cx.simulate_click(cancel.center(), Modifiers::none());
    assert_eq!(said(&events), []);
    assert_eq!(choice(&view, cx), None);

    ask(&view, cx, false);
    let close = cx.debug_bounds("close-answer-close").expect("close");
    cx.simulate_click(close.center(), Modifiers::none());
    assert_eq!(said(&events), [TerminalViewEvent::CloseConfirmed]);
}
