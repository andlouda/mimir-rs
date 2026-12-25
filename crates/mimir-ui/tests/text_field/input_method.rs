//! The field and the input method.

use super::*;

#[gpui::test]
fn an_input_method_reads_and_selects_in_utf16(cx: &mut TestAppContext) {
    let (field, cx, _events) = open(cx);
    set(&field, cx, OUTSIDE_THE_BMP);

    with_window(&field, cx, |field, window, cx| {
        assert_eq!(field.text_length_utf16(window, cx), Some(4));

        field.set_selected_text_range(1..3, window, cx);
        assert_eq!(field.selection(), 1..5);
        let selected = field
            .selected_text_range(false, window, cx)
            .expect("a field always has a selection");
        assert_eq!((selected.range, selected.reversed), (1..3, false));

        // A range that ends inside the emoji takes it whole and says so.
        let mut covered = None;
        let handed_out = field.text_for_range(0..2, &mut covered, window, cx);
        assert_eq!(handed_out.as_deref(), Some("e🙂"));
        assert_eq!(covered, Some(0..3));

        // Beyond the text is its end.
        field.set_selected_text_range(3..99, window, cx);
        assert_eq!(field.selection(), 5..8);
    });
}

#[gpui::test]
fn a_selection_made_backwards_is_reported_as_reversed(cx: &mut TestAppContext) {
    let (field, cx, _events) = open(cx);
    set(&field, cx, OUTSIDE_THE_BMP);
    cx.simulate_keystrokes("shift-left shift-left");

    let selected = with_window(&field, cx, |field, window, cx| {
        field.selected_text_range(false, window, cx)
    })
    .expect("a field always has a selection");

    assert_eq!((selected.range, selected.reversed), (1..4, true));
}

#[gpui::test]
fn an_input_method_replaces_the_range_it_names(cx: &mut TestAppContext) {
    let (field, cx, events) = open(cx);
    set(&field, cx, OUTSIDE_THE_BMP);

    with_window(&field, cx, |field, window, cx| {
        field.replace_text_in_range(Some(1..3), "ä", window, cx);
    });

    assert_eq!(text(&field, cx), "eä漢");
    assert_eq!(selection(&field, cx), 3..3);
    assert_eq!(changes(&events), 1);
}

#[gpui::test]
fn composed_text_is_marked_until_it_is_committed(cx: &mut TestAppContext) {
    let (field, cx, events) = open(cx);
    set(&field, cx, "A🙂Z");
    cx.simulate_keystrokes("left");

    with_window(&field, cx, |field, window, cx| {
        field.replace_and_mark_text_in_range(None, "に", None, window, cx);
        assert_eq!(field.text(), "A🙂にZ");
        assert_eq!(field.marked_text_range(window, cx), Some(3..4));

        // The next step of the composition replaces the marked text.
        field.replace_and_mark_text_in_range(None, "にほ", Some(2..2), window, cx);
        assert_eq!(field.text(), "A🙂にほZ");
        assert_eq!(field.marked_text_range(window, cx), Some(3..5));
        assert_eq!(field.selection(), 11..11);

        field.replace_text_in_range(None, "日本", window, cx);
        assert_eq!(field.text(), "A🙂日本Z");
        assert_eq!(field.marked_text_range(window, cx), None);
        assert_eq!(field.selection(), 11..11);
    });

    assert_eq!(changes(&events), 3, "each step changed the text once");
}

#[gpui::test]
fn text_from_an_input_method_is_made_one_line_too(cx: &mut TestAppContext) {
    let (field, cx, _events) = open(cx);

    with_window(&field, cx, |field, window, cx| {
        field.replace_text_in_range(None, "one\ntwo\u{7}", window, cx);
    });

    assert_eq!(text(&field, cx), "one two");
}

#[gpui::test]
fn marked_text_is_underlined(cx: &mut TestAppContext) {
    let (field, cx, _events) = open(cx);
    set(&field, cx, "ab");
    assert_eq!(underlines(cx), 0);

    with_window(&field, cx, |field, window, cx| {
        field.replace_and_mark_text_in_range(None, "にほ", None, window, cx);
    });
    assert_eq!(underlines(cx), 1);

    with_window(&field, cx, |field, window, cx| {
        field.unmark_text(window, cx)
    });
    assert_eq!(underlines(cx), 0);
    assert_eq!(text(&field, cx), "abにほ", "the text stays");
}

#[gpui::test]
fn an_input_method_learns_where_the_cursor_is(cx: &mut TestAppContext) {
    let (field, cx, _events) = open(cx);
    set(&field, cx, OUTSIDE_THE_BMP);
    let area = cx
        .debug_bounds("text-field")
        .expect("the field is in the window");

    let (start, end, index) = with_window(&field, cx, |field, window, cx| {
        let start = field.bounds_for_range(0..0, area, window, cx);
        let end = field.bounds_for_range(4..4, area, window, cx);
        // A point in the left half of "漢", the last character.
        let on_the_last = field
            .position_of(5)
            .map(|position| point(position.x + px(1.), position.y));
        let index =
            on_the_last.and_then(|position| field.character_index_for_point(position, window, cx));
        (start, end, index)
    });

    let (start, end) = (start.expect("painted"), end.expect("painted"));
    assert!(end.left() > start.left(), "{start:?} {end:?}");
    assert_eq!(index, Some(3), "in units of UTF-16");
}
