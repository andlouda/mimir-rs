//! The placeholder, and what a masked field keeps to itself.

use super::*;

#[gpui::test]
fn the_placeholder_is_no_text(cx: &mut TestAppContext) {
    let (field, cx, events) = open(cx);

    field.update(cx, |field, cx| field.set_placeholder("host or address", cx));

    assert_eq!(text(&field, cx), "");
    assert_eq!(
        field.read_with(cx, |field, _| field.displayed_text()),
        "",
        "it is painted in the place of the text, it is not the text"
    );
    assert_eq!(*events.borrow(), []);

    cx.simulate_input("a");
    assert_eq!(text(&field, cx), "a");
}

#[gpui::test]
fn a_masked_field_shows_one_bullet_per_character(cx: &mut TestAppContext) {
    let (field, cx, _events) = open(cx);
    set(&field, cx, MIXED);
    assert_eq!(
        field.read_with(cx, |field, _| field.displayed_text()),
        MIXED
    );

    field.update(cx, |field, cx| field.set_masked(true, cx));

    assert_eq!(
        field.read_with(cx, |field, _| field.displayed_text()),
        "••••"
    );
    assert_eq!(text(&field, cx), MIXED, "the text itself is untouched");

    cx.simulate_input("x");
    assert_eq!(
        field.read_with(cx, |field, _| field.displayed_text()),
        "•••••"
    );
}

#[gpui::test]
fn a_masked_field_does_not_copy(cx: &mut TestAppContext) {
    let (field, cx, _events) = open(cx);
    field.update(cx, |field, cx| field.set_masked(true, cx));
    set(&field, cx, "open sesame");
    copy_elsewhere(cx, "kept");

    cx.simulate_keystrokes("ctrl-a ctrl-c");

    assert_eq!(selection(&field, cx), 0..11, "there was something to copy");
    assert_eq!(clipboard(cx).as_deref(), Some("kept"));
}

#[gpui::test]
fn a_masked_field_does_not_cut(cx: &mut TestAppContext) {
    let (field, cx, events) = open(cx);
    field.update(cx, |field, cx| field.set_masked(true, cx));
    set(&field, cx, "open sesame");
    copy_elsewhere(cx, "kept");

    cx.simulate_keystrokes("ctrl-a ctrl-x");

    assert_eq!(clipboard(cx).as_deref(), Some("kept"));
    assert_eq!(
        text(&field, cx),
        "open sesame",
        "nothing was removed either"
    );
    assert_eq!(*events.borrow(), []);
}

#[gpui::test]
fn a_masked_field_takes_a_paste(cx: &mut TestAppContext) {
    let (field, cx, events) = open(cx);
    field.update(cx, |field, cx| field.set_masked(true, cx));
    copy_elsewhere(cx, "open sesame");

    cx.simulate_keystrokes("ctrl-v");

    assert_eq!(text(&field, cx), "open sesame");
    assert_eq!(changes(&events), 1);
}

#[gpui::test]
fn a_masked_field_keeps_out_of_the_primary_selection(cx: &mut TestAppContext) {
    let (field, cx, _events) = open(cx);
    field.update(cx, |field, cx| field.set_masked(true, cx));
    set(&field, cx, "open sesame");
    select_elsewhere(cx, "kept");

    let (from, to) = (at(&field, cx, 0), at(&field, cx, 4));
    drag(cx, from, to);
    assert_eq!(selection(&field, cx), 0..4, "the drag did select");
    assert_eq!(primary(cx).as_deref(), Some("kept"));

    let position = at(&field, cx, 2);
    double_click(cx, position);
    assert_eq!(primary(cx).as_deref(), Some("kept"));
}

#[gpui::test]
fn a_masked_field_does_not_tell_where_its_words_are(cx: &mut TestAppContext) {
    let (field, cx, _events) = open(cx);
    field.update(cx, |field, cx| field.set_masked(true, cx));
    set(&field, cx, "open sesame");

    // A step over a word goes to the end of the text.
    cx.simulate_keystrokes("ctrl-left");
    assert_eq!(cursor(&field, cx), 0);
    cx.simulate_keystrokes("ctrl-right");
    assert_eq!(cursor(&field, cx), 11);
    cx.simulate_keystrokes("left left ctrl-shift-left");
    assert_eq!(selection(&field, cx), 0..9);

    // A double click takes everything.
    let position = at(&field, cx, 2);
    double_click(cx, position);
    assert_eq!(selection(&field, cx), 0..11);

    // Deleting a word deletes up to the end of the text.
    cx.simulate_keystrokes("end left left ctrl-backspace");
    assert_eq!(text(&field, cx), "me");
    cx.simulate_keystrokes("ctrl-delete");
    assert_eq!(text(&field, cx), "");
}

#[gpui::test]
fn a_masked_field_gives_the_input_method_no_text(cx: &mut TestAppContext) {
    let (field, cx, _events) = open(cx);
    field.update(cx, |field, cx| field.set_masked(true, cx));
    set(&field, cx, "open sesame");

    let (handed_out, covered, length) = with_window(&field, cx, |field, window, cx| {
        let mut covered = None;
        let handed_out = field.text_for_range(0..11, &mut covered, window, cx);
        (handed_out, covered, field.text_length_utf16(window, cx))
    });

    assert_eq!(handed_out, None);
    assert_eq!(covered, None);
    assert_eq!(length, Some(11), "it still learns how long the text is");
}
