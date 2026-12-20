//! The mouse for a program in a pane (docs/SPEC.md, section "Terminal und
//! Copy/Paste", "Maus beim Agenten" and "Links"): where the program asked
//! for the mouse, clicks, the wheel and movement reach it as reports, and
//! Shift keeps the mouse Mimir's. On the alternate screen the wheel is the
//! arrow keys for a program that did not take the mouse.
//!
//! The reports themselves, byte by byte, are tested without a window in
//! `crates/mimir-term/tests/mouse.rs`. Positions come from the geometry the
//! element reports, never from fixed pixel values.

use std::cell::RefCell;
use std::rc::Rc;

use gpui::{
    point, px, ClipboardItem, Entity, Modifiers, MouseButton, Pixels, Point, ScrollDelta,
    ScrollEvent, TestAppContext, TouchPhase, VisualContext, VisualTestContext,
};
use mimir_term::Terminal;
use mimir_ui::terminal::{self, Geometry, TerminalView, TerminalViewEvent};

type Events = Rc<RefCell<Vec<TerminalViewEvent>>>;

/// Clicks and the wheel, in the SGR encoding: what tmux and the interfaces
/// of agents ask for.
const CLICKS_SGR: &[u8] = b"\x1b[?1000h\x1b[?1006h";

/// A pane with the keyboard that shows `output`, with a scrollback of 100
/// rows.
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

/// Fifty numbered rows, so that the scrollback has rows in it.
fn fifty_rows() -> Vec<u8> {
    (0..50)
        .map(|row| format!("row {row:02}"))
        .collect::<Vec<_>>()
        .join("\r\n")
        .into_bytes()
}

/// Everything sent to the program so far, in order; the record is emptied.
fn take_input(events: &Events) -> Vec<u8> {
    events
        .borrow_mut()
        .drain(..)
        .flat_map(|event| match event {
            TerminalViewEvent::Input(bytes) => bytes,
            _ => Vec::new(),
        })
        .collect()
}

fn pastes(events: &Events) -> Vec<String> {
    events
        .borrow()
        .iter()
        .filter_map(|event| match event {
            TerminalViewEvent::Paste { text, .. } => Some(text.clone()),
            _ => None,
        })
        .collect()
}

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

fn selected(view: &Entity<TerminalView>, cx: &mut VisualTestContext) -> Option<String> {
    view.read_with(cx, |view, _| view.selected_text())
}

fn click(
    cx: &mut VisualTestContext,
    position: Point<Pixels>,
    button: MouseButton,
    modifiers: Modifiers,
) {
    cx.simulate_mouse_down(position, button, modifiers);
    cx.simulate_mouse_up(position, button, modifiers);
}

fn drag(cx: &mut VisualTestContext, from: Point<Pixels>, to: Point<Pixels>, modifiers: Modifiers) {
    cx.simulate_mouse_down(from, MouseButton::Left, modifiers);
    cx.simulate_mouse_move(to, MouseButton::Left, modifiers);
    cx.simulate_mouse_up(to, MouseButton::Left, modifiers);
}

fn wheel(cx: &mut VisualTestContext, position: Point<Pixels>, lines: f32, modifiers: Modifiers) {
    cx.simulate_event(ScrollEvent {
        position,
        delta: ScrollDelta::Lines(point(0., lines)),
        modifiers,
        touch_phase: TouchPhase::Moved,
        ..Default::default()
    });
}

/// A step that stays inside the cell it starts from at the middle of one.
fn quarter_cell(geometry: Geometry) -> Point<Pixels> {
    point(geometry.cell_width / 4., geometry.line_height / 4.)
}

fn display_offset(view: &Entity<TerminalView>, cx: &mut VisualTestContext) -> usize {
    view.read_with(cx, |view, _| view.terminal().display_offset())
}

#[gpui::test]
fn a_click_reaches_the_program_in_sgr_and_selects_nothing(cx: &mut TestAppContext) {
    let (view, cx, events, geometry) = open(cx, CLICKS_SGR);
    cx.write_to_clipboard(ClipboardItem::new_string("kept".into()));

    // Row 3 and column 5 of the view are the cell 6,4 for the program.
    click(
        cx,
        geometry.cell_center(3, 5),
        MouseButton::Left,
        Modifiers::none(),
    );

    assert_eq!(take_input(&events), b"\x1b[<0;6;4M\x1b[<0;6;4m");
    view.read_with(cx, |view, _| assert!(view.selection().is_none()));
    assert_eq!(
        cx.read_from_clipboard().and_then(|item| item.text()),
        Some("kept".into())
    );
}

#[gpui::test]
fn a_click_reaches_the_program_in_the_original_encoding(cx: &mut TestAppContext) {
    let (_view, cx, events, geometry) = open(cx, b"\x1b[?1000h");

    click(
        cx,
        geometry.cell_center(3, 5),
        MouseButton::Left,
        Modifiers::none(),
    );

    // The release cannot name its button there: code 3.
    assert_eq!(
        take_input(&events),
        [
            0x1b,
            b'[',
            b'M',
            32,
            32 + 6,
            32 + 4, //
            0x1b,
            b'[',
            b'M',
            32 + 3,
            32 + 6,
            32 + 4,
        ]
    );
}

#[gpui::test]
fn a_drag_reaches_the_program_and_selects_nothing(cx: &mut TestAppContext) {
    let (view, cx, events, geometry) = open(cx, b"\x1b[?1002h\x1b[?1006h");

    drag(
        cx,
        geometry.cell_center(0, 0),
        geometry.cell_center(0, 3),
        Modifiers::none(),
    );

    assert_eq!(
        take_input(&events),
        b"\x1b[<0;1;1M\x1b[<32;4;1M\x1b[<0;4;1m"
    );
    assert_eq!(selected(&view, cx), None);
}

#[gpui::test]
fn shift_and_a_drag_selects_and_reports_nothing(cx: &mut TestAppContext) {
    let (view, cx, events, geometry) = open(cx, b"hello world\x1b[?1002h\x1b[?1006h");

    drag(
        cx,
        geometry.cell_center(0, 0),
        geometry.cell_center(0, 4),
        Modifiers::shift(),
    );

    assert_eq!(selected(&view, cx).as_deref(), Some("hello"));
    assert_eq!(take_input(&events), b"");
    assert_eq!(
        cx.read_from_clipboard().and_then(|item| item.text()),
        Some("hello".into())
    );
}

#[gpui::test]
fn the_wheel_reports_once_per_row_and_does_not_scroll_back(cx: &mut TestAppContext) {
    let mut output = fifty_rows();
    output.extend_from_slice(CLICKS_SGR);
    let (view, cx, events, geometry) = open(cx, &output);
    let position = geometry.cell_center(2, 2);

    wheel(cx, position, 3., Modifiers::none());
    assert_eq!(take_input(&events), b"\x1b[<64;3;3M".repeat(3));
    wheel(cx, position, -2., Modifiers::none());
    assert_eq!(take_input(&events), b"\x1b[<65;3;3M".repeat(2));
    assert_eq!(display_offset(&view, cx), 0);

    // Half a row is kept until it adds up to a whole one.
    wheel(cx, position, 0.5, Modifiers::none());
    assert_eq!(take_input(&events), b"");
    wheel(cx, position, 0.5, Modifiers::none());
    assert_eq!(take_input(&events), b"\x1b[<64;3;3M");

    // With Shift the wheel scrolls Mimir's scrollback, as before.
    wheel(cx, position, 3., Modifiers::shift());
    assert_eq!(take_input(&events), b"");
    assert_eq!(display_offset(&view, cx), 3);
}

#[gpui::test]
fn a_scrolled_back_view_keeps_the_mouse_until_it_is_back_on_the_live_screen(
    cx: &mut TestAppContext,
) {
    let mut output = fifty_rows();
    output.extend_from_slice(CLICKS_SGR);
    let (view, cx, events, geometry) = open(cx, &output);
    view.update(cx, |view, cx| view.scroll_display(2, cx));

    // What is under the pointer is the scrollback, which the program does
    // not see: a click and a drag there are Mimir's.
    drag(
        cx,
        geometry.cell_center(0, 0),
        geometry.cell_center(0, 5),
        Modifiers::none(),
    );
    assert_eq!(take_input(&events), b"");
    assert!(selected(&view, cx).is_some());

    // The wheel takes the view back, and from there it is the program's.
    let position = geometry.cell_center(1, 1);
    wheel(cx, position, -2., Modifiers::none());
    assert_eq!(display_offset(&view, cx), 0);
    assert_eq!(take_input(&events), b"");
    wheel(cx, position, -1., Modifiers::none());
    assert_eq!(take_input(&events), b"\x1b[<65;2;2M");
}

#[gpui::test]
fn with_clicks_only_movement_is_not_reported(cx: &mut TestAppContext) {
    let (_view, cx, events, geometry) = open(cx, CLICKS_SGR);

    cx.simulate_mouse_move(geometry.cell_center(1, 1), None, Modifiers::none());
    drag(
        cx,
        geometry.cell_center(2, 2),
        geometry.cell_center(2, 6),
        Modifiers::none(),
    );

    assert_eq!(take_input(&events), b"\x1b[<0;3;3M\x1b[<0;7;3m");
}

#[gpui::test]
fn with_drag_movement_is_reported_only_with_a_button_held(cx: &mut TestAppContext) {
    let (_view, cx, events, geometry) = open(cx, b"\x1b[?1002h\x1b[?1006h");

    cx.simulate_mouse_move(geometry.cell_center(1, 1), None, Modifiers::none());
    cx.simulate_mouse_move(geometry.cell_center(1, 2), None, Modifiers::none());
    assert_eq!(take_input(&events), b"");

    cx.simulate_mouse_down(
        geometry.cell_center(1, 2),
        MouseButton::Left,
        Modifiers::none(),
    );
    // Within the pressed cell nothing moved for the program.
    let inside = geometry.cell_center(1, 2) + quarter_cell(geometry);
    cx.simulate_mouse_move(inside, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(
        geometry.cell_center(2, 2),
        MouseButton::Left,
        Modifiers::none(),
    );
    cx.simulate_mouse_up(
        geometry.cell_center(2, 2),
        MouseButton::Left,
        Modifiers::none(),
    );

    assert_eq!(
        take_input(&events),
        b"\x1b[<0;3;2M\x1b[<32;3;3M\x1b[<0;3;3m"
    );
}

#[gpui::test]
fn with_all_motion_every_cell_the_pointer_enters_is_reported_once(cx: &mut TestAppContext) {
    let (_view, cx, events, geometry) = open(cx, b"\x1b[?1003h\x1b[?1006h");

    cx.simulate_mouse_move(geometry.cell_center(1, 1), None, Modifiers::none());
    let inside = geometry.cell_center(1, 1) + quarter_cell(geometry);
    cx.simulate_mouse_move(inside, None, Modifiers::none());
    cx.simulate_mouse_move(geometry.cell_center(1, 2), None, Modifiers::none());

    // Code 35: a movement (32) with no button (3).
    assert_eq!(take_input(&events), b"\x1b[<35;2;2M\x1b[<35;3;2M");

    // With Shift the pointer is Mimir's.
    cx.simulate_mouse_move(geometry.cell_center(4, 4), None, Modifiers::shift());
    assert_eq!(take_input(&events), b"");
}

#[gpui::test]
fn a_release_outside_the_pane_is_reported_at_the_nearest_cell(cx: &mut TestAppContext) {
    let (_view, cx, events, geometry) = open(cx, b"\x1b[?1002h\x1b[?1006h");
    let outside = point(
        geometry.bounds.right() + px(40.),
        geometry.bounds.bottom() + px(40.),
    );

    cx.simulate_mouse_down(
        geometry.cell_center(5, 5),
        MouseButton::Left,
        Modifiers::none(),
    );
    cx.simulate_mouse_move(outside, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(outside, MouseButton::Left, Modifiers::none());

    // The last cell is 80,24 for the program.
    assert_eq!(
        take_input(&events),
        b"\x1b[<0;6;6M\x1b[<32;80;24M\x1b[<0;80;24m"
    );
}

#[gpui::test]
fn a_release_the_window_did_not_see_is_reported_with_the_next_movement(cx: &mut TestAppContext) {
    let (_view, cx, events, geometry) = open(cx, CLICKS_SGR);

    cx.simulate_mouse_down(
        geometry.cell_center(1, 1),
        MouseButton::Left,
        Modifiers::none(),
    );
    cx.simulate_mouse_move(geometry.cell_center(1, 4), None, Modifiers::none());

    assert_eq!(take_input(&events), b"\x1b[<0;2;2M\x1b[<0;5;2m");
}

#[gpui::test]
fn a_right_click_goes_to_the_program_and_shift_opens_the_menu(cx: &mut TestAppContext) {
    let (_view, cx, events, geometry) = open(cx, CLICKS_SGR);
    let position = geometry.cell_center(4, 4);

    click(cx, position, MouseButton::Right, Modifiers::none());
    assert_eq!(take_input(&events), b"\x1b[<2;5;5M\x1b[<2;5;5m");
    assert!(cx.debug_bounds("context-menu").is_none());

    click(cx, position, MouseButton::Right, Modifiers::shift());
    assert_eq!(take_input(&events), b"");
    assert!(cx.debug_bounds("context-menu").is_some());
}

#[gpui::test]
fn a_middle_click_goes_to_the_program_and_shift_pastes_the_selection(cx: &mut TestAppContext) {
    let (_view, cx, events, geometry) = open(cx, CLICKS_SGR);
    cx.update(|_, cx| cx.write_to_primary(ClipboardItem::new_string("selected".into())));
    let position = geometry.cell_center(4, 4);

    click(cx, position, MouseButton::Middle, Modifiers::none());
    assert_eq!(pastes(&events), Vec::<String>::new());
    assert_eq!(take_input(&events), b"\x1b[<1;5;5M\x1b[<1;5;5m");

    click(cx, position, MouseButton::Middle, Modifiers::shift());
    assert_eq!(pastes(&events), ["selected"]);
    assert_eq!(take_input(&events), b"");
}

#[gpui::test]
fn ctrl_and_a_click_on_an_address_goes_to_the_program_and_ctrl_shift_chooses_it(
    cx: &mut TestAppContext,
) {
    let mut output = b"see https://example.org/a done".to_vec();
    output.extend_from_slice(CLICKS_SGR);
    let (_view, cx, events, geometry) = open(cx, &output);
    let on_address = geometry.cell_center(0, 10);

    // Code 16: the left button with Ctrl.
    click(cx, on_address, MouseButton::Left, Modifiers::control());
    assert_eq!(chosen(&events), Vec::<String>::new());
    assert_eq!(take_input(&events), b"\x1b[<16;11;1M\x1b[<16;11;1m");

    click(
        cx,
        on_address,
        MouseButton::Left,
        Modifiers::control_shift(),
    );
    assert_eq!(chosen(&events), ["https://example.org/a"]);
    assert_eq!(take_input(&events), b"");
}

#[gpui::test]
fn without_mouse_reporting_the_mouse_is_mimirs_as_before(cx: &mut TestAppContext) {
    let mut output = fifty_rows();
    output.extend_from_slice(b"\r\nhello world");
    let (view, cx, events, geometry) = open(cx, &output);
    assert!(!view.read_with(cx, |view, _| view.program_has_mouse()));

    drag(
        cx,
        geometry.cell_center(23, 0),
        geometry.cell_center(23, 4),
        Modifiers::none(),
    );
    assert_eq!(selected(&view, cx).as_deref(), Some("hello"));

    click(
        cx,
        geometry.cell_center(4, 4),
        MouseButton::Right,
        Modifiers::none(),
    );
    assert!(cx.debug_bounds("context-menu").is_some());
    // A press beside the menu closes it.
    click(
        cx,
        geometry.cell_center(23, 79),
        MouseButton::Left,
        Modifiers::none(),
    );

    wheel(cx, geometry.cell_center(2, 2), 3., Modifiers::none());
    assert_eq!(display_offset(&view, cx), 3);
    assert_eq!(take_input(&events), b"");
}

#[gpui::test]
fn on_the_alternate_screen_the_wheel_is_the_arrow_keys(cx: &mut TestAppContext) {
    let (view, cx, events, geometry) = open(cx, b"\x1b[?1049h");
    let position = geometry.cell_center(2, 2);

    wheel(cx, position, 2., Modifiers::none());
    assert_eq!(take_input(&events), b"\x1b[A\x1b[A");
    wheel(cx, position, -1., Modifiers::none());
    assert_eq!(take_input(&events), b"\x1b[B");

    // In the program's cursor mode, as a key press would send them.
    view.update(cx, |view, cx| view.feed(b"\x1b[?1h", cx));
    wheel(cx, position, 1., Modifiers::none());
    assert_eq!(take_input(&events), b"\x1bOA");

    // A program that took the mouse gets reports instead.
    view.update(cx, |view, cx| view.feed(CLICKS_SGR, cx));
    wheel(cx, position, 1., Modifiers::none());
    assert_eq!(take_input(&events), b"\x1b[<64;3;3M");

    // One that turned mode 1007 off and has not taken the mouse gets
    // nothing: the alternate screen has no scrollback to scroll.
    view.update(cx, |view, cx| view.feed(b"\x1b[?1000l\x1b[?1007l", cx));
    wheel(cx, position, 1., Modifiers::none());
    assert_eq!(take_input(&events), b"");
}

#[gpui::test]
fn on_the_normal_screen_the_wheel_is_never_the_arrow_keys(cx: &mut TestAppContext) {
    let mut output = fifty_rows();
    output.extend_from_slice(b"\x1b[?1007h");
    let (view, cx, events, geometry) = open(cx, &output);

    wheel(cx, geometry.cell_center(2, 2), 2., Modifiers::none());

    assert_eq!(take_input(&events), b"");
    assert_eq!(display_offset(&view, cx), 2);
}

#[gpui::test]
fn while_a_paste_waits_for_an_answer_no_click_reaches_the_program(cx: &mut TestAppContext) {
    let (view, cx, events, geometry) = open(cx, CLICKS_SGR);
    view.update(cx, |view, cx| view.ask_to_paste("one\ntwo".into(), cx));

    click(
        cx,
        geometry.cell_center(2, 2),
        MouseButton::Left,
        Modifiers::none(),
    );
    wheel(cx, geometry.cell_center(2, 2), 1., Modifiers::none());

    assert_eq!(take_input(&events), b"");
}

#[gpui::test]
fn the_view_says_while_the_program_has_the_mouse(cx: &mut TestAppContext) {
    let (view, cx, _events, _geometry) = open(cx, b"");
    let has_mouse =
        |cx: &mut VisualTestContext| view.read_with(cx, |view, _| view.program_has_mouse());
    assert!(!has_mouse(cx));

    view.update(cx, |view, cx| view.feed(b"\x1b[?1002h", cx));
    assert!(has_mouse(cx));
    view.update(cx, |view, cx| view.feed(b"\x1b[?1002l", cx));
    assert!(!has_mouse(cx));
}
