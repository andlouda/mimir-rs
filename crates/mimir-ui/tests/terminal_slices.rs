//! The grid of a pane is fed in slices (docs/SPEC.md, "Was Ausgabe kosten
//! darf"): output that is more work than one slice does not hold the
//! window until all of it is parsed.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use gpui::{Entity, TestAppContext, VisualTestContext};
use mimir_term::Terminal;
use mimir_ui::terminal::{self, TerminalView, TerminalViewEvent};

fn open(cx: &mut TestAppContext) -> (Entity<TerminalView>, &mut VisualTestContext) {
    cx.update(terminal::init);
    let terminal = Terminal::new(80, 24, 1000);
    cx.add_window_view(|_window, cx| TerminalView::new(terminal, cx))
}

/// About 600 KiB of text: more than two slices.
fn flood() -> Vec<u8> {
    let mut output = "0123456789abcde\r\n".repeat(36 * 1024).into_bytes();
    output.extend_from_slice(b"the end");
    output
}

fn waits(view: &Entity<TerminalView>, cx: &mut VisualTestContext) -> bool {
    view.read_with(cx, |view, _| view.output_waits())
}

fn line_at_cursor(view: &Entity<TerminalView>, cx: &mut VisualTestContext) -> String {
    view.read_with(cx, |view, _| view.terminal().line_at_cursor())
}

#[gpui::test]
fn a_little_output_is_in_the_grid_at_once(cx: &mut TestAppContext) {
    let (view, cx) = open(cx);

    view.update(cx, |view, cx| view.feed(b"hello", cx));

    assert!(!waits(&view, cx));
    assert_eq!(line_at_cursor(&view, cx), "hello");
}

/// Fails if `TerminalView::feed` feeds the grid in one go
/// (`self.terminal.feed(bytes)`): nothing waits when it returns.
#[gpui::test]
fn a_flood_gives_the_window_back_after_one_slice(cx: &mut TestAppContext) {
    let (view, cx) = open(cx);

    view.update(cx, |view, cx| view.feed(&flood(), cx));

    assert!(waits(&view, cx), "the window is free before all is parsed");
    assert_ne!(line_at_cursor(&view, cx), "the end");

    // The rest follows by itself.
    for _ in 0..8 {
        cx.executor().advance_clock(Duration::from_millis(10));
        cx.run_until_parked();
    }
    assert!(!waits(&view, cx));
    assert_eq!(line_at_cursor(&view, cx), "the end");
}

/// A new size takes its turn among the output: what came before it is
/// laid out for the old size. Nothing is fed in one go for it (finding
/// TB-8 of the review of 25 December 2026).
///
/// Fails if `TerminalView::resize_grid` changes the grid at once, or feeds
/// everything that waits first.
#[gpui::test]
fn a_new_size_waits_behind_the_output_before_it(cx: &mut TestAppContext) {
    let (view, cx) = open(cx);
    view.update(cx, |view, cx| view.feed(&flood(), cx));
    assert!(waits(&view, cx));

    view.update(cx, |view, cx| view.resize_grid(40, 10, cx));

    assert!(waits(&view, cx), "nothing was fed in one go");
    assert_eq!(view.read_with(cx, |view, _| view.terminal().columns()), 80);
    for _ in 0..8 {
        cx.executor().advance_clock(Duration::from_millis(10));
        cx.run_until_parked();
    }
    assert!(!waits(&view, cx));
    assert_eq!(view.read_with(cx, |view, _| view.terminal().columns()), 40);
    assert_eq!(line_at_cursor(&view, cx), "the end");
}

/// Whoever decides by the grid without looking at it gets a grid with
/// everything in it (finding TB-2).
///
/// Fails if `TerminalView::settled` hands out the grid as it is.
#[gpui::test]
fn the_settled_grid_has_everything_the_window_was_told(cx: &mut TestAppContext) {
    let (view, cx) = open(cx);
    view.update(cx, |view, cx| view.feed(&flood(), cx));
    assert!(waits(&view, cx));
    assert_ne!(line_at_cursor(&view, cx), "the end");

    let line = view.update(cx, |view, cx| view.settled(cx).line_at_cursor());

    assert_eq!(line, "the end");
    assert!(!waits(&view, cx));
}

/// The owner is told when output begins to wait and when it no longer
/// does, and is asked to hold the output back while more waits than the
/// limit, and to let it flow again once little waits.
///
/// Fails without `TerminalView::tell_owner`, and if the view feeds in one
/// go what is over its limit.
#[gpui::test]
fn the_owner_is_told_that_output_waits_and_asked_to_hold_it_back(cx: &mut TestAppContext) {
    let (view, cx) = open(cx);
    let told: Rc<RefCell<Vec<TerminalViewEvent>>> = Rc::default();
    cx.update(|_, cx| {
        let told = told.clone();
        cx.subscribe(&view, move |_, event: &TerminalViewEvent, _| {
            // Only what is about the output that waits.
            if matches!(
                event,
                TerminalViewEvent::OutputWaits(_) | TerminalViewEvent::HoldOutput(_)
            ) {
                told.borrow_mut().push(event.clone());
            }
        })
        .detach();
    });
    // About 1.4 MiB of text at once: more than may wait.
    let output = "0123456789abcde\r\n".repeat(84 * 1024);

    view.update(cx, |view, cx| view.feed(output.as_bytes(), cx));
    cx.run_until_parked();

    assert!(waits(&view, cx), "and still only one slice was fed");
    assert_eq!(
        *told.borrow(),
        [
            TerminalViewEvent::HoldOutput(true),
            TerminalViewEvent::OutputWaits(true)
        ]
    );

    for _ in 0..12 {
        cx.executor().advance_clock(Duration::from_millis(10));
        cx.run_until_parked();
    }
    assert!(!waits(&view, cx));
    assert_eq!(
        told.borrow()[2..],
        [
            TerminalViewEvent::HoldOutput(false),
            TerminalViewEvent::OutputWaits(false)
        ]
    );
}
