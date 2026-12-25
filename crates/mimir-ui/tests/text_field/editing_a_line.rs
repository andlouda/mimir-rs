//! The line behind the field, without a window.

use super::*;

// The rules of a line, without a window.

// A line may hold a secret. What it gives up, it wipes: nothing of a text
// that was there stays in memory behind the text that is there now.

#[test]
fn what_a_line_gives_up_is_wiped_behind_its_text() {
    let mut line = Line::new();
    assert!(line.nothing_behind_its_text());
    // No secret in this test is anyone's.
    line.insert("not-a-real-password");
    assert!(line.nothing_behind_its_text());

    // Shorter by one character, by a word, by a selection, by its start.
    assert!(line.delete_back());
    assert!(line.nothing_behind_its_text());
    assert!(line.delete_word_back());
    assert!(line.nothing_behind_its_text());
    line.select(2..5);
    assert!(line.insert("x"));
    assert!(line.nothing_behind_its_text());
    line.move_end(false);
    assert!(line.delete_to_start());
    assert_eq!(line.text(), "");
    assert!(line.nothing_behind_its_text());

    // Another text in the place of the whole one, a shorter one and none.
    line.set_text("not-a-real-password");
    line.set_text("short");
    assert_eq!(line.text(), "short");
    assert!(line.nothing_behind_its_text());
    line.set_text("");
    assert!(line.nothing_behind_its_text());

    // Characters of more than one byte leave nothing behind either.
    line.set_text("pässwörd-€-🔑");
    assert!(line.delete_back());
    assert!(line.delete_back());
    assert_eq!(line.text(), "pässwörd-€");
    assert!(line.nothing_behind_its_text());
}

#[test]
fn the_text_of_a_line_stays_in_one_place_so_that_one_wipe_is_enough() {
    let mut line = Line::new();
    let place = line.text().as_ptr();
    // Growing to the limit and beyond it, shrinking, and another text:
    // the bytes never move, so no copy of them is left somewhere else.
    for _ in 0..(MAX_BYTES / 16 + 2) {
        line.insert("0123456789abcdef");
        assert_eq!(line.text().as_ptr(), place);
    }
    assert_eq!(line.text().len(), MAX_BYTES);
    line.move_home(false);
    line.delete_word_forward();
    assert_eq!(line.text().as_ptr(), place);
    line.set_text("another text");
    assert_eq!(line.text().as_ptr(), place);
    line.set_text("");
    assert_eq!(line.text().as_ptr(), place);
}

#[test]
fn a_copy_of_a_line_is_a_line_of_its_own() {
    let mut line = Line::new();
    line.insert("first");
    let mut copy = line.clone();
    assert_eq!(copy, line);
    assert_ne!(copy.text().as_ptr(), line.text().as_ptr());
    copy.set_text("");
    assert_eq!(line.text(), "first");
    assert!(copy.nothing_behind_its_text());
}

#[test]
fn text_goes_in_at_the_cursor() {
    let mut line = line("ac");
    line.move_left(false);

    assert!(line.insert("b"));

    assert_eq!(line.text(), "abc");
    assert_eq!(line.cursor(), 2);
    assert_eq!(line.selection(), 2..2);
}

#[test]
fn typing_over_a_selection_replaces_it() {
    let mut line = line("hello world");
    line.move_word_left(true);
    assert_eq!(line.selected_text(), "world");

    assert!(line.insert("there"));

    assert_eq!(line.text(), "hello there");
    assert_eq!(line.selection(), 11..11);
}

#[test]
fn pasted_line_breaks_become_spaces() {
    assert_eq!(
        single_line("one\ntwo\r\nthree\rfour\u{2028}five"),
        "one two three four five"
    );

    let mut line = Line::new();
    line.insert("ls\n-la\r\n");
    assert_eq!(line.text(), "ls -la ");
}

#[test]
fn a_tab_becomes_a_space() {
    assert_eq!(single_line("a\tb"), "a b");

    let mut line = Line::new();
    line.insert("user\thost");
    assert_eq!(line.text(), "user host");
}

#[test]
fn other_control_characters_are_dropped() {
    // Bell, escape, delete, null and a control character of the C1 range.
    assert_eq!(
        single_line("a\u{7}b\u{1b}[31mc\u{7f}d\u{0}e\u{9b}"),
        "ab[31mcde"
    );
}

#[test]
fn text_of_control_characters_only_changes_nothing() {
    let mut line = line("hello world");
    line.move_word_left(true);

    assert!(!line.insert("\u{7}\u{1b}"));

    assert_eq!(line.text(), "hello world");
    assert_eq!(line.selected_text(), "world", "the selection stays");
}

#[test]
fn text_beyond_the_limit_is_refused() {
    let mut line = Line::new();
    assert!(line.insert(&"a".repeat(MAX_BYTES + 100)));
    assert_eq!(line.text().len(), MAX_BYTES, "cut at the limit");

    assert!(!line.insert("b"));

    assert_eq!(line.text().len(), MAX_BYTES);
    assert!(!line.text().contains('b'));
    assert_eq!(line.cursor(), MAX_BYTES);
}

#[test]
fn the_limit_never_splits_a_character() {
    // One byte of room is left, and "ä" takes two.
    let mut line = line(&"a".repeat(MAX_BYTES - 1));
    assert!(!line.insert("ä"));
    assert_eq!(line.text().len(), MAX_BYTES - 1);

    // What fits before the cut still goes in.
    assert!(line.insert("bä"));
    assert_eq!(line.text().len(), MAX_BYTES);
    assert!(line.text().ends_with('b'));
}

#[test]
fn a_selection_makes_room_below_the_limit() {
    let mut line = line(&"a".repeat(MAX_BYTES));
    line.move_left(true);

    assert!(line.insert("b"));

    assert_eq!(line.text().len(), MAX_BYTES);
    assert!(line.text().ends_with("ab"));
}

#[test]
fn text_set_by_the_owner_follows_the_same_rules() {
    let mut line = Line::new();
    line.set_text("one\ntwo\u{7}");
    assert_eq!(line.text(), "one two");
    assert_eq!(line.cursor(), 7, "the cursor is at the end");

    // "漢" takes three bytes, and the limit is no multiple of three.
    line.set_text(&"漢".repeat(MAX_BYTES));
    assert_eq!(line.text().len(), MAX_BYTES - MAX_BYTES % 3);
    assert!(line.text().chars().all(|character| character == '漢'));
    assert_eq!(line.cursor(), line.text().len());
}

#[test]
fn left_and_right_step_over_whole_characters() {
    let mut line = line(MIXED);

    let mut stops = vec![line.cursor()];
    for _ in 0..5 {
        line.move_left(false);
        stops.push(line.cursor());
    }
    assert_eq!(stops, [10, 6, 3, 1, 0, 0]);

    let mut stops = Vec::new();
    for _ in 0..5 {
        line.move_right(false);
        stops.push(line.cursor());
    }
    assert_eq!(stops, [1, 3, 6, 10, 10]);
}

#[test]
fn word_steps_stop_at_the_edges_of_words() {
    let mut line = line(WORDS);

    // To the left: over the emoji and the blank to the start of each word.
    let mut stops = Vec::new();
    for _ in 0..4 {
        line.move_word_left(false);
        stops.push(line.cursor());
    }
    assert_eq!(stops, [14, 7, 0, 0]);

    // To the right: to the end of each word, at last over the emoji.
    let mut stops = Vec::new();
    for _ in 0..5 {
        line.move_word_right(false);
        stops.push(line.cursor());
    }
    assert_eq!(stops, [6, 13, 23, 28, 28]);
}

#[test]
fn home_and_end_go_to_the_ends() {
    let mut line = line(WORDS);

    line.move_home(false);
    assert_eq!(line.selection(), 0..0);

    line.move_end(false);
    assert_eq!(line.selection(), 28..28);
}

#[test]
fn moving_with_shift_selects_from_where_the_cursor_was() {
    let mut line = line(MIXED);

    line.move_left(true);
    line.move_left(true);
    assert_eq!(line.selected_text(), "漢🙂");
    assert_eq!((line.anchor(), line.cursor()), (10, 3));

    // Back towards the start of the selection makes it smaller.
    line.move_right(true);
    assert_eq!(line.selected_text(), "🙂");

    line.move_home(true);
    assert_eq!(line.selection(), 0..10);

    line.move_end(true);
    assert_eq!(line.selection(), 10..10);
}

#[test]
fn whole_words_are_selected_with_shift() {
    let mut line = line(WORDS);

    line.move_word_left(true);
    assert_eq!(line.selected_text(), "日本語 🙂");

    line.move_home(false);
    line.move_word_right(true);
    assert_eq!(line.selected_text(), "héllo");
}

#[test]
fn left_and_right_without_shift_leave_a_selection_at_its_edge() {
    let mut line = line("hello world");

    line.select(2..7);
    line.move_left(false);
    assert_eq!(line.selection(), 2..2);

    line.select(2..7);
    line.move_right(false);
    assert_eq!(line.selection(), 7..7);
}

#[test]
fn the_whole_text_is_selected_at_once() {
    let mut line = line(WORDS);
    line.move_home(false);

    line.select_all();

    assert_eq!(line.selection(), 0..28);
    assert_eq!(line.cursor(), 28);
    assert_eq!(line.selected_text(), WORDS);
}

#[test]
fn a_word_is_selected_around_a_character() {
    let mut line = line(WORDS);

    // The second byte of "ö".
    line.select_word_at(9);
    assert_eq!(line.selected_text(), "wörld");

    line.select_word_at(17);
    assert_eq!(line.selected_text(), "日本語");

    // A blank is no part of a word: the run of blanks is taken.
    line.select_word_at(6);
    assert_eq!(line.selection(), 6..7);

    // Behind the text it is the last character that counts.
    line.select_word_at(28);
    assert_eq!(line.selected_text(), "🙂");
}

#[test]
fn backspace_and_delete_take_one_whole_character() {
    let mut line = line(MIXED);

    assert!(line.delete_back());
    assert_eq!(line.text(), "aä漢");
    assert!(line.delete_back());
    assert_eq!(line.text(), "aä");

    line.move_home(false);
    assert!(line.delete_forward());
    assert_eq!(line.text(), "ä");
    assert!(line.delete_forward());
    assert_eq!(line.text(), "");
}

#[test]
fn deleting_at_the_ends_changes_nothing() {
    let mut line = line("ab");
    assert!(!line.delete_forward());
    assert!(!line.delete_word_forward());

    line.move_home(false);
    assert!(!line.delete_back());
    assert!(!line.delete_word_back());

    assert_eq!(line.text(), "ab");
}

#[test]
fn deleting_with_a_selection_takes_the_selection_only() {
    let deletions: [fn(&mut Line) -> bool; 5] = [
        Line::delete_back,
        Line::delete_forward,
        Line::delete_word_back,
        Line::delete_word_forward,
        Line::delete_selection,
    ];
    for delete in deletions {
        let mut line = line("hello world");
        line.select(2..7);

        assert!(delete(&mut line));

        assert_eq!(line.text(), "heorld");
        assert_eq!(line.selection(), 2..2);
    }
}

#[test]
fn word_deletion_takes_a_word_with_its_multi_byte_characters() {
    let mut line = line(WORDS);

    assert!(line.delete_word_back());
    assert_eq!(line.text(), "héllo wörld ");
    assert!(line.delete_word_back());
    assert_eq!(line.text(), "héllo ");

    line.move_home(false);
    assert!(line.delete_word_forward());
    assert_eq!(line.text(), " ");
}

#[test]
fn the_same_text_over_a_selection_is_no_change() {
    let mut line = line("hello");
    line.select_all();

    assert!(!line.insert("hello"));

    assert_eq!(line.text(), "hello");
    assert_eq!(line.selection(), 5..5, "but the selection is given up");
}

#[test]
fn offsets_convert_between_bytes_and_utf16() {
    let line = line(OUTSIDE_THE_BMP);

    assert_eq!(line.len_utf16(), 4);
    assert_eq!(
        [0, 1, 5, 8].map(|offset| line.utf16_offset(offset)),
        [0, 1, 3, 4]
    );
    assert_eq!(
        [0, 1, 3, 4].map(|offset| line.byte_offset(offset)),
        [0, 1, 5, 8]
    );
    // Between the two halves of the emoji: behind it.
    assert_eq!(line.byte_offset(2), 5);
    // Beyond the text: its end.
    assert_eq!(line.byte_offset(99), 8);
}

#[test]
fn an_input_method_selects_in_utf16() {
    let mut line = line(OUTSIDE_THE_BMP);

    line.select_utf16(1..3);
    assert_eq!(line.selection(), 1..5);
    assert_eq!(line.selection_utf16(), 1..3);

    line.select_utf16(3..99);
    assert_eq!(line.selection(), 5..8);
    assert_eq!(line.selection_utf16(), 3..4);
}

#[test]
fn text_is_handed_out_by_ranges_of_utf16() {
    let line = line(OUTSIDE_THE_BMP);

    assert_eq!(line.text_in_utf16(1..3), ("🙂", 1..3));
    // A range that ends inside the emoji takes it whole and says so.
    assert_eq!(line.text_in_utf16(0..2), ("e🙂", 0..3));
    assert_eq!(line.text_in_utf16(3..99), ("漢", 3..4));
}

#[test]
fn marked_text_is_replaced_until_the_input_method_commits() {
    let mut line = line("A🙂Z");

    // The emoji is replaced by marked text; the last two units of that
    // text are selected.
    assert!(line.mark_utf16(Some(1..3), "é🙂", Some(1..3)));
    assert_eq!(line.text(), "Aé🙂Z");
    assert_eq!(line.marked(), Some(1..7));
    assert_eq!(line.marked_utf16(), Some(1..4));
    assert_eq!(line.selection(), 3..7);

    // Without a range, the marked text is what gets replaced.
    assert!(line.mark_utf16(None, "漢", Some(1..1)));
    assert_eq!(line.text(), "A漢Z");
    assert_eq!(line.marked(), Some(1..4));
    assert_eq!(line.selection(), 4..4);

    assert!(line.replace_utf16(None, "漢字"));
    assert_eq!(line.text(), "A漢字Z");
    assert_eq!(line.marked(), None);
    assert_eq!(line.selection(), 7..7);
}

#[test]
fn empty_marked_text_ends_the_marking() {
    let mut line = line("AZ");
    line.move_left(false);
    line.mark_utf16(None, "に", None);
    assert_eq!(line.text(), "AにZ");
    assert_eq!(line.marked(), Some(1..4));

    assert!(line.mark_utf16(None, "", Some(0..0)));

    assert_eq!(line.text(), "AZ");
    assert_eq!(line.marked(), None);
    assert_eq!(line.selection(), 1..1);
}

#[test]
fn an_edit_from_the_keyboard_ends_the_marking() {
    let mut line = Line::new();
    line.mark_utf16(None, "に", None);

    line.insert("x");

    assert_eq!(line.text(), "にx");
    assert_eq!(line.marked(), None);
}

#[test]
fn a_line_does_not_print_its_text() {
    let line = line("a secret");

    let printed = format!("{line:?}");

    assert!(!printed.contains("secret"), "{printed}");
}

#[test]
fn text_that_fits_is_not_moved() {
    assert_eq!(scroll_to_show(0., 40., 80., 100.), 0.);
    assert_eq!(scroll_to_show(30., 40., 80., 100.), 0.);
}

#[test]
fn the_view_follows_the_cursor() {
    // The cursor at the end of text three times as wide as the room.
    assert_eq!(scroll_to_show(0., 300., 300., 100.), 200.);
    // A step to the left inside the view moves nothing.
    assert_eq!(scroll_to_show(200., 250., 300., 100.), 200.);
    // Beyond the left edge the view goes along.
    assert_eq!(scroll_to_show(200., 150., 300., 100.), 150.);
    assert_eq!(scroll_to_show(150., 0., 300., 100.), 0.);
}

#[test]
fn no_room_stays_empty_behind_text_that_got_shorter() {
    assert_eq!(scroll_to_show(200., 250., 250., 100.), 150.);
}
