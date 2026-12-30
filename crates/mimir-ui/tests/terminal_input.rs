//! The terminal pane as its owner sees it: key presses, paste requests and
//! the size that fits arrive as events. Nothing here talks to a program.

use std::cell::RefCell;
use std::rc::Rc;

use gpui::{
    px, size, ClipboardItem, Entity, Modifiers, MouseButton, TestAppContext, VisualContext,
    VisualTestContext,
};
use mimir_term::Terminal;
use mimir_ui::terminal::{self, TerminalView, TerminalViewEvent};

type Events = Rc<RefCell<Vec<TerminalViewEvent>>>;

fn open(
    cx: &mut TestAppContext,
    terminal: Terminal,
) -> (Entity<TerminalView>, &mut VisualTestContext, Events) {
    cx.update(terminal::init);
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
    (view, cx, events)
}

fn input(events: &Events) -> Vec<u8> {
    events
        .borrow()
        .iter()
        .flat_map(|event| match event {
            TerminalViewEvent::Input(bytes) => bytes.clone(),
            _ => Vec::new(),
        })
        .collect()
}

/// The paste requests so far: the text and whether the user confirmed it.
fn pastes(events: &Events) -> Vec<(String, bool)> {
    events
        .borrow()
        .iter()
        .filter_map(|event| match event {
            TerminalViewEvent::Paste { text, confirmed } => Some((text.clone(), *confirmed)),
            _ => None,
        })
        .collect()
}

#[gpui::test]
fn typed_keys_are_input_for_the_program(cx: &mut TestAppContext) {
    let (_view, cx, events) = open(cx, Terminal::new(80, 24, 100));

    cx.simulate_keystrokes("l s space shift-a enter");

    assert_eq!(input(&events), b"ls A\r");
}

#[gpui::test]
fn control_and_cursor_keys_are_encoded(cx: &mut TestAppContext) {
    let (_view, cx, events) = open(cx, Terminal::new(80, 24, 100));

    cx.simulate_keystrokes("ctrl-c up shift-tab alt-b");

    assert_eq!(input(&events), b"\x03\x1b[A\x1b[Z\x1bb");
}

#[gpui::test]
fn cursor_keys_follow_the_mode_the_program_set(cx: &mut TestAppContext) {
    let (view, cx, events) = open(cx, Terminal::new(80, 24, 100));
    view.update(cx, |view, cx| view.feed(b"\x1b[?1h", cx));

    cx.simulate_keystrokes("up");

    assert_eq!(input(&events), b"\x1bOA");
}

#[gpui::test]
fn keys_with_the_super_key_are_left_to_the_desktop(cx: &mut TestAppContext) {
    let (_view, cx, events) = open(cx, Terminal::new(80, 24, 100));

    cx.simulate_keystrokes("cmd-a cmd-enter");

    assert_eq!(*events.borrow(), []);
}

#[gpui::test]
fn typing_brings_the_live_screen_back(cx: &mut TestAppContext) {
    let mut terminal = Terminal::new(80, 24, 1000);
    for line in 0..100 {
        terminal.feed(format!("line {line}\r\n").as_bytes());
    }
    let (view, cx, _events) = open(cx, terminal);
    view.update(cx, |view, cx| view.scroll_display(30, cx));
    assert_eq!(
        view.read_with(cx, |view, _| view.terminal().display_offset()),
        30
    );

    cx.simulate_keystrokes("x");

    assert_eq!(
        view.read_with(cx, |view, _| view.terminal().display_offset()),
        0
    );
}

#[gpui::test]
fn the_pane_asks_for_the_size_that_fits(cx: &mut TestAppContext) {
    let (view, cx, events) = open(cx, Terminal::new(80, 24, 100));
    let fitting = |cx: &mut VisualTestContext| {
        let geometry = view.read_with(cx, |view, _| view.geometry()).unwrap();
        let columns = (geometry.bounds.size.width / geometry.cell_width).floor() as u16;
        let rows = (geometry.bounds.size.height / geometry.line_height).floor() as u16;
        (columns, rows, geometry)
    };
    let (columns, rows, _) = fitting(cx);
    assert!(columns > 100 && rows > 30, "the test window is large");
    assert_eq!(
        view.read_with(cx, |view, _| view.fitting_size()),
        Some((columns, rows))
    );

    cx.simulate_resize(size(px(500.), px(300.)));

    let (columns, rows, geometry) = fitting(cx);
    assert_eq!(
        events.borrow().last(),
        Some(&TerminalViewEvent::Resize {
            columns,
            rows,
            cell_width: f32::from(geometry.cell_width).round() as u16,
            cell_height: f32::from(geometry.line_height).round() as u16,
        })
    );
    assert!(columns < 100 && rows < 30);
}

#[gpui::test]
fn the_same_size_is_asked_for_only_once(cx: &mut TestAppContext) {
    let (view, cx, events) = open(cx, Terminal::new(80, 24, 100));
    cx.simulate_resize(size(px(500.), px(300.)));
    let resizes = |events: &Events| {
        events
            .borrow()
            .iter()
            .filter(|event| matches!(event, TerminalViewEvent::Resize { .. }))
            .count()
    };
    assert_eq!(resizes(&events), 1);

    // Repaints without a change of size.
    view.update(cx, |view, cx| view.feed(b"hello", cx));
    cx.simulate_keystrokes("x");

    assert_eq!(resizes(&events), 1);
}

#[gpui::test]
fn ctrl_shift_v_asks_to_paste_the_clipboard(cx: &mut TestAppContext) {
    let (_view, cx, events) = open(cx, Terminal::new(80, 24, 100));
    cx.write_to_clipboard(ClipboardItem::new_string("one\ntwo".into()));

    cx.simulate_keystrokes("ctrl-shift-v");

    assert_eq!(pastes(&events), [("one\ntwo".to_owned(), false)]);
    assert_eq!(input(&events), b"", "the key itself is not typed");
}

#[gpui::test]
fn an_empty_clipboard_pastes_nothing(cx: &mut TestAppContext) {
    let (_view, cx, events) = open(cx, Terminal::new(80, 24, 100));

    cx.simulate_keystrokes("ctrl-shift-v");

    assert_eq!(*events.borrow(), []);
}

#[gpui::test]
fn a_middle_click_asks_to_paste_the_primary_selection(cx: &mut TestAppContext) {
    let (view, cx, events) = open(cx, Terminal::new(80, 24, 100));
    cx.update(|_, cx| cx.write_to_primary(ClipboardItem::new_string("selected".into())));
    cx.write_to_clipboard(ClipboardItem::new_string("copied".into()));
    let position = view
        .read_with(cx, |view, _| view.geometry())
        .unwrap()
        .cell_center(3, 3);

    cx.simulate_mouse_down(position, MouseButton::Middle, Modifiers::none());
    cx.simulate_mouse_up(position, MouseButton::Middle, Modifiers::none());

    assert_eq!(pastes(&events), [("selected".to_owned(), false)]);
}

#[gpui::test]
fn a_held_back_paste_is_shown_as_a_question(cx: &mut TestAppContext) {
    let (view, cx, _events) = open(cx, Terminal::new(80, 24, 100));
    assert!(cx.debug_bounds("paste-question").is_none());

    view.update(cx, |view, cx| view.ask_to_paste("one\ntwo".into(), cx));

    assert_eq!(
        view.read_with(cx, |view, _| view.held_back_paste().map(str::to_owned)),
        Some("one\ntwo".to_owned())
    );
    assert!(cx.debug_bounds("paste-question").is_some());
}

#[gpui::test]
fn enter_sends_a_held_back_paste_as_confirmed(cx: &mut TestAppContext) {
    let (view, cx, events) = open(cx, Terminal::new(80, 24, 100));
    view.update(cx, |view, cx| view.ask_to_paste("one\ntwo".into(), cx));

    cx.simulate_keystrokes("enter");

    assert_eq!(pastes(&events), [("one\ntwo".to_owned(), true)]);
    assert_eq!(input(&events), b"", "the Enter is the answer, not input");
    assert!(view.read_with(cx, |view, _| view.held_back_paste().is_none()));
    assert!(cx.debug_bounds("paste-question").is_none());
}

#[gpui::test]
fn escape_drops_a_held_back_paste(cx: &mut TestAppContext) {
    let (view, cx, events) = open(cx, Terminal::new(80, 24, 100));
    view.update(cx, |view, cx| view.ask_to_paste("one\ntwo".into(), cx));

    cx.simulate_keystrokes("escape");

    assert_eq!(*events.borrow(), []);
    assert!(view.read_with(cx, |view, _| view.held_back_paste().is_none()));
}

#[gpui::test]
fn nothing_else_gets_through_while_a_paste_is_held_back(cx: &mut TestAppContext) {
    let (view, cx, events) = open(cx, Terminal::new(80, 24, 100));
    view.update(cx, |view, cx| view.ask_to_paste("one\ntwo".into(), cx));
    cx.write_to_clipboard(ClipboardItem::new_string("other".into()));

    cx.simulate_keystrokes("x ctrl-c ctrl-shift-v");

    assert_eq!(*events.borrow(), [], "neither keys nor another paste");
    assert_eq!(
        view.read_with(cx, |view, _| view.held_back_paste().map(str::to_owned)),
        Some("one\ntwo".to_owned())
    );
}

/// How often the view asks to be painted again from here on.
fn repaints(view: &Entity<TerminalView>, cx: &mut VisualTestContext) -> Rc<std::cell::Cell<u32>> {
    let count = Rc::new(std::cell::Cell::new(0));
    cx.update(|_, cx| {
        let count = count.clone();
        cx.observe(view, move |_, _| count.set(count.get() + 1))
            .detach();
    });
    count
}

#[gpui::test]
fn a_key_press_alone_asks_for_no_repaint(cx: &mut TestAppContext) {
    let (view, cx, events) = open(cx, Terminal::new(80, 24, 100));
    let repaints = repaints(&view, cx);

    cx.simulate_keystrokes("x enter");

    // Nothing on the screen changes before the program answers, and a
    // picture drawn for the key would only delay the one with the answer.
    assert_eq!(repaints.get(), 0);
    assert_eq!(input(&events), b"x\r");
}

#[gpui::test]
fn a_key_press_brings_a_pane_that_was_scrolled_back_to_its_end(cx: &mut TestAppContext) {
    let mut terminal = Terminal::new(80, 24, 100);
    let lines: String = (1..=60).map(|line| format!("{line}\r\n")).collect();
    terminal.feed(lines.as_bytes());
    let (view, cx, _events) = open(cx, terminal);
    view.update(cx, |view, cx| view.scroll_display(10, cx));
    assert_eq!(
        view.read_with(cx, |view, _| view.terminal().display_offset()),
        10
    );
    let repaints = repaints(&view, cx);

    cx.simulate_keystrokes("x");

    assert_eq!(
        view.read_with(cx, |view, _| view.terminal().display_offset()),
        0
    );
    assert!(repaints.get() >= 1, "the pane shows another part now");
}

/// `docs/SPEC.md`, "Jede Meldung lässt sich schließen": the no has a button
/// beside its key. Fails while its words are only words.
#[gpui::test]
fn the_question_about_a_paste_is_left_with_the_pointer(cx: &mut TestAppContext) {
    let (view, cx, events) = open(cx, Terminal::new(80, 24, 100));
    view.update(cx, |view, cx| view.ask_to_paste("one\ntwo".into(), cx));
    let cancel = cx
        .debug_bounds("paste-answer-cancel")
        .expect("a button for the no");
    cx.simulate_click(cancel.center(), Modifiers::none());
    assert!(cx.debug_bounds("paste-question").is_none());
    assert!(view.read_with(cx, |view, _| view.held_back_paste().is_none()));
    assert!(pastes(&events).is_empty(), "nothing was pasted");
}
