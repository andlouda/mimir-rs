//! Addresses on the web in a terminal pane (docs/SPEC.md, section "Terminal
//! und Copy/Paste", "Links"): Ctrl and a click chooses one, also where the
//! terminal broke it over rows, and the pane tells its owner. The pane opens
//! nothing itself.
//!
//! Where the addresses are, cell by cell, is tested without a window in
//! `crates/mimir-term/tests/links.rs`. Positions come from the geometry the
//! element reports, never from fixed pixel values.

use std::cell::RefCell;
use std::rc::Rc;

use gpui::{
    rgb, ClipboardItem, Entity, Hsla, Modifiers, MouseButton, Pixels, Point, TestAppContext,
    VisualContext, VisualTestContext,
};
use mimir_term::Terminal;
use mimir_ui::terminal::{
    self, shortened_target, Geometry, LinkTarget, TerminalView, TerminalViewEvent, LINK_UNDERLINE,
};

type Events = Rc<RefCell<Vec<TerminalViewEvent>>>;

/// 44 characters. In a pane of 20 columns, behind "see ", it takes the
/// columns 4 to 19 of the first row, all of the second row and the columns
/// 0 to 7 of the third; " done" follows it there.
const ADDRESS: &str = "https://example.org/a/long/path/that/goes/on";

/// The cells of [`ADDRESS`] in such a pane, as the underline covers them:
/// the row, and the columns from and to, the end not included.
const ITS_CELLS: [(usize, usize, usize); 3] = [(0, 4, 20), (1, 0, 20), (2, 0, 8)];

fn wrapped() -> String {
    format!("see {ADDRESS} done")
}

/// A pane with the keyboard, `columns` wide, that shows `output`.
fn open<'a>(
    cx: &'a mut TestAppContext,
    columns: usize,
    output: &str,
) -> (
    Entity<TerminalView>,
    &'a mut VisualTestContext,
    Events,
    Geometry,
) {
    cx.update(terminal::init);
    let mut terminal = Terminal::new(columns, 24, 100);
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

fn clipboard(cx: &mut VisualTestContext) -> Option<String> {
    cx.read_from_clipboard().and_then(|item| item.text())
}

fn selected(view: &Entity<TerminalView>, cx: &mut VisualTestContext) -> Option<String> {
    view.read_with(cx, |view, _| view.selected_text())
}

/// Moves the pointer with no button held.
fn point_at(cx: &mut VisualTestContext, position: Point<Pixels>, modifiers: Modifiers) {
    cx.simulate_mouse_move(position, None, modifiers);
}

fn drag(cx: &mut VisualTestContext, from: Point<Pixels>, to: Point<Pixels>, modifiers: Modifiers) {
    cx.simulate_mouse_down(from, MouseButton::Left, modifiers);
    cx.simulate_mouse_move(to, MouseButton::Left, modifiers);
    cx.simulate_mouse_up(to, MouseButton::Left, modifiers);
}

fn right_click(cx: &mut VisualTestContext, position: Point<Pixels>) {
    cx.simulate_mouse_down(position, MouseButton::Right, Modifiers::none());
    cx.simulate_mouse_up(position, MouseButton::Right, Modifiers::none());
}

fn click_entry(cx: &mut VisualTestContext, entry: &'static str) {
    let bounds = cx
        .debug_bounds(entry)
        .unwrap_or_else(|| panic!("the menu has no entry {entry}"));
    cx.simulate_click(bounds.center(), Modifiers::none());
}

/// The cells under which the line of an address is painted: per row the
/// columns from and to, the end not included, the rows from the top.
fn underlined(cx: &mut VisualTestContext, geometry: Geometry) -> Vec<(usize, usize, usize)> {
    let line: Hsla = rgb(LINK_UNDERLINE).into();
    let cell_width = f32::from(geometry.cell_width);
    let line_height = f32::from(geometry.line_height);
    let mut cells: Vec<(usize, usize, usize)> = cx.update(|window, _| {
        let scale = window.scale_factor();
        window
            .painted_quads()
            .iter()
            .filter(|quad| quad.background.as_solid() == Some(line))
            .map(|quad| {
                let left = quad.bounds.origin.x.0 / scale - f32::from(geometry.bounds.origin.x);
                let top = quad.bounds.origin.y.0 / scale - f32::from(geometry.bounds.origin.y);
                let width = quad.bounds.size.width.0 / scale;
                let height = quad.bounds.size.height.0 / scale;
                assert!(
                    height < line_height / 2.,
                    "a line under the text, not an area: {height} pixels high"
                );
                (
                    (top / line_height).floor() as usize,
                    (left / cell_width).round() as usize,
                    ((left + width) / cell_width).round() as usize,
                )
            })
            .collect()
    });
    cells.sort_unstable();
    cells
}

#[gpui::test]
fn ctrl_and_a_click_on_any_row_of_a_wrapped_address_chooses_the_whole_address(
    cx: &mut TestAppContext,
) {
    let (view, cx, events, geometry) = open(cx, 20, &wrapped());
    cx.write_to_clipboard(ClipboardItem::new_string("kept".into()));

    // Its first and its last cell, and cells of every row in between.
    for (row, column) in [(0, 4), (0, 19), (1, 0), (1, 12), (2, 0), (2, 7)] {
        cx.simulate_click(geometry.cell_center(row, column), Modifiers::control());

        assert_eq!(
            *events.borrow(),
            [TerminalViewEvent::LinkChosen(ADDRESS.to_owned())],
            "row {row}, column {column}"
        );
        events.borrow_mut().clear();
    }

    // The click selects nothing and copies nothing: it is not the start
    // of a drag.
    view.read_with(cx, |view, _| assert!(view.selection().is_none()));
    assert_eq!(clipboard(cx).as_deref(), Some("kept"));
}

#[gpui::test]
fn ctrl_and_a_click_leaves_a_selection_as_it_is(cx: &mut TestAppContext) {
    let (view, cx, events, geometry) = open(cx, 20, &wrapped());
    drag(
        cx,
        geometry.cell_center(2, 9),
        geometry.cell_center(2, 12),
        Modifiers::none(),
    );
    assert_eq!(selected(&view, cx).as_deref(), Some("done"));

    cx.simulate_click(geometry.cell_center(1, 3), Modifiers::control());

    assert_eq!(chosen(&events), [ADDRESS]);
    assert_eq!(selected(&view, cx).as_deref(), Some("done"));
    assert_eq!(clipboard(cx).as_deref(), Some("done"));
}

#[gpui::test]
fn a_click_without_ctrl_selects_as_before_and_chooses_nothing(cx: &mut TestAppContext) {
    let (view, cx, events, geometry) = open(cx, 20, &wrapped());

    // A plain click on the address.
    cx.simulate_click(geometry.cell_center(1, 5), Modifiers::none());
    assert_eq!(*events.borrow(), []);
    assert_eq!(selected(&view, cx), None);

    // A drag over its first four cells, and one with Shift held.
    drag(
        cx,
        geometry.cell_center(0, 4),
        geometry.cell_center(0, 7),
        Modifiers::none(),
    );
    assert_eq!(selected(&view, cx).as_deref(), Some("http"));
    assert_eq!(clipboard(cx).as_deref(), Some("http"));
    drag(
        cx,
        geometry.cell_center(0, 12),
        geometry.cell_center(0, 18),
        Modifiers::shift(),
    );
    assert_eq!(selected(&view, cx).as_deref(), Some("example"));

    // Other keys than Ctrl choose nothing either.
    for modifiers in [Modifiers::shift(), Modifiers::alt()] {
        cx.simulate_click(geometry.cell_center(1, 5), modifiers);
    }
    assert_eq!(*events.borrow(), []);
}

#[gpui::test]
fn ctrl_and_a_click_beside_an_address_does_nothing_new(cx: &mut TestAppContext) {
    let (view, cx, events, geometry) = open(cx, 20, &wrapped());

    // The word before it and the blank between them, the blank behind it
    // and the word that follows, and rows without text.
    for (row, column) in [(0, 1), (0, 3), (2, 8), (2, 10), (3, 0), (10, 10)] {
        cx.simulate_click(geometry.cell_center(row, column), Modifiers::control());
    }
    assert_eq!(*events.borrow(), []);
    assert_eq!(selected(&view, cx), None);

    // With Ctrl held a drag that starts there selects as without it.
    drag(
        cx,
        geometry.cell_center(0, 0),
        geometry.cell_center(0, 2),
        Modifiers::control(),
    );
    assert_eq!(selected(&view, cx).as_deref(), Some("see"));
    assert_eq!(clipboard(cx).as_deref(), Some("see"));
    assert_eq!(*events.borrow(), []);
}

#[gpui::test]
fn only_an_address_that_passes_the_rule_can_be_chosen(cx: &mut TestAppContext) {
    // A user name before the host, another scheme, a host that only looks
    // like ASCII: each on a row of its own, from the first column.
    let output = "https://user@host.example/\r\njavascript:alert(1)\r\nhttps://ex\u{430}mple.org/";
    let (_view, cx, events, geometry) = open(cx, 40, output);

    for row in 0..3 {
        point_at(cx, geometry.cell_center(row, 10), Modifiers::control());
        assert_eq!(underlined(cx, geometry), [], "row {row}");
        cx.simulate_click(geometry.cell_center(row, 10), Modifiers::control());
    }

    assert_eq!(*events.borrow(), []);
}

#[gpui::test]
fn an_address_in_the_scrollback_is_chosen_where_it_is_shown(cx: &mut TestAppContext) {
    // 31 lines in 24 rows: the first one, with the address, is seven rows
    // up in the scrollback.
    let mut output = String::from("see https://example.org/a");
    for line in 1..=30 {
        output.push_str(&format!("\r\nline {line}"));
    }
    let (view, cx, events, geometry) = open(cx, 40, &output);
    cx.simulate_click(geometry.cell_center(0, 10), Modifiers::control());
    assert_eq!(*events.borrow(), [], "the first row shows another line");

    view.update(cx, |view, cx| view.scroll_display(7, cx));
    cx.simulate_click(geometry.cell_center(0, 10), Modifiers::control());

    assert_eq!(chosen(&events), ["https://example.org/a"]);
}

#[gpui::test]
fn a_program_that_took_the_mouse_keeps_ctrl_and_a_click_and_ctrl_shift_chooses(
    cx: &mut TestAppContext,
) {
    let (view, cx, events, geometry) = open(cx, 20, &wrapped());
    // The program asks to be told of clicks, as the interface of an agent
    // does.
    view.update(cx, |view, cx| view.feed(b"\x1b[?1000h", cx));

    // Ctrl and a click is the program's there, like every click: the pane
    // chooses no address with it.
    cx.simulate_click(geometry.cell_center(1, 5), Modifiers::control());
    assert_eq!(chosen(&events), Vec::<String>::new());

    // With Shift as well it is Mimir's, as Shift and a drag selects there.
    cx.simulate_click(geometry.cell_center(1, 5), Modifiers::control_shift());
    assert_eq!(chosen(&events), [ADDRESS]);
    view.read_with(cx, |view, _| assert!(view.selection().is_none()));

    // Once the program has given the mouse back, Ctrl alone chooses again.
    events.borrow_mut().clear();
    view.update(cx, |view, cx| view.feed(b"\x1b[?1000l", cx));
    cx.simulate_click(geometry.cell_center(1, 5), Modifiers::control());
    assert_eq!(chosen(&events), [ADDRESS]);
}

#[gpui::test]
fn ctrl_shift_and_a_click_chooses_in_any_pane(cx: &mut TestAppContext) {
    // Whoever learned the gesture in the interface of an agent need not
    // know which program has the mouse.
    let (_view, cx, events, geometry) = open(cx, 20, &wrapped());

    cx.simulate_click(geometry.cell_center(2, 3), Modifiers::control_shift());

    assert_eq!(chosen(&events), [ADDRESS]);
}

#[gpui::test]
fn the_address_under_the_pointer_is_underlined_on_all_its_rows_only_while_ctrl_is_held(
    cx: &mut TestAppContext,
) {
    let (_view, cx, events, geometry) = open(cx, 20, &wrapped());
    assert_eq!(underlined(cx, geometry), []);

    // The pointer alone underlines nothing.
    point_at(cx, geometry.cell_center(1, 5), Modifiers::none());
    assert_eq!(underlined(cx, geometry), []);

    // With Ctrl: every row of the address, whichever row the pointer is on.
    point_at(cx, geometry.cell_center(1, 5), Modifiers::control());
    assert_eq!(underlined(cx, geometry), ITS_CELLS);
    point_at(cx, geometry.cell_center(2, 7), Modifiers::control());
    assert_eq!(underlined(cx, geometry), ITS_CELLS);
    point_at(cx, geometry.cell_center(0, 4), Modifiers::control());
    assert_eq!(underlined(cx, geometry), ITS_CELLS);

    // Beside the address, with Ctrl still held, nothing is underlined.
    point_at(cx, geometry.cell_center(2, 8), Modifiers::control());
    assert_eq!(underlined(cx, geometry), []);
    point_at(cx, geometry.cell_center(0, 1), Modifiers::control());
    assert_eq!(underlined(cx, geometry), []);

    // Back on it, and Ctrl let go.
    point_at(cx, geometry.cell_center(1, 0), Modifiers::control());
    assert_eq!(underlined(cx, geometry), ITS_CELLS);
    point_at(cx, geometry.cell_center(1, 0), Modifiers::none());
    assert_eq!(underlined(cx, geometry), []);

    // Looking chooses nothing.
    assert_eq!(*events.borrow(), []);
}

#[gpui::test]
fn pressing_and_letting_go_of_ctrl_over_an_address_shows_and_takes_the_line(
    cx: &mut TestAppContext,
) {
    let (_view, cx, _events, geometry) = open(cx, 20, &wrapped());
    // The pointer rests on the address; only the key moves.
    point_at(cx, geometry.cell_center(1, 5), Modifiers::none());
    assert_eq!(underlined(cx, geometry), []);

    cx.simulate_modifiers_change(Modifiers::control());
    assert_eq!(underlined(cx, geometry), ITS_CELLS);

    cx.simulate_modifiers_change(Modifiers::none());
    assert_eq!(underlined(cx, geometry), []);

    // Beside the address the key shows nothing.
    point_at(cx, geometry.cell_center(5, 5), Modifiers::none());
    cx.simulate_modifiers_change(Modifiers::control());
    assert_eq!(underlined(cx, geometry), []);
}

#[gpui::test]
fn where_a_program_took_the_mouse_the_line_shows_with_ctrl_and_shift(cx: &mut TestAppContext) {
    let (view, cx, _events, geometry) = open(cx, 20, &wrapped());
    view.update(cx, |view, cx| view.feed(b"\x1b[?1000h", cx));

    // The line says what a click would choose: nothing with Ctrl alone.
    point_at(cx, geometry.cell_center(1, 5), Modifiers::control());
    assert_eq!(underlined(cx, geometry), []);

    point_at(cx, geometry.cell_center(1, 5), Modifiers::control_shift());
    assert_eq!(underlined(cx, geometry), ITS_CELLS);
}

#[gpui::test]
fn the_line_is_under_what_the_pane_shows_now(cx: &mut TestAppContext) {
    let (view, cx, _events, geometry) = open(cx, 20, &wrapped());
    point_at(cx, geometry.cell_center(1, 5), Modifiers::control());
    assert_eq!(underlined(cx, geometry), ITS_CELLS);

    // The program writes over the end of the address: a blank in the
    // second row, column 10. The pointer has not moved.
    view.update(cx, |view, cx| view.feed(b"\x1b[2;11H \x1b[4;1H", cx));
    assert_eq!(underlined(cx, geometry), [(0, 4, 20), (1, 0, 10)]);

    // And erases the screen: there is nothing to underline.
    view.update(cx, |view, cx| view.feed(b"\x1b[2J", cx));
    assert_eq!(underlined(cx, geometry), []);
}

#[gpui::test]
fn the_menu_opened_over_an_address_copies_the_whole_address(cx: &mut TestAppContext) {
    let (_view, cx, events, geometry) = open(cx, 20, &wrapped());
    cx.write_to_clipboard(ClipboardItem::new_string("other".into()));

    // On its second row: what is copied has no line breaks of the rows.
    right_click(cx, geometry.cell_center(1, 5));
    click_entry(cx, "menu-copy-address");

    assert_eq!(clipboard(cx).as_deref(), Some(ADDRESS));
    assert!(cx.debug_bounds("context-menu").is_none(), "the menu closed");
    // Copying opens nothing.
    assert_eq!(*events.borrow(), []);
}

#[gpui::test]
fn the_menu_opened_beside_an_address_has_no_entry_for_one(cx: &mut TestAppContext) {
    let (_view, cx, _events, geometry) = open(cx, 20, &wrapped());

    right_click(cx, geometry.cell_center(10, 10));
    assert!(cx.debug_bounds("context-menu").is_some());
    assert!(cx.debug_bounds("menu-copy-address").is_none());
    assert!(cx.debug_bounds("menu-copy").is_some());
    cx.simulate_keystrokes("escape");

    // Over the address it has one, and beside it again none: the menu
    // keeps nothing from the time before.
    right_click(cx, geometry.cell_center(0, 10));
    assert!(cx.debug_bounds("menu-copy-address").is_some());
    cx.simulate_keystrokes("escape");
    right_click(cx, geometry.cell_center(0, 1));
    assert!(cx.debug_bounds("context-menu").is_some());
    assert!(cx.debug_bounds("menu-copy-address").is_none());
}

#[gpui::test]
fn the_menu_has_no_entry_for_what_is_no_address_on_the_web(cx: &mut TestAppContext) {
    let (_view, cx, _events, geometry) = open(cx, 40, "https://user@host.example/");

    right_click(cx, geometry.cell_center(0, 10));

    assert!(cx.debug_bounds("context-menu").is_some());
    assert!(cx.debug_bounds("menu-copy-address").is_none());
}

// Text a program linked to a target of its own (OSC 8), as Claude Code
// shows "MR !222" for the page of a merge request (docs/SPEC.md, "Links mit
// eigenem Ziel").

/// The page the merge request link leads to.
const MR: &str = "https://gitlab.example/g/p/-/merge_requests/222";

/// `words` linked to `target`.
fn osc8(target: &str, words: &str) -> String {
    format!("\x1b]8;;{target}\x1b\\{words}\x1b]8;;\x1b\\")
}

/// "see MR !222 now": the linked words in the columns 4 to 10 of row 0.
fn merge_request() -> String {
    format!("see {} now", osc8(MR, "MR !222"))
}

fn target_shown(view: &Entity<TerminalView>, cx: &mut VisualTestContext) -> Option<LinkTarget> {
    view.read_with(cx, |view, _| view.link_target_shown())
}

#[gpui::test]
fn ctrl_and_a_click_on_linked_words_chooses_their_target(cx: &mut TestAppContext) {
    let (view, cx, events, geometry) = open(cx, 40, &merge_request());

    for column in [4, 7, 10] {
        cx.simulate_click(geometry.cell_center(0, column), Modifiers::control());
        assert_eq!(
            *events.borrow(),
            [TerminalViewEvent::LinkChosen(MR.to_owned())],
            "column {column}"
        );
        events.borrow_mut().clear();
    }
    // Beside the words, and without Ctrl, nothing is chosen.
    for column in [3, 11] {
        cx.simulate_click(geometry.cell_center(0, column), Modifiers::control());
    }
    cx.simulate_click(geometry.cell_center(0, 6), Modifiers::none());
    assert_eq!(*events.borrow(), []);
    view.read_with(cx, |view, _| assert!(view.selection().is_none()));
}

#[gpui::test]
fn ctrl_on_linked_words_underlines_them_and_shows_the_target_at_the_foot(cx: &mut TestAppContext) {
    let (view, cx, events, geometry) = open(cx, 40, &merge_request());

    point_at(cx, geometry.cell_center(0, 6), Modifiers::control());

    assert_eq!(underlined(cx, geometry), [(0, 4, 11)]);
    assert_eq!(
        target_shown(&view, cx),
        Some(LinkTarget {
            target: MR.to_owned(),
            words_differ: false,
        })
    );
    // A line across the foot of the pane, over the grid.
    let line = cx
        .debug_bounds("terminal-link-target-line")
        .expect("the line that shows the target");
    let pane = geometry.bounds;
    let near = |a: Pixels, b: Pixels| (f32::from(a) - f32::from(b)).abs() < 1.;
    assert!(near(line.bottom(), pane.bottom()), "{line:?} in {pane:?}");
    assert!(near(line.left(), pane.left()), "{line:?} in {pane:?}");
    assert!(near(line.right(), pane.right()), "{line:?} in {pane:?}");
    assert!(line.top() > pane.top(), "{line:?} in {pane:?}");
    assert!(cx.debug_bounds("terminal-link-target").is_some());
    assert!(cx.debug_bounds("terminal-link-target-differs").is_none());

    // Ctrl let go: no line, nothing underlined. Looking chose nothing.
    point_at(cx, geometry.cell_center(0, 6), Modifiers::none());
    assert_eq!(underlined(cx, geometry), []);
    assert_eq!(target_shown(&view, cx), None);
    assert!(cx.debug_bounds("terminal-link-target-line").is_none());
    assert_eq!(*events.borrow(), []);
}

#[gpui::test]
fn without_ctrl_or_beside_the_words_the_target_is_not_shown(cx: &mut TestAppContext) {
    let (view, cx, _events, geometry) = open(cx, 40, &merge_request());

    point_at(cx, geometry.cell_center(0, 6), Modifiers::none());
    assert_eq!(target_shown(&view, cx), None);
    assert!(cx.debug_bounds("terminal-link-target-line").is_none());

    point_at(cx, geometry.cell_center(0, 12), Modifiers::control());
    assert_eq!(target_shown(&view, cx), None);
    assert!(cx.debug_bounds("terminal-link-target-line").is_none());

    // Pressing Ctrl while the pointer rests on the words shows it.
    point_at(cx, geometry.cell_center(0, 6), Modifiers::none());
    cx.simulate_modifiers_change(Modifiers::control());
    assert!(cx.debug_bounds("terminal-link-target-line").is_some());
    cx.simulate_modifiers_change(Modifiers::none());
    assert!(cx.debug_bounds("terminal-link-target-line").is_none());
}

#[gpui::test]
fn a_written_address_needs_no_line_at_the_foot(cx: &mut TestAppContext) {
    let output = format!("{} https://example.org/a", osc8(MR, "MR !222"));
    let (view, cx, _events, geometry) = open(cx, 40, &output);

    // The written address in the columns 8 to 28: its words are its target.
    point_at(cx, geometry.cell_center(0, 12), Modifiers::control());
    assert_eq!(underlined(cx, geometry), [(0, 8, 29)]);
    assert_eq!(target_shown(&view, cx), None);
    assert!(cx.debug_bounds("terminal-link-target-line").is_none());

    // The linked words beside it have their line.
    point_at(cx, geometry.cell_center(0, 2), Modifiers::control());
    assert_eq!(underlined(cx, geometry), [(0, 0, 7)]);
    assert!(cx.debug_bounds("terminal-link-target-line").is_some());
}

#[gpui::test]
fn the_line_warns_when_the_words_name_another_address(cx: &mut TestAppContext) {
    let other = "https://evil.example/x";
    let output = format!(
        "{}\r\n{}",
        osc8(other, "https://example.org/a"),
        osc8(other, "https://evil.example/x/")
    );
    let (view, cx, events, geometry) = open(cx, 40, &output);

    point_at(cx, geometry.cell_center(0, 5), Modifiers::control());
    assert_eq!(
        target_shown(&view, cx),
        Some(LinkTarget {
            target: other.to_owned(),
            words_differ: true,
        })
    );
    assert!(cx.debug_bounds("terminal-link-target-differs").is_some());
    assert!(cx.debug_bounds("terminal-link-target").is_some());

    // The click opens the target, not the address of the words.
    cx.simulate_click(geometry.cell_center(0, 5), Modifiers::control());
    assert_eq!(chosen(&events), [other]);

    // Words that name the target itself, with a slash more, are no warning.
    point_at(cx, geometry.cell_center(1, 5), Modifiers::control());
    assert_eq!(
        target_shown(&view, cx),
        Some(LinkTarget {
            target: other.to_owned(),
            words_differ: false,
        })
    );
    assert!(cx.debug_bounds("terminal-link-target-differs").is_none());
}

#[gpui::test]
fn linked_words_whose_target_is_no_address_are_no_link(cx: &mut TestAppContext) {
    // Words that write an address do not make up for the target.
    let output = [
        osc8("javascript:alert(1)", "https://example.org/a"),
        osc8("file:///etc/passwd", "MR !222"),
        osc8("https://user@gitlab.example/g/p", "MR !222"),
    ]
    .join("\r\n");
    let (view, cx, events, geometry) = open(cx, 40, &output);

    for row in 0..3 {
        point_at(cx, geometry.cell_center(row, 3), Modifiers::control());
        assert_eq!(underlined(cx, geometry), [], "row {row}");
        assert_eq!(target_shown(&view, cx), None, "row {row}");
        assert!(cx.debug_bounds("terminal-link-target-line").is_none());
        cx.simulate_click(geometry.cell_center(row, 3), Modifiers::control());
        right_click(cx, geometry.cell_center(row, 3));
        assert!(cx.debug_bounds("menu-copy-address").is_none(), "row {row}");
        cx.simulate_keystrokes("escape");
    }
    assert_eq!(*events.borrow(), []);
}

#[gpui::test]
fn the_menu_opened_over_linked_words_copies_their_target(cx: &mut TestAppContext) {
    let (_view, cx, events, geometry) = open(cx, 40, &merge_request());
    cx.write_to_clipboard(ClipboardItem::new_string("other".into()));

    right_click(cx, geometry.cell_center(0, 6));
    click_entry(cx, "menu-copy-address");

    assert_eq!(clipboard(cx).as_deref(), Some(MR));
    assert_eq!(*events.borrow(), []);
}

#[test]
fn a_target_too_long_for_the_line_keeps_its_scheme_and_host() {
    // Whole where it fits.
    assert_eq!(shortened_target(MR, 100), MR);
    assert_eq!(shortened_target(MR, MR.chars().count()), MR);
    // The end of the path gives way.
    assert_eq!(
        shortened_target(MR, 30),
        "https://gitlab.example/g/p/-/\u{2026}"
    );
    assert_eq!(shortened_target(MR, 30).chars().count(), 30);
    // Scheme and host stay whole even where there is less room.
    assert_eq!(shortened_target(MR, 10), "https://gitlab.example\u{2026}");
    assert_eq!(shortened_target(MR, 0), "https://gitlab.example\u{2026}");
    assert_eq!(
        shortened_target("https://gitlab.example", 5),
        "https://gitlab.example"
    );
    assert_eq!(
        shortened_target("https://gitlab.example?q=1", 5),
        "https://gitlab.example\u{2026}"
    );
}

#[gpui::test]
fn the_line_moves_to_the_top_where_it_would_cover_the_link(cx: &mut TestAppContext) {
    // The linked words on the last of the 24 rows, in the columns 4 to 10;
    // on the row above them words that name another address, so that the
    // line needs two rows of text there.
    let other = "https://evil.example/x";
    let output = format!(
        "{}{}\r\n{}",
        "\r\n".repeat(22),
        osc8(other, "https://example.org/a"),
        merge_request()
    );
    let (view, cx, _events, geometry) = open(cx, 40, &output);
    let pane = geometry.bounds;
    let near = |a: Pixels, b: Pixels| (f32::from(a) - f32::from(b)).abs() < 1.;

    for (row, columns) in [(23_usize, 4_usize..11), (22, 0..21)] {
        point_at(cx, geometry.cell_center(row, 5), Modifiers::control());
        assert!(target_shown(&view, cx).is_some(), "row {row}");
        let line = cx
            .debug_bounds("terminal-link-target-line")
            .expect("the line that shows the target");
        assert!(
            near(line.top(), pane.top()),
            "row {row}: {line:?} in {pane:?}"
        );
        // None of the cells of the link lies under the line.
        let cells = gpui::Bounds::new(
            gpui::point(
                pane.left() + geometry.cell_width * columns.start,
                pane.top() + geometry.line_height * row,
            ),
            gpui::size(
                geometry.cell_width * (columns.end - columns.start),
                geometry.line_height,
            ),
        );
        assert!(
            !line.intersects(&cells),
            "row {row}: {line:?} over {cells:?}"
        );
    }

    // A link far from the foot keeps the line there.
    view.update(cx, |view, cx| view.feed(b"\x1b[H\x1b[2K", cx));
    view.update(cx, |view, cx| view.feed(merge_request().as_bytes(), cx));
    point_at(cx, geometry.cell_center(0, 5), Modifiers::control());
    let line = cx
        .debug_bounds("terminal-link-target-line")
        .expect("the line that shows the target");
    assert!(near(line.bottom(), pane.bottom()), "{line:?} in {pane:?}");
}

// Merge requests and issues named by their number (docs/SPEC.md, "MR- und
// Issue-Verweise"): links to the address Mimir makes from the remote of the
// pane, only once the remote is known. Which text is one is tested without
// a window in `crates/mimir-term/tests/references.rs`.

const GITLAB: &str = "https://gitlab.example.org/group/project";
const GITHUB: &str = "https://github.com/owner/repo";
const GITLAB_MR: &str = "https://gitlab.example.org/group/project/-/merge_requests/243";
const GITLAB_ISSUE: &str = "https://gitlab.example.org/group/project/-/issues/17";
const GITHUB_ISSUE: &str = "https://github.com/owner/repo/issues/17";

/// `!243` in the columns 4 to 7 of row 0, `#17` in the columns 13 to 15.
const REFERENCES: &str = "see !243 and #17 now";

fn tell_remote(view: &Entity<TerminalView>, cx: &mut VisualTestContext, remote: Option<&str>) {
    view.update(cx, |view, cx| {
        view.set_remote(remote.map(str::to_owned), cx)
    });
    cx.run_until_parked();
}

/// How often the pane asked its owner for the remote.
fn remote_wanted(events: &Events) -> usize {
    events
        .borrow()
        .iter()
        .filter(|event| **event == TerminalViewEvent::RemoteWanted)
        .count()
}

#[gpui::test]
fn ctrl_and_a_click_on_a_reference_opens_the_address_made_from_a_gitlab_remote(
    cx: &mut TestAppContext,
) {
    let (view, cx, events, geometry) = open(cx, 40, REFERENCES);
    tell_remote(&view, cx, Some(GITLAB));

    // Underlined like an address, and the line at the foot shows where it
    // leads before anything is opened.
    point_at(cx, geometry.cell_center(0, 5), Modifiers::control());
    assert_eq!(underlined(cx, geometry), [(0, 4, 8)]);
    assert_eq!(
        target_shown(&view, cx),
        Some(LinkTarget {
            target: GITLAB_MR.to_owned(),
            words_differ: false,
        })
    );
    assert!(cx.debug_bounds("terminal-link-target").is_some());
    assert!(cx.debug_bounds("terminal-link-target-differs").is_none());
    assert_eq!(chosen(&events), Vec::<String>::new());

    cx.simulate_click(geometry.cell_center(0, 5), Modifiers::control());
    assert_eq!(chosen(&events), [GITLAB_MR]);

    point_at(cx, geometry.cell_center(0, 15), Modifiers::control());
    assert_eq!(underlined(cx, geometry), [(0, 13, 16)]);
    assert_eq!(
        target_shown(&view, cx).map(|shown| shown.target),
        Some(GITLAB_ISSUE.to_owned())
    );
    cx.simulate_click(geometry.cell_center(0, 13), Modifiers::control());
    assert_eq!(chosen(&events), [GITLAB_MR, GITLAB_ISSUE]);

    // Beside them, and without Ctrl, nothing is chosen.
    cx.simulate_click(geometry.cell_center(0, 9), Modifiers::control());
    cx.simulate_click(geometry.cell_center(0, 5), Modifiers::none());
    assert_eq!(chosen(&events), [GITLAB_MR, GITLAB_ISSUE]);
}

#[gpui::test]
fn with_a_github_remote_an_issue_leads_to_its_page_and_a_merge_request_is_no_link(
    cx: &mut TestAppContext,
) {
    let (view, cx, events, geometry) = open(cx, 40, REFERENCES);
    tell_remote(&view, cx, Some(GITHUB));

    point_at(cx, geometry.cell_center(0, 14), Modifiers::control());
    assert_eq!(underlined(cx, geometry), [(0, 13, 16)]);
    assert_eq!(
        target_shown(&view, cx).map(|shown| shown.target),
        Some(GITHUB_ISSUE.to_owned())
    );
    cx.simulate_click(geometry.cell_center(0, 14), Modifiers::control());
    assert_eq!(chosen(&events), [GITHUB_ISSUE]);

    // GitHub has no merge requests.
    point_at(cx, geometry.cell_center(0, 5), Modifiers::control());
    assert_eq!(underlined(cx, geometry), []);
    assert_eq!(target_shown(&view, cx), None);
    cx.simulate_click(geometry.cell_center(0, 5), Modifiers::control());
    assert_eq!(chosen(&events), [GITHUB_ISSUE]);
}

#[gpui::test]
fn without_a_known_remote_a_reference_is_text(cx: &mut TestAppContext) {
    let (view, cx, events, geometry) = open(cx, 40, REFERENCES);

    for remote in [None, Some("https://git.example.org/group/project")] {
        tell_remote(&view, cx, remote);
        for column in [5, 14] {
            point_at(cx, geometry.cell_center(0, column), Modifiers::control());
            assert_eq!(underlined(cx, geometry), [], "{remote:?} {column}");
            assert_eq!(target_shown(&view, cx), None);
            assert!(cx.debug_bounds("terminal-link-target-line").is_none());
            cx.simulate_click(geometry.cell_center(0, column), Modifiers::control());
            right_click(cx, geometry.cell_center(0, column));
            assert!(cx.debug_bounds("menu-copy-address").is_none());
            cx.simulate_keystrokes("escape");
        }
    }
    assert_eq!(chosen(&events), Vec::<String>::new());
}

#[gpui::test]
fn the_menu_opened_over_a_reference_copies_the_full_address(cx: &mut TestAppContext) {
    let (view, cx, events, geometry) = open(cx, 40, REFERENCES);
    tell_remote(&view, cx, Some(GITLAB));
    cx.write_to_clipboard(ClipboardItem::new_string("other".into()));

    right_click(cx, geometry.cell_center(0, 6));
    click_entry(cx, "menu-copy-address");

    assert_eq!(clipboard(cx).as_deref(), Some(GITLAB_MR));
    assert!(cx.debug_bounds("context-menu").is_none(), "the menu closed");
    assert_eq!(chosen(&events), Vec::<String>::new());
}

#[gpui::test]
fn the_pane_asks_for_the_remote_when_ctrl_goes_down_and_not_again_while_it_is_fresh(
    cx: &mut TestAppContext,
) {
    let (view, cx, events, geometry) = open(cx, 40, REFERENCES);
    // A pane whose owner does not tell the remote never asks.
    point_at(cx, geometry.cell_center(0, 5), Modifiers::control());
    point_at(cx, geometry.cell_center(0, 5), Modifiers::none());
    assert_eq!(remote_wanted(&events), 0);

    view.update(cx, |view, _| view.watch_remote());
    // Moving without Ctrl asks nothing.
    point_at(cx, geometry.cell_center(0, 6), Modifiers::none());
    assert_eq!(remote_wanted(&events), 0);
    // Ctrl over the pane asks, once while the question is on its way.
    cx.simulate_modifiers_change(Modifiers::control());
    assert_eq!(remote_wanted(&events), 1);
    cx.simulate_modifiers_change(Modifiers::none());
    cx.simulate_modifiers_change(Modifiers::control());
    assert_eq!(remote_wanted(&events), 1);
    assert_eq!(underlined(cx, geometry), []);

    // The answer comes while Ctrl is held: the reference under the pointer
    // is underlined without another move.
    tell_remote(&view, cx, Some(GITLAB));
    assert_eq!(underlined(cx, geometry), [(0, 4, 8)]);

    // A fresh answer is not asked for again, by Ctrl or by the menu.
    cx.simulate_modifiers_change(Modifiers::none());
    cx.simulate_modifiers_change(Modifiers::control());
    cx.simulate_modifiers_change(Modifiers::none());
    right_click(cx, geometry.cell_center(0, 10));
    cx.simulate_keystrokes("escape");
    assert_eq!(remote_wanted(&events), 1);
    // Asking opens nothing.
    assert_eq!(chosen(&events), Vec::<String>::new());
}

#[gpui::test]
fn the_menu_over_a_reference_offers_its_address_once_the_remote_is_there(cx: &mut TestAppContext) {
    let (view, cx, events, geometry) = open(cx, 40, REFERENCES);
    view.update(cx, |view, _| view.watch_remote());

    right_click(cx, geometry.cell_center(0, 14));
    assert_eq!(remote_wanted(&events), 1);
    assert!(cx.debug_bounds("context-menu").is_some());
    assert!(cx.debug_bounds("menu-copy-address").is_none());

    // The answer arrives while the menu is open.
    tell_remote(&view, cx, Some(GITLAB));
    click_entry(cx, "menu-copy-address");
    assert_eq!(clipboard(cx).as_deref(), Some(GITLAB_ISSUE));
}

#[gpui::test]
fn a_reference_in_linked_words_or_in_an_address_follows_the_link_and_not_the_remote(
    cx: &mut TestAppContext,
) {
    // The words "MR !222" lead to their own target; `#17` in an address is
    // part of the address.
    let output = format!("{}\r\nhttps://example.org/(#17)", merge_request());
    let (view, cx, events, geometry) = open(cx, 40, &output);
    tell_remote(&view, cx, Some(GITLAB));

    cx.simulate_click(geometry.cell_center(0, 8), Modifiers::control());
    cx.simulate_click(geometry.cell_center(1, 22), Modifiers::control());
    assert_eq!(chosen(&events), [MR, "https://example.org/(#17)"]);
}
