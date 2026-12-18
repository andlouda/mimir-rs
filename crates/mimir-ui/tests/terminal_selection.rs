//! Probe 2 (docs/PROBE-RESULTS.md): the terminal element with Mimir's own
//! selection, driven by simulated mouse and key input without a window.
//! Tests are named after the acceptance tests in docs/SPEC.md, section
//! "Terminal und Copy/Paste".
//!
//! The test platform has stub font metrics, so positions always come from
//! the geometry the element reports, never from fixed pixel values.

use std::time::Duration;

use gpui::{
    point, px, rgb, ClipboardItem, Entity, Hsla, Modifiers, MouseButton, Pixels, Point,
    ScrollDelta, ScrollEvent, TestAppContext, TouchPhase, VisualTestContext,
};
use mimir_term::{GridPoint, Terminal};
use mimir_ui::terminal::{self, Geometry, TerminalView, SELECTION_BACKGROUND};

fn open(
    cx: &mut TestAppContext,
    terminal: Terminal,
) -> (Entity<TerminalView>, &mut VisualTestContext, Geometry) {
    cx.update(terminal::init);
    let (view, cx) = cx.add_window_view(|_window, cx| TerminalView::new(terminal, cx));
    let geometry = view
        .read_with(cx, |view, _| view.geometry())
        .expect("the element was painted");
    (view, cx, geometry)
}

fn clipboard(cx: &mut VisualTestContext) -> Option<String> {
    cx.read_from_clipboard().and_then(|item| item.text())
}

fn primary(cx: &mut VisualTestContext) -> Option<String> {
    cx.update(|_, cx| cx.read_from_primary())
        .and_then(|item| item.text())
}

fn press(cx: &mut VisualTestContext, position: Point<Pixels>) {
    cx.simulate_mouse_down(position, MouseButton::Left, Modifiers::none());
}

fn drag_to(cx: &mut VisualTestContext, position: Point<Pixels>) {
    cx.simulate_mouse_move(position, MouseButton::Left, Modifiers::none());
}

fn release(cx: &mut VisualTestContext, position: Point<Pixels>) {
    cx.simulate_mouse_up(position, MouseButton::Left, Modifiers::none());
}

fn wheel(cx: &mut VisualTestContext, position: Point<Pixels>, lines: f32) {
    cx.simulate_event(ScrollEvent {
        position,
        delta: ScrollDelta::Lines(point(0., lines)),
        modifiers: Modifiers::none(),
        touch_phase: TouchPhase::Moved,
        ..Default::default()
    });
}

fn command_of(len: usize) -> String {
    // Deterministic, space-free payload so any inserted character is visible.
    (0..len)
        .map(|i| char::from(b'a' + (i % 26) as u8))
        .collect()
}

fn numbered_lines(count: usize) -> Vec<String> {
    (0..count)
        .map(|i| format!("{i:05} | äöü ✓ → │ {}", "x".repeat(10 + (i * 7) % 150)))
        .collect()
}

/// A terminal whose scrollback holds `line 000` to `line 075` and whose
/// screen shows `line 076` to `line 099`.
fn hundred_lines() -> Terminal {
    let mut term = Terminal::new(80, 24, 1000);
    for i in 0..100 {
        if i > 0 {
            term.feed(b"\r\n");
        }
        term.feed(format!("line {i:03}").as_bytes());
    }
    term
}

#[gpui::test]
fn acceptance_1_wrapped_command_line_is_copied_as_one_line(cx: &mut TestAppContext) {
    let mut term = Terminal::new(80, 24, 1000);
    let command = command_of(300);
    term.feed(b"$ ");
    term.feed(command.as_bytes());
    let (view, cx, geometry) = open(cx, term);

    // From the first character after the prompt to the right edge of the
    // fourth row; the command ends in column 61 of that row.
    press(cx, geometry.cell_center(0, 2));
    drag_to(cx, geometry.cell_center(3, 79));
    release(cx, geometry.cell_center(3, 79));

    let selected = view.read_with(cx, |view, _| view.selected_text());
    assert_eq!(selected.as_deref(), Some(command.as_str()));
    // Selecting copies at once, to the clipboard and to the primary selection.
    assert_eq!(clipboard(cx).as_deref(), Some(command.as_str()));
    assert_eq!(primary(cx).as_deref(), Some(command.as_str()));
}

#[gpui::test]
fn acceptance_2_five_thousand_lines_by_dragging_into_history(cx: &mut TestAppContext) {
    let mut term = Terminal::new(80, 24, 10_000);
    let lines = numbered_lines(5000);
    for (i, line) in lines.iter().enumerate() {
        term.feed(line.as_bytes());
        if i + 1 < lines.len() {
            term.feed(b"\r\n");
        }
    }
    let cursor = term.cursor();
    let history = term.history_size();
    let (view, cx, geometry) = open(cx, term);

    // Press at the end of the output, then leave the pane through its top
    // edge and stay there.
    press(
        cx,
        geometry.cell_center(cursor.line as usize, cursor.column),
    );
    let above = point(px(40.), geometry.bounds.top() - px(2000.));
    drag_to(cx, above);
    view.read_with(cx, |view, _| {
        assert_eq!(view.terminal().display_offset(), 0);
    });

    // The view scrolls on a timer for as long as the pointer stays outside.
    cx.executor().advance_clock(Duration::from_millis(50));
    let after_one_tick = view.read_with(cx, |view, _| view.terminal().display_offset());
    assert!(after_one_tick > 0);
    cx.executor().advance_clock(Duration::from_secs(60));
    view.read_with(cx, |view, _| {
        assert_eq!(view.terminal().display_offset(), history);
        let selection = view.selection().expect("a selection");
        assert_eq!(selection.head(), GridPoint::new(-(history as i32), 0));
    });

    release(cx, above);
    let source = lines.join("\n");
    assert_eq!(
        clipboard(cx).map(String::into_bytes),
        Some(source.clone().into_bytes())
    );
    assert_eq!(
        primary(cx).map(String::into_bytes),
        Some(source.into_bytes())
    );

    // The timer stopped with the release.
    view.update(cx, |view, cx| view.scroll_display(-5, cx));
    cx.executor().advance_clock(Duration::from_secs(1));
    view.read_with(cx, |view, _| {
        assert_eq!(view.terminal().display_offset(), history - 5);
    });
}

#[gpui::test]
fn dragging_below_the_pane_scrolls_back_to_the_live_screen(cx: &mut TestAppContext) {
    let (view, cx, geometry) = open(cx, hundred_lines());
    wheel(cx, geometry.cell_center(2, 2), 30.);
    view.read_with(cx, |view, _| {
        assert_eq!(view.terminal().display_offset(), 30);
    });

    // Row 0 now shows `line 046`.
    press(cx, geometry.cell_center(0, 0));
    let below = point(px(40.), geometry.bounds.bottom() + px(10.));
    drag_to(cx, below);
    cx.executor().advance_clock(Duration::from_secs(5));
    view.read_with(cx, |view, _| {
        assert_eq!(view.terminal().display_offset(), 0);
    });
    release(cx, below);

    let expected: Vec<String> = (46..100).map(|i| format!("line {i:03}")).collect();
    assert_eq!(clipboard(cx), Some(expected.join("\n")));
}

#[gpui::test]
fn the_selection_is_highlighted_row_by_row(cx: &mut TestAppContext) {
    let (_view, cx, geometry) = open(cx, hundred_lines());
    let highlight: Hsla = rgb(SELECTION_BACKGROUND).into();
    let highlighted = |cx: &mut VisualTestContext| {
        cx.update(|window, _| window.painted_quads())
            .iter()
            .filter(|quad| quad.background.as_solid() == Some(highlight))
            .count()
    };
    assert_eq!(highlighted(cx), 0);

    press(cx, geometry.cell_center(1, 5));
    drag_to(cx, geometry.cell_center(3, 2));
    assert_eq!(highlighted(cx), 3);
    release(cx, geometry.cell_center(3, 2));
    assert_eq!(highlighted(cx), 3);
    assert_eq!(clipboard(cx).as_deref(), Some("077\nline 078\nlin"));
}

#[gpui::test]
fn a_click_without_movement_selects_nothing(cx: &mut TestAppContext) {
    let (view, cx, geometry) = open(cx, hundred_lines());
    press(cx, geometry.cell_center(1, 5));
    drag_to(cx, geometry.cell_center(1, 8));
    release(cx, geometry.cell_center(1, 8));
    assert_eq!(clipboard(cx).as_deref(), Some("077"));

    // A plain click clears the selection and leaves the clipboard alone.
    press(cx, geometry.cell_center(4, 4));
    release(cx, geometry.cell_center(4, 4));
    view.read_with(cx, |view, _| assert!(view.selection().is_none()));
    assert_eq!(clipboard(cx).as_deref(), Some("077"));
}

#[gpui::test]
fn dragging_backwards_selects_the_same_text(cx: &mut TestAppContext) {
    let (_view, cx, geometry) = open(cx, hundred_lines());
    press(cx, geometry.cell_center(2, 7));
    drag_to(cx, geometry.cell_center(1, 5));
    release(cx, geometry.cell_center(1, 5));
    assert_eq!(clipboard(cx).as_deref(), Some("077\nline 078"));
}

#[gpui::test]
fn the_wheel_scrolls_into_history_and_back(cx: &mut TestAppContext) {
    let (view, cx, geometry) = open(cx, hundred_lines());
    let position = geometry.cell_center(2, 2);
    // After a key press the window is in keyboard mode; the wheel still works.
    cx.simulate_mouse_move(position, None, Modifiers::none());
    cx.simulate_keystrokes("a");

    wheel(cx, position, 3.);
    view.read_with(cx, |view, _| {
        assert_eq!(view.terminal().display_offset(), 3);
    });
    wheel(cx, position, -1.);
    view.read_with(cx, |view, _| {
        assert_eq!(view.terminal().display_offset(), 2);
    });
    // Not further than the live screen, not further than the oldest row.
    wheel(cx, position, -50.);
    view.read_with(cx, |view, _| {
        assert_eq!(view.terminal().display_offset(), 0);
    });
    wheel(cx, position, 500.);
    view.read_with(cx, |view, _| {
        assert_eq!(view.terminal().display_offset(), 76);
    });

    // A selection made there addresses the rows that are shown.
    press(cx, geometry.cell_center(0, 0));
    drag_to(cx, geometry.cell_center(1, 79));
    release(cx, geometry.cell_center(1, 79));
    assert_eq!(clipboard(cx).as_deref(), Some("line 000\nline 001"));
}

#[gpui::test]
fn ctrl_shift_c_copies_the_selection_again(cx: &mut TestAppContext) {
    let (_view, cx, geometry) = open(cx, hundred_lines());
    press(cx, geometry.cell_center(1, 0));
    drag_to(cx, geometry.cell_center(1, 3));
    release(cx, geometry.cell_center(1, 3));
    assert_eq!(clipboard(cx).as_deref(), Some("line"));

    cx.write_to_clipboard(ClipboardItem::new_string("something else".into()));
    cx.simulate_keystrokes("ctrl-shift-c");
    assert_eq!(clipboard(cx).as_deref(), Some("line"));
}

#[gpui::test]
fn a_missed_release_ends_the_drag(cx: &mut TestAppContext) {
    let (view, cx, geometry) = open(cx, hundred_lines());
    press(cx, geometry.cell_center(1, 0));
    drag_to(cx, geometry.cell_center(1, 3));
    // The button was released where the window could not see it.
    cx.simulate_mouse_move(geometry.cell_center(5, 5), None, Modifiers::none());
    assert_eq!(clipboard(cx).as_deref(), Some("line"));

    // Later moves with a held button belong to a press somewhere else.
    drag_to(cx, geometry.cell_center(9, 9));
    let selected = view.read_with(cx, |view, _| view.selected_text());
    assert_eq!(selected.as_deref(), Some("line"));
}
