//! A copy takes what the screen shows, and says what it left out
//! (docs/SPEC.md, "Kopiert und gelesen wird, was zu sehen ist"; finding
//! TB-6 of the review of 25 December 2026): the owner of the pane is told
//! how many cells hold something the copy does not, and the menu then
//! offers the text as it is.

use std::cell::RefCell;
use std::rc::Rc;

use gpui::{
    Entity, Modifiers, MouseButton, Pixels, Point, TestAppContext, VisualContext, VisualTestContext,
};
use mimir_term::Terminal;
use mimir_ui::terminal::{self, Geometry, TerminalView, TerminalViewEvent};

type Events = Rc<RefCell<Vec<TerminalViewEvent>>>;

fn open<'a>(
    cx: &'a mut TestAppContext,
    output: &[u8],
) -> (
    Entity<TerminalView>,
    &'a mut VisualTestContext,
    Events,
    Geometry,
) {
    cx.update(terminal::init);
    let mut terminal = Terminal::new(80, 24, 100);
    terminal.feed(output);
    let (view, cx) = cx.add_window_view(|_window, cx| TerminalView::new(terminal, cx));
    let events = Events::default();
    cx.update(|_, cx| {
        let events = events.clone();
        cx.subscribe(&view, move |_, event: &TerminalViewEvent, _| {
            if matches!(event, TerminalViewEvent::CopyLeftOut { .. }) {
                events.borrow_mut().push(event.clone());
            }
        })
        .detach();
    });
    cx.focus(&view);
    let geometry = view.read_with(cx, |view, _| view.geometry()).unwrap();
    (view, cx, events, geometry)
}

/// Selects the first row up to `to_column` by dragging, which copies it.
fn select_first_row(cx: &mut VisualTestContext, geometry: Geometry, to_column: usize) {
    let end = geometry.cell_center(0, to_column);
    cx.simulate_mouse_down(
        geometry.cell_center(0, 0),
        MouseButton::Left,
        Modifiers::none(),
    );
    cx.simulate_mouse_move(end, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(end, MouseButton::Left, Modifiers::none());
}

fn right_click(cx: &mut VisualTestContext, position: Point<Pixels>) {
    cx.simulate_mouse_down(position, MouseButton::Right, Modifiers::none());
    cx.simulate_mouse_up(position, MouseButton::Right, Modifiers::none());
}

fn clipboard(cx: &mut VisualTestContext) -> Option<String> {
    cx.read_from_clipboard().and_then(|item| item.text())
}

/// Fails if a copy leaves text out without a word
/// (`TerminalView::selected_text_told`), or if the user cannot have the
/// text of their own pane as it is (`TerminalView::copy_raw`).
#[gpui::test]
fn a_copy_says_what_it_left_out_and_the_menu_offers_it_raw(cx: &mut TestAppContext) {
    let (_view, cx, events, geometry) = open(cx, b"safe\x1b[8mEVIL\x1b[0m end");

    select_first_row(cx, geometry, 20);

    assert_eq!(clipboard(cx).as_deref(), Some("safe     end"));
    assert_eq!(
        *events.borrow(),
        [TerminalViewEvent::CopyLeftOut {
            blanked: 4,
            frame: false
        }]
    );

    right_click(cx, geometry.cell_center(10, 10));
    let raw = cx
        .debug_bounds("menu-copy-raw")
        .expect("the menu offers the raw text");
    cx.simulate_click(raw.center(), Modifiers::none());

    assert_eq!(clipboard(cx).as_deref(), Some("safeEVIL end"));
}

/// Where a copy leaves nothing out there is nothing to say or to offer.
#[gpui::test]
fn a_copy_of_what_is_all_seen_says_nothing(cx: &mut TestAppContext) {
    let (_view, cx, events, geometry) = open(cx, b"safe \x1b[2mdim\x1b[0m \x1b[90mgrey\x1b[0m end");

    select_first_row(cx, geometry, 30);

    assert_eq!(clipboard(cx).as_deref(), Some("safe dim grey end"));
    assert_eq!(*events.borrow(), []);
    right_click(cx, geometry.cell_center(10, 10));
    assert!(cx.debug_bounds("menu-copy").is_some());
    assert!(cx.debug_bounds("menu-copy-raw").is_none());
}

/// The frame of a whole box is left out of a copy too, and that is said
/// and offered the same way (finding TB2-10 of the second review: the raw
/// text was offered only where cells were blanked).
///
/// Fails if the menu asks only for blanked cells
/// (`TerminalView::copy_leaves_out`).
#[gpui::test]
fn a_copy_that_lost_a_frame_says_so_and_the_menu_offers_it_raw(cx: &mut TestAppContext) {
    let boxed = "\u{256d}\u{2500}\u{2500}\u{2500}\u{2500}\u{256e}\r\n\
        \u{2502} hi \u{2502}\r\n\
        \u{2570}\u{2500}\u{2500}\u{2500}\u{2500}\u{256f}";
    let (_view, cx, events, geometry) = open(cx, boxed.as_bytes());

    // The whole box: from its first cell to the last of its bottom.
    let end = geometry.cell_center(2, 5);
    cx.simulate_mouse_down(
        geometry.cell_center(0, 0),
        MouseButton::Left,
        Modifiers::none(),
    );
    cx.simulate_mouse_move(end, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(end, MouseButton::Left, Modifiers::none());

    assert_eq!(clipboard(cx).as_deref(), Some("hi"));
    assert_eq!(
        *events.borrow(),
        [TerminalViewEvent::CopyLeftOut {
            blanked: 0,
            frame: true
        }]
    );

    right_click(cx, geometry.cell_center(10, 10));
    let raw = cx
        .debug_bounds("menu-copy-raw")
        .expect("the menu offers the raw text");
    cx.simulate_click(raw.center(), Modifiers::none());

    let whole = "\u{256d}\u{2500}\u{2500}\u{2500}\u{2500}\u{256e}\n\
        \u{2502} hi \u{2502}\n\
        \u{2570}\u{2500}\u{2500}\u{2500}\u{2500}\u{256f}";
    assert_eq!(clipboard(cx).as_deref(), Some(whole));
}
