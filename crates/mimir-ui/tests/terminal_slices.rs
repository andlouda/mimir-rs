//! The grid of a pane is fed in slices (docs/SPEC.md, "Was Ausgabe kosten
//! darf"): output that is more work than one slice does not hold the
//! window until all of it is parsed.

use std::time::Duration;

use gpui::{Entity, TestAppContext, VisualTestContext};
use mimir_term::Terminal;
use mimir_ui::terminal::{self, TerminalView};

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

/// Fails without `feed_what_waits` in `TerminalView::resize_grid`: the
/// output before the new size would be laid out in the new one.
#[gpui::test]
fn a_new_size_finds_all_output_before_it_in_the_grid(cx: &mut TestAppContext) {
    let (view, cx) = open(cx);
    view.update(cx, |view, cx| view.feed(&flood(), cx));
    assert!(waits(&view, cx));

    view.update(cx, |view, cx| view.resize_grid(40, 10, cx));

    assert!(!waits(&view, cx));
    assert_eq!(line_at_cursor(&view, cx), "the end");
}
