//! Words a program linked to an address (OSC 8).

use super::*;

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
