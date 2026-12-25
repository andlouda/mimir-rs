//! The keys of the field, and the clipboard.

use super::*;

#[gpui::test]
fn typed_characters_arrive_in_the_field(cx: &mut TestAppContext) {
    let (field, cx, events) = open(cx);

    cx.simulate_input("Grüße 漢 🙂");

    assert_eq!(text(&field, cx), "Grüße 漢 🙂");
    assert_eq!(cursor(&field, cx), "Grüße 漢 🙂".len());
    assert_eq!(changes(&events), 9, "one for each character");
}

#[gpui::test]
fn typing_replaces_the_selection(cx: &mut TestAppContext) {
    let (field, cx, events) = open(cx);
    set(&field, cx, "hello world");
    cx.simulate_keystrokes("ctrl-shift-left");

    cx.simulate_input("x");

    assert_eq!(text(&field, cx), "hello x");
    assert_eq!(selection(&field, cx), 7..7);
    assert_eq!(changes(&events), 1);
}

#[gpui::test]
fn a_field_without_the_keyboard_takes_no_keys(cx: &mut TestAppContext) {
    cx.update(text_field::init);
    let (field, cx) = cx.add_window_view(|_window, cx| TextField::new(cx));

    cx.simulate_input("abc");
    cx.simulate_keystrokes("ctrl-v enter");

    assert_eq!(text(&field, cx), "");
}

#[gpui::test]
fn the_cursor_keys_move_over_whole_characters(cx: &mut TestAppContext) {
    let (field, cx, events) = open(cx);
    set(&field, cx, MIXED);
    assert_eq!(cursor(&field, cx), 10);

    cx.simulate_keystrokes("left");
    assert_eq!(cursor(&field, cx), 6);
    cx.simulate_keystrokes("left left");
    assert_eq!(cursor(&field, cx), 1);
    cx.simulate_keystrokes("right");
    assert_eq!(cursor(&field, cx), 3);
    cx.simulate_keystrokes("home");
    assert_eq!(cursor(&field, cx), 0);
    cx.simulate_keystrokes("end");
    assert_eq!(cursor(&field, cx), 10);

    assert_eq!(selection(&field, cx), 10..10, "nothing got selected");
    assert_eq!(*events.borrow(), [], "moving is no edit");
}

#[gpui::test]
fn ctrl_with_a_cursor_key_steps_over_words(cx: &mut TestAppContext) {
    let (field, cx, _events) = open(cx);
    set(&field, cx, WORDS);

    cx.simulate_keystrokes("ctrl-left");
    assert_eq!(cursor(&field, cx), 14);
    cx.simulate_keystrokes("ctrl-left");
    assert_eq!(cursor(&field, cx), 7);
    cx.simulate_keystrokes("ctrl-right");
    assert_eq!(cursor(&field, cx), 13);
    cx.simulate_keystrokes("ctrl-right ctrl-right");
    assert_eq!(cursor(&field, cx), 28);
}

#[gpui::test]
fn shift_with_a_movement_key_selects(cx: &mut TestAppContext) {
    let (field, cx, _events) = open(cx);
    set(&field, cx, "hello world");

    cx.simulate_keystrokes("shift-left shift-left");
    assert_eq!(selected(&field, cx), "ld");
    assert_eq!(cursor(&field, cx), 9);

    cx.simulate_keystrokes("shift-right");
    assert_eq!(selected(&field, cx), "d");

    cx.simulate_keystrokes("shift-home");
    assert_eq!(selection(&field, cx), 0..11);
    assert_eq!(cursor(&field, cx), 0);

    // Without shift the selection is given up at its edge.
    cx.simulate_keystrokes("right");
    assert_eq!(selection(&field, cx), 11..11);

    cx.simulate_keystrokes("ctrl-shift-left");
    assert_eq!(selected(&field, cx), "world");

    cx.simulate_keystrokes("home shift-end");
    assert_eq!(selection(&field, cx), 0..11);
    assert_eq!(cursor(&field, cx), 11);

    cx.simulate_keystrokes("home ctrl-shift-right");
    assert_eq!(selected(&field, cx), "hello");
}

#[gpui::test]
fn ctrl_a_selects_everything(cx: &mut TestAppContext) {
    let (field, cx, _events) = open(cx);
    set(&field, cx, WORDS);
    cx.simulate_keystrokes("home");

    cx.simulate_keystrokes("ctrl-a");

    assert_eq!(selection(&field, cx), 0..28);
}

#[gpui::test]
fn the_owner_can_select_everything(cx: &mut TestAppContext) {
    let (field, cx, events) = open(cx);
    set(&field, cx, "hello");

    field.update(cx, |field, cx| field.select_all(cx));
    cx.simulate_input("x");

    assert_eq!(text(&field, cx), "x");
    assert_eq!(changes(&events), 1, "only the typing is an edit");
}

#[gpui::test]
fn backspace_and_delete_remove_one_character(cx: &mut TestAppContext) {
    let (field, cx, events) = open(cx);
    set(&field, cx, MIXED);

    cx.simulate_keystrokes("backspace");
    assert_eq!(text(&field, cx), "aä漢");

    cx.simulate_keystrokes("home delete");
    assert_eq!(text(&field, cx), "ä漢");

    assert_eq!(changes(&events), 2);
}

#[gpui::test]
fn backspace_works_while_shift_is_held(cx: &mut TestAppContext) {
    let (field, cx, _events) = open(cx);
    set(&field, cx, "ab");

    cx.simulate_keystrokes("shift-backspace");

    assert_eq!(text(&field, cx), "a");
}

#[gpui::test]
fn ctrl_backspace_and_ctrl_delete_remove_a_word(cx: &mut TestAppContext) {
    let (field, cx, events) = open(cx);
    set(&field, cx, WORDS);

    cx.simulate_keystrokes("ctrl-backspace");
    assert_eq!(text(&field, cx), "héllo wörld ");

    cx.simulate_keystrokes("home ctrl-delete");
    assert_eq!(text(&field, cx), " wörld ");

    assert_eq!(changes(&events), 2);
}

#[gpui::test]
fn ctrl_c_copies_the_selection(cx: &mut TestAppContext) {
    let (field, cx, events) = open(cx);
    set(&field, cx, "hello world");

    cx.simulate_keystrokes("ctrl-shift-left ctrl-c");

    assert_eq!(clipboard(cx).as_deref(), Some("world"));
    assert_eq!(text(&field, cx), "hello world");
    assert_eq!(selected(&field, cx), "world", "the selection stays");
    assert_eq!(*events.borrow(), [], "copying is no edit");
}

#[gpui::test]
fn without_a_selection_the_clipboard_is_left_alone(cx: &mut TestAppContext) {
    let (field, cx, events) = open(cx);
    set(&field, cx, "hello");
    copy_elsewhere(cx, "kept");

    cx.simulate_keystrokes("ctrl-c ctrl-x");

    assert_eq!(clipboard(cx).as_deref(), Some("kept"));
    assert_eq!(text(&field, cx), "hello");
    assert_eq!(*events.borrow(), []);
}

#[gpui::test]
fn ctrl_x_cuts_the_selection(cx: &mut TestAppContext) {
    let (field, cx, events) = open(cx);
    set(&field, cx, "hello world");

    cx.simulate_keystrokes("ctrl-shift-left ctrl-x");

    assert_eq!(clipboard(cx).as_deref(), Some("world"));
    assert_eq!(text(&field, cx), "hello ");
    assert_eq!(selection(&field, cx), 6..6);
    assert_eq!(changes(&events), 1);
}

#[gpui::test]
fn ctrl_v_pastes_the_clipboard_at_the_cursor(cx: &mut TestAppContext) {
    let (field, cx, events) = open(cx);
    set(&field, cx, "ac");
    copy_elsewhere(cx, "b");

    cx.simulate_keystrokes("left ctrl-v");

    assert_eq!(text(&field, cx), "abc");
    assert_eq!(cursor(&field, cx), 2);
    assert_eq!(changes(&events), 1);
}

#[gpui::test]
fn shift_insert_pastes_as_well(cx: &mut TestAppContext) {
    let (field, cx, _events) = open(cx);
    copy_elsewhere(cx, "pasted");

    cx.simulate_keystrokes("shift-insert");

    assert_eq!(text(&field, cx), "pasted");
}

#[gpui::test]
fn a_paste_replaces_the_selection(cx: &mut TestAppContext) {
    let (field, cx, events) = open(cx);
    set(&field, cx, "hello world");
    copy_elsewhere(cx, "there");

    cx.simulate_keystrokes("ctrl-shift-left ctrl-v");

    assert_eq!(text(&field, cx), "hello there");
    assert_eq!(changes(&events), 1, "one edit, not a deletion and a paste");
}

#[gpui::test]
fn pasted_lines_arrive_as_one_line(cx: &mut TestAppContext) {
    let (field, cx, _events) = open(cx);
    copy_elsewhere(cx, "ls\n\t-la\r\n\u{7}");

    cx.simulate_keystrokes("ctrl-v");

    assert_eq!(text(&field, cx), "ls  -la ");
}

#[gpui::test]
fn a_paste_is_cut_at_the_limit(cx: &mut TestAppContext) {
    let (field, cx, events) = open(cx);
    copy_elsewhere(cx, &"ä".repeat(MAX_BYTES));

    cx.simulate_keystrokes("ctrl-v");
    assert_eq!(text(&field, cx).len(), MAX_BYTES);
    assert_eq!(changes(&events), 1);

    // The field is full: more is refused without a word.
    cx.simulate_keystrokes("ctrl-v");
    cx.simulate_input("x");
    assert_eq!(text(&field, cx).len(), MAX_BYTES);
    assert_eq!(changes(&events), 1);
}

#[gpui::test]
fn an_empty_clipboard_pastes_nothing(cx: &mut TestAppContext) {
    let (field, cx, events) = open(cx);
    set(&field, cx, "hello");

    cx.simulate_keystrokes("ctrl-v shift-insert");

    assert_eq!(text(&field, cx), "hello");
    assert_eq!(*events.borrow(), []);
}

#[gpui::test]
fn every_edit_is_reported_exactly_once(cx: &mut TestAppContext) {
    let (field, cx, events) = open(cx);

    cx.simulate_input("ab");
    assert_eq!(changes(&events), 2);

    cx.simulate_keystrokes("backspace");
    assert_eq!(changes(&events), 3);

    copy_elsewhere(cx, "several characters");
    cx.simulate_keystrokes("ctrl-v");
    assert_eq!(changes(&events), 4);

    cx.simulate_keystrokes("ctrl-backspace");
    assert_eq!(changes(&events), 5);

    cx.simulate_keystrokes("ctrl-a ctrl-x");
    assert_eq!(changes(&events), 6);

    assert_eq!(text(&field, cx), "");
    assert_eq!(*events.borrow(), [TextFieldEvent::Changed; 6]);
}

#[gpui::test]
fn keys_that_change_nothing_are_not_reported(cx: &mut TestAppContext) {
    let (field, cx, events) = open(cx);
    set(&field, cx, "ab");

    // At the end there is nothing behind the cursor, at the start nothing
    // before it; moving, selecting and copying are no edits.
    cx.simulate_keystrokes("delete ctrl-delete left right shift-left ctrl-c");
    cx.simulate_keystrokes("home backspace ctrl-backspace ctrl-a");

    assert_eq!(text(&field, cx), "ab");
    assert_eq!(*events.borrow(), []);
}

#[gpui::test]
fn enter_submits_and_stays_out_of_the_text(cx: &mut TestAppContext) {
    let (field, cx, events) = open(cx);
    set(&field, cx, "ab");

    cx.simulate_keystrokes("enter");

    assert_eq!(*events.borrow(), [TextFieldEvent::Submitted]);
    assert_eq!(text(&field, cx), "ab");
}

#[gpui::test]
fn escape_cancels(cx: &mut TestAppContext) {
    let (field, cx, events) = open(cx);
    set(&field, cx, "ab");

    cx.simulate_keystrokes("escape");

    assert_eq!(*events.borrow(), [TextFieldEvent::Cancelled]);
    assert_eq!(text(&field, cx), "ab");
}

#[gpui::test]
fn text_set_by_the_owner_is_not_reported(cx: &mut TestAppContext) {
    let (field, cx, events) = open(cx);

    set(&field, cx, "first");
    set(&field, cx, "one\ntwo");

    assert_eq!(text(&field, cx), "one two", "one line, like typed text");
    assert_eq!(cursor(&field, cx), 7, "the cursor is at the end");
    assert_eq!(*events.borrow(), []);
}
