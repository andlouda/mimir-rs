//! Text from an input method in a terminal pane (docs/SPEC.md,
//! "Eingabemethoden (IME, Compose, tote Tasten)"; finding P5 of the audit of
//! portability): what it commits is typed input, what it composes is shown
//! and not sent, and no key is typed twice.
//!
//! GPUI's test window has no input method. Its one door to the input
//! handler an element registered is a key-down that nothing handled and
//! that carries text (`gpui-0.3.0/src/window.rs`, `dispatch_keystroke`):
//! [`commit`] sends such a key, one the pane makes no input of. That is the
//! way text goes on a real window too once the handler is called
//! (`replace_text_in_range`); what calls it there (`zwp_text_input_v3`,
//! XIM, the compose table) is not in reach of a test without a display and
//! an input method, and wants a try by hand.

use std::cell::RefCell;
use std::rc::Rc;

use gpui::{
    point, size, Bounds, Entity, Keystroke, Modifiers, TestAppContext, VisualContext,
    VisualTestContext,
};
use mimir_proto::ssh::{KnownHostsCheck, UnconfirmedWay, WayHop};
use mimir_term::Terminal;
use mimir_ui::answer_rest::ANSWER_REST;
use mimir_ui::terminal::{self, TerminalView, TerminalViewEvent};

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

/// The events but the sizes the pane reports when it is painted.
fn said(events: &Events) -> Vec<TerminalViewEvent> {
    events
        .borrow()
        .iter()
        .filter(|event| !matches!(event, TerminalViewEvent::Resize { .. }))
        .cloned()
        .collect()
}

/// Hands `text` to the input handler the focused element registered, the
/// way the window does it: as the text of a key-down nothing handled. The
/// key is one the pane makes no input of (Ctrl and a key without a control
/// character), so only the handler can have typed what arrives.
fn commit(cx: &mut VisualTestContext, text: &str) {
    let window = cx.update(|window, _| window.window_handle());
    cx.cx.dispatch_keystroke(
        window,
        Keystroke {
            modifiers: Modifiers {
                control: true,
                ..Modifiers::default()
            },
            key: "§".to_owned(),
            key_char: Some(text.to_owned()),
        },
    );
    cx.run_until_parked();
}

/// The same without the window: what the handler calls.
fn commit_to(view: &Entity<TerminalView>, cx: &mut VisualTestContext, text: &str) {
    view.update_in(cx, |view, window, cx| view.commit_text(text, window, cx));
    cx.run_until_parked();
}

fn way() -> UnconfirmedWay {
    UnconfirmedWay {
        host: WayHop {
            user: "dev".to_owned(),
            host: "build.example".to_owned(),
            port: 22,
        },
        jumps: Vec::new(),
        why: mimir_proto::ProfileRestriction::VaultLocked,
        known_hosts: KnownHostsCheck::NotChecked,
        last: None,
        shell_settings: None,
        shell_diff: None,
    }
}

/// The question is in view for as long as it takes no yes.
fn let_it_stand(cx: &mut VisualTestContext) {
    cx.update(|window, _| window.activate_window());
    cx.run_until_parked();
    cx.executor().advance_clock(ANSWER_REST);
    cx.run_until_parked();
}

/// Finding P5: committed text was lost, because the pane had no input
/// handler.
///
/// Fails without the `window.handle_input(..)` in `TerminalElement::paint`
/// (crates/mimir-ui/src/terminal.rs): nothing arrives.
#[gpui::test]
fn text_an_input_method_commits_is_typed_into_the_pane(cx: &mut TestAppContext) {
    let (_view, cx, events) = open(cx);

    commit(cx, "日本語");
    commit(cx, "^");

    assert_eq!(
        said(&events),
        [
            TerminalViewEvent::Input("日本語".as_bytes().to_vec()),
            TerminalViewEvent::Input(b"^".to_vec()),
        ]
    );
}

/// A key the pane made input of does not come a second time as its text.
///
/// Fails without `cx.stop_propagation()` after
/// `cx.emit(TerminalViewEvent::Input(bytes))` in `TerminalView::key_down`:
/// the window then hands the text of the key to the handler as well, and
/// every letter is typed twice.
#[gpui::test]
fn an_ordinary_key_is_typed_once(cx: &mut TestAppContext) {
    let (_view, cx, events) = open(cx);

    cx.simulate_keystrokes("l s space shift-a enter");

    let typed: Vec<u8> = said(&events)
        .into_iter()
        .flat_map(|event| match event {
            TerminalViewEvent::Input(bytes) => bytes,
            other => panic!("not input: {other:?}"),
        })
        .collect();
    assert_eq!(typed, b"ls A\r");
}

/// That text is being composed is shown, the text itself never (it may be
/// a password at a prompt that does not echo; finding WT-M10), and nothing
/// of it is sent; committing ends it.
///
/// Fails if `set_preedit` emitted its text as input, and (the last lines)
/// without `self.composing.take()` at the head of `commit_text`
/// (crates/mimir-ui/src/terminal/ime.rs).
#[gpui::test]
fn text_being_composed_is_shown_and_not_sent(cx: &mut TestAppContext) {
    let (view, cx, events) = open(cx);

    view.update(cx, |view, cx| view.set_preedit("にほ\nん", cx));
    cx.run_until_parked();

    // The pane knows that something is composed, and keeps nothing of it.
    assert!(view.read_with(cx, |view, _| view.composes()));
    assert_eq!(said(&events), []);

    commit_to(&view, cx, "日本");

    assert!(!view.read_with(cx, |view, _| view.composes()));
    assert_eq!(
        said(&events),
        [TerminalViewEvent::Input("日本".as_bytes().to_vec())]
    );

    // Broken off: nothing is sent, nothing stays.
    view.update(cx, |view, cx| view.set_preedit("^", cx));
    view.update(cx, |view, cx| view.clear_preedit(cx));
    commit_to(&view, cx, "");
    assert!(!view.read_with(cx, |view, _| view.composes()));
    assert_eq!(said(&events).len(), 1);
}

/// A key that types ends what a dead key had begun: the window system says
/// so by the key alone (a compose sequence that was completed).
///
/// Fails without `self.clear_preedit(cx)` in `TerminalView::key_down`.
#[gpui::test]
fn a_typed_key_ends_what_was_being_composed(cx: &mut TestAppContext) {
    let (view, cx, events) = open(cx);
    view.update(cx, |view, cx| view.set_preedit("^", cx));

    cx.simulate_keystrokes("a");

    assert!(!view.read_with(cx, |view, _| view.composes()));
    assert_eq!(said(&events), [TerminalViewEvent::Input(b"a".to_vec())]);
}

/// A pane without the keyboard composes nothing.
///
/// Fails without the `self.composing = None` in `preedit_for_frame`.
#[gpui::test]
fn a_pane_that_loses_the_keyboard_shows_no_composed_text(cx: &mut TestAppContext) {
    let (view, cx, _events) = open(cx);
    view.update(cx, |view, cx| view.set_preedit("にほ", cx));
    cx.run_until_parked();
    assert!(view.read_with(cx, |view, _| view.composes()));

    cx.update(|window, cx| {
        window.blur(cx);
        window.refresh();
    });
    cx.run_until_parked();

    assert!(!view.read_with(cx, |view, _| view.composes()));
}

/// Committed text is no answer: not to the question before a pane closes,
/// not to a held back paste, and in the question about the way it leads
/// back to "Cancel" as every other key does.
///
/// Fails without the `if self.asks_before_login() { .. return; }` and the
/// `if !self.takes_text() { return; }` in `commit_text`: the text reaches
/// the program under the question.
#[gpui::test]
fn committed_text_answers_no_question_and_passes_none(cx: &mut TestAppContext) {
    let (view, cx, events) = open(cx);

    view.update(cx, |view, cx| view.ask_to_close(false, true, cx));
    cx.run_until_parked();
    assert!(!view.read_with(cx, |view, _| view.takes_text()));
    commit_to(&view, cx, "y");
    view.update(cx, |view, cx| view.set_preedit("y", cx));
    assert_eq!(said(&events), []);
    assert!(!view.read_with(cx, |view, _| view.composes()));
    assert!(view.read_with(cx, |view, _| view.close_choice().is_some()));
    view.update(cx, |view, cx| view.drop_close_question(cx));

    view.update(cx, |view, cx| view.ask_to_paste("one\ntwo".into(), cx));
    cx.run_until_parked();
    commit_to(&view, cx, "y");
    assert_eq!(said(&events), []);
    assert!(view.read_with(cx, |view, _| view.held_back_paste().is_some()));
    cx.simulate_keystrokes("escape");
    assert_eq!(said(&events), []);

    view.update(cx, |view, cx| view.ask_about_way(way(), cx));
    let_it_stand(cx);
    cx.simulate_keystrokes("shift-c");
    assert_eq!(
        view.read_with(cx, |view, _| view.way_question()),
        Some(true)
    );
    commit_to(&view, cx, "接続");
    assert_eq!(
        view.read_with(cx, |view, _| view.way_question()),
        Some(false),
        "back on Cancel"
    );
    assert_eq!(said(&events), []);
    cx.simulate_keystrokes("enter");
    assert_eq!(
        said(&events),
        [TerminalViewEvent::WayAnswered { connect: false }]
    );

    // With no question left the pane takes text again.
    events.borrow_mut().clear();
    assert!(view.read_with(cx, |view, _| view.takes_text()));
    commit_to(&view, cx, "x");
    assert_eq!(said(&events), [TerminalViewEvent::Input(b"x".to_vec())]);
}

/// Committed text with a line break, an escape or of a length nobody types
/// is a paste: the owner's rules for a paste decide, and nothing is typed.
///
/// Fails without the `request_paste` branch in `commit_text`: the line
/// break arrives as typed input.
#[gpui::test]
fn committed_text_with_a_control_character_is_a_paste(cx: &mut TestAppContext) {
    let (_view, cx, events) = open(cx);
    let long = "あ".repeat(terminal::MAX_TYPED / 3 + 1);

    commit(cx, "ls\nrm -r x");
    commit(cx, "a\x1b[2Jb");
    commit(cx, &long);

    assert_eq!(
        said(&events),
        [
            TerminalViewEvent::Paste {
                text: "ls\nrm -r x".to_owned(),
                confirmed: false
            },
            TerminalViewEvent::Paste {
                text: "a\x1b[2Jb".to_owned(),
                confirmed: false
            },
            TerminalViewEvent::Paste {
                text: long,
                confirmed: false
            },
        ]
    );
}

/// The window of the candidates is told the cell of the cursor, also of a
/// cursor the program hides, and the cell at the lower left while the
/// cursor is not in view.
///
/// Fails if `input_cell` asked `cursor_visible()` as the painted cursor
/// does (then the second block has no cell at the cursor), or without the
/// `else` that names the lower left.
#[gpui::test]
fn the_input_method_is_told_the_cell_of_the_cursor(cx: &mut TestAppContext) {
    let (view, cx, _events) = open(cx);
    let cell = |view: &Entity<TerminalView>,
                cx: &mut VisualTestContext,
                row: usize,
                column: usize| {
        let geometry = view.read_with(cx, |view, _| view.geometry()).unwrap();
        Bounds::new(
            point(
                geometry.bounds.origin.x + geometry.cell_width * column,
                geometry.bounds.origin.y + geometry.line_height * row,
            ),
            size(geometry.cell_width, geometry.line_height),
        )
    };
    let area = |view: &Entity<TerminalView>, cx: &mut VisualTestContext| {
        view.read_with(cx, |view, _| view.input_method_area())
    };

    view.update(cx, |view, cx| view.feed(b"one\r\n$ ab", cx));
    cx.run_until_parked();
    assert_eq!(area(&view, cx), Some(cell(&view, cx, 1, 4)));

    view.update(cx, |view, cx| view.feed(b"\x1b[?25l", cx));
    cx.run_until_parked();
    assert_eq!(area(&view, cx), Some(cell(&view, cx, 1, 4)));

    // Scrolled back far enough, the cursor's row is below the view.
    view.update(cx, |view, cx| {
        for line in 0..200 {
            view.feed(format!("line {line}\r\n").as_bytes(), cx);
        }
    });
    cx.run_until_parked();
    let rows = view.read_with(cx, |view, _| view.terminal().screen_lines());
    view.update(cx, |view, cx| view.scroll_display(rows as i32, cx));
    cx.run_until_parked();
    assert_eq!(area(&view, cx), Some(cell(&view, cx, rows - 1, 0)));
}
