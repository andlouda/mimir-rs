//! Addresses written out in the terminal.

use super::*;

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
