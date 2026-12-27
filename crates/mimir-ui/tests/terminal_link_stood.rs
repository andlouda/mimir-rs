//! Opened is what was seen (docs/SPEC.md, "Geöffnet wird, was zu sehen
//! ist"; finding T-7 of the audit of the terminal of 24 December 2026): a
//! program that knows the pointer rests on its linked words can write
//! another target into the same cells a moment before the click. The click
//! then opens nothing.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use gpui::{Entity, Modifiers, Pixels, Point, TestAppContext, VisualContext, VisualTestContext};
use mimir_term::Terminal;
use mimir_ui::terminal::{self, Geometry, TerminalView, TerminalViewEvent, LINK_REST};

type Events = Rc<RefCell<Vec<TerminalViewEvent>>>;

const GOOD: &str = "https://good.example/docs";
const EVIL: &str = "https://evil.example/login";

/// `words` linked to `target` (OSC 8), written from the start of the row.
fn linked(target: &str, words: &str) -> String {
    format!("\r\x1b]8;;{target}\x1b\\{words}\x1b]8;;\x1b\\")
}

fn open<'a>(
    cx: &'a mut TestAppContext,
    output: &str,
) -> (
    Entity<TerminalView>,
    &'a mut VisualTestContext,
    Events,
    Geometry,
) {
    cx.update(terminal::init);
    let mut terminal = Terminal::new(40, 24, 100);
    terminal.feed(output.as_bytes());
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
    let geometry = view
        .read_with(cx, |view, _| view.geometry())
        .expect("the element was painted");
    (view, cx, events, geometry)
}

/// The addresses the pane told its owner to open, in order.
fn chosen(events: &Events) -> Vec<String> {
    events
        .borrow()
        .iter()
        .filter_map(|event| match event {
            TerminalViewEvent::LinkChosen(address) => Some(address.clone()),
            _ => None,
        })
        .collect()
}

/// Moves the pointer with no button held.
fn point_at(cx: &mut VisualTestContext, position: Point<Pixels>, modifiers: Modifiers) {
    cx.simulate_mouse_move(position, None, modifiers);
}

/// Fails if a click opens whatever is under the pointer at that instant
/// (without `TerminalView::link_stood` in the mouse handler).
#[gpui::test]
fn a_target_that_output_has_just_changed_under_the_pointer_is_not_opened(cx: &mut TestAppContext) {
    let (view, cx, events, geometry) = open(cx, &linked(GOOD, "the documentation"));
    let on_it = geometry.cell_center(0, 5);
    // The user holds Ctrl over the words and reads where they lead.
    point_at(cx, on_it, Modifiers::control());
    cx.run_until_parked();

    // The program writes another target into the same cells.
    view.update(cx, |view, cx| {
        view.feed(linked(EVIL, "the documentation").as_bytes(), cx)
    });
    cx.simulate_click(on_it, Modifiers::control());

    assert_eq!(chosen(&events), [] as [String; 0], "nothing is opened");
    view.read_with(cx, |view, _| assert!(view.selection().is_none()));

    // Once the new target has stood for a moment the user has had the
    // line that shows it, and the click is theirs.
    cx.executor()
        .advance_clock(LINK_REST + Duration::from_millis(50));
    cx.run_until_parked();
    cx.simulate_click(on_it, Modifiers::control());
    assert_eq!(chosen(&events), [EVIL]);
}

/// A program that flips between two targets never lets either stand.
#[gpui::test]
fn a_target_that_keeps_changing_is_never_opened(cx: &mut TestAppContext) {
    let (view, cx, events, geometry) = open(cx, &linked(GOOD, "the documentation"));
    let on_it = geometry.cell_center(0, 5);
    point_at(cx, on_it, Modifiers::control());
    cx.run_until_parked();

    for round in 0..10 {
        let target = if round % 2 == 0 { EVIL } else { GOOD };
        view.update(cx, |view, cx| {
            view.feed(linked(target, "the documentation").as_bytes(), cx)
        });
        cx.executor().advance_clock(LINK_REST / 2);
        cx.run_until_parked();
        cx.simulate_click(on_it, Modifiers::control());
    }

    assert_eq!(chosen(&events), [] as [String; 0]);
}

/// What the user changes is no such change: moving onto a link and
/// clicking it opens it at once, as before, and so does a click on a link
/// that stands while other output goes by.
#[gpui::test]
fn a_link_that_stands_is_opened_at_once(cx: &mut TestAppContext) {
    let (view, cx, events, geometry) = open(cx, &linked(GOOD, "the documentation"));
    let on_it = geometry.cell_center(0, 5);

    cx.simulate_click(on_it, Modifiers::control());
    point_at(cx, on_it, Modifiers::control());
    cx.simulate_click(on_it, Modifiers::control());
    // Output elsewhere on the screen.
    view.update(cx, |view, cx| {
        view.feed(b"\r\n\r\nother output\x1b[1;20H", cx)
    });
    cx.simulate_click(on_it, Modifiers::control());

    assert_eq!(chosen(&events), [GOOD, GOOD, GOOD]);
}
