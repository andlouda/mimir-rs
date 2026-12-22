//! The question in a pane on a host whose login with a chosen key would
//! offer other keys of the user's SSH settings too (docs/SPEC.md, "Nur der
//! gewählte Schlüssel").

use std::cell::RefCell;
use std::rc::Rc;

use gpui::{Entity, Modifiers, TestAppContext, VisualContext, VisualTestContext};
use mimir_proto::ssh::{OnlyChosenBlocked, OtherKeysAnswer};
use mimir_term::Terminal;
use mimir_ui::terminal::{self, KeysChoice, TerminalView, TerminalViewEvent};

type Events = Rc<RefCell<Vec<TerminalViewEvent>>>;

fn open(cx: &mut TestAppContext) -> (Entity<TerminalView>, &mut VisualTestContext, Events) {
    cx.update(terminal::init);
    let terminal = Terminal::new(80, 24, 100);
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

fn said(events: &Events) -> Vec<TerminalViewEvent> {
    events
        .borrow()
        .iter()
        .filter(|event| !matches!(event, TerminalViewEvent::Resize { .. }))
        .cloned()
        .collect()
}

fn ask(
    view: &Entity<TerminalView>,
    cx: &mut VisualTestContext,
    blocked: Option<OnlyChosenBlocked>,
) {
    let offered = vec!["/home/me/.ssh/id_work".to_owned()];
    view.update(cx, |view, cx| view.ask_about_keys(offered, blocked, cx));
    cx.run_until_parked();
}

fn question(
    view: &Entity<TerminalView>,
    cx: &mut VisualTestContext,
) -> Option<(KeysChoice, Vec<KeysChoice>, bool)> {
    view.read_with(cx, |view, _| view.keys_question())
}

#[gpui::test]
fn the_question_names_the_keys_and_starts_on_the_chosen_key_alone(cx: &mut TestAppContext) {
    let (view, cx, events) = open(cx);
    ask(&view, cx, None);

    assert!(cx.debug_bounds("keys-question").is_some());
    assert!(cx.debug_bounds("keys-offered").is_some());
    assert!(cx.debug_bounds("keys-blocked").is_none());
    assert_eq!(
        question(&view, cx),
        Some((
            KeysChoice::OnlyChosen,
            vec![
                KeysChoice::OnlyChosen,
                KeysChoice::AsConfigured,
                KeysChoice::Cancel
            ],
            false
        ))
    );
    // Typing that was under way reaches neither the program nor an answer
    // that lets other keys in.
    cx.simulate_keystrokes("l s");
    assert_eq!(said(&events), []);

    cx.simulate_keystrokes("enter");
    assert_eq!(
        said(&events),
        [TerminalViewEvent::KeysAnswered {
            answer: Some(OtherKeysAnswer::OnlyChosen),
            always: false
        }]
    );
    assert!(question(&view, cx).is_none());
    assert!(cx.debug_bounds("keys-question").is_none());
}

#[gpui::test]
fn space_keeps_the_answer_and_the_arrows_reach_the_way_as_set_up(cx: &mut TestAppContext) {
    let (view, cx, events) = open(cx);
    ask(&view, cx, None);
    cx.simulate_keystrokes("right space");
    assert_eq!(
        question(&view, cx).map(|(choice, _, always)| (choice, always)),
        Some((KeysChoice::AsConfigured, true))
    );
    cx.simulate_keystrokes("enter");
    assert_eq!(
        said(&events),
        [TerminalViewEvent::KeysAnswered {
            answer: Some(OtherKeysAnswer::AsConfigured),
            always: true
        }]
    );
}

#[gpui::test]
fn where_the_chosen_key_alone_cannot_be_done_the_keyboard_starts_on_cancel(
    cx: &mut TestAppContext,
) {
    let (view, cx, events) = open(cx);
    ask(&view, cx, Some(OnlyChosenBlocked::JumpInSettings));

    assert!(cx.debug_bounds("keys-blocked").is_some());
    assert!(cx.debug_bounds("keys-answer-only").is_none());
    assert_eq!(
        question(&view, cx),
        Some((
            KeysChoice::Cancel,
            vec![KeysChoice::AsConfigured, KeysChoice::Cancel],
            false
        ))
    );
    // Cancel keeps nothing, even with "always" ticked.
    cx.simulate_keystrokes("space enter");
    assert_eq!(
        said(&events),
        [TerminalViewEvent::KeysAnswered {
            answer: None,
            always: false
        }]
    );
}

#[gpui::test]
fn escape_cancels_and_a_click_answers(cx: &mut TestAppContext) {
    let (view, cx, events) = open(cx);
    ask(&view, cx, None);
    cx.simulate_keystrokes("escape");
    assert_eq!(
        said(&events),
        [TerminalViewEvent::KeysAnswered {
            answer: None,
            always: false
        }]
    );

    events.borrow_mut().clear();
    ask(&view, cx, None);
    let as_configured = cx
        .debug_bounds("keys-answer-as-configured")
        .expect("offered");
    cx.simulate_click(as_configured.center(), Modifiers::none());
    assert_eq!(
        said(&events),
        [TerminalViewEvent::KeysAnswered {
            answer: Some(OtherKeysAnswer::AsConfigured),
            always: false
        }]
    );
}
