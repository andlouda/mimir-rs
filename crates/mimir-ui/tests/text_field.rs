//! The text field of one line. First the editing rules on the plain `Line`,
//! which need no window; then the field itself in a test window, with
//! simulated keys, pointer and input method.

use std::cell::RefCell;
use std::ops::Range;
use std::rc::Rc;

use gpui::{
    point, px, rgb, size, Bounds, ClipboardItem, Context, Entity, EntityInputHandler, Hsla,
    Modifiers, MouseButton, MouseDownEvent, MouseUpEvent, Pixels, Point, TestAppContext,
    VisualContext, VisualTestContext, Window,
};
use mimir_ui::text_field::{
    self, scroll_to_show, single_line, Line, TextField, TextFieldEvent, MAX_BYTES,
};
use mimir_ui::theme::{LINE, PAD, SELECTION, TEXT};

/// Characters of one, two, three and four bytes: "a" at 0, "ä" at 1, "漢"
/// at 3, "🙂" at 6; ten bytes in all.
const MIXED: &str = "aä漢🙂";

/// Words with umlauts and of CJK, and an emoji, which is no word: "héllo"
/// at 0, "wörld" at 7, "日本語" at 14, "🙂" at 24; 28 bytes in all.
const WORDS: &str = "héllo wörld 日本語 🙂";

/// "e" is one byte and one unit of UTF-16, "🙂" four bytes and two units
/// (it lies outside the BMP), "漢" three bytes and one unit.
const OUTSIDE_THE_BMP: &str = "e🙂漢";

/// A line with this text, the cursor at its end.
fn line(text: &str) -> Line {
    let mut line = Line::new();
    line.set_text(text);
    line
}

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

// The field in a window.

type Events = Rc<RefCell<Vec<TextFieldEvent>>>;

/// A field as the root of a test window, with the keyboard.
fn open(cx: &mut TestAppContext) -> (Entity<TextField>, &mut VisualTestContext, Events) {
    cx.update(text_field::init);
    let (field, cx) = cx.add_window_view(|_window, cx| TextField::new(cx));
    let events = Events::default();
    cx.update(|_, cx| {
        let events = events.clone();
        cx.subscribe(&field, move |_, event: &TextFieldEvent, _| {
            events.borrow_mut().push(*event)
        })
        .detach();
    });
    cx.focus(&field);
    (field, cx, events)
}

/// The owner gives the field a text.
fn set(field: &Entity<TextField>, cx: &mut VisualTestContext, text: &str) {
    field.update(cx, |field, cx| field.set_text(text, cx));
}

fn text(field: &Entity<TextField>, cx: &mut VisualTestContext) -> String {
    field.read_with(cx, |field, _| field.text().to_owned())
}

fn cursor(field: &Entity<TextField>, cx: &mut VisualTestContext) -> usize {
    field.read_with(cx, |field, _| field.cursor())
}

fn selection(field: &Entity<TextField>, cx: &mut VisualTestContext) -> Range<usize> {
    field.read_with(cx, |field, _| field.selection())
}

fn selected(field: &Entity<TextField>, cx: &mut VisualTestContext) -> String {
    field.read_with(cx, |field, _| field.text()[field.selection()].to_owned())
}

fn changes(events: &Events) -> usize {
    events
        .borrow()
        .iter()
        .filter(|event| **event == TextFieldEvent::Changed)
        .count()
}

fn clipboard(cx: &mut VisualTestContext) -> Option<String> {
    cx.read_from_clipboard().and_then(|item| item.text())
}

fn copy_elsewhere(cx: &mut VisualTestContext, text: &str) {
    cx.write_to_clipboard(ClipboardItem::new_string(text.into()));
}

fn primary(cx: &mut VisualTestContext) -> Option<String> {
    cx.update(|_, cx| cx.read_from_primary())
        .and_then(|item| item.text())
}

fn select_elsewhere(cx: &mut VisualTestContext, text: &str) {
    cx.update(|_, cx| cx.write_to_primary(ClipboardItem::new_string(text.into())));
}

/// A point in the window just right of where the character at a byte
/// offset begins: the boundary before that character is the closest one.
fn at(field: &Entity<TextField>, cx: &mut VisualTestContext, offset: usize) -> Point<Pixels> {
    let position = field
        .read_with(cx, |field, _| field.position_of(offset))
        .expect("the field was painted");
    point(position.x + px(1.), position.y)
}

fn drag(cx: &mut VisualTestContext, from: Point<Pixels>, to: Point<Pixels>) {
    cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(to, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
}

/// The second press of a double click and its release.
fn double_click(cx: &mut VisualTestContext, position: Point<Pixels>) {
    cx.simulate_event(MouseDownEvent {
        button: MouseButton::Left,
        position,
        modifiers: Modifiers::none(),
        click_count: 2,
        first_mouse: false,
    });
    cx.simulate_event(MouseUpEvent {
        button: MouseButton::Left,
        position,
        modifiers: Modifiers::none(),
        click_count: 2,
    });
}

/// Does to the field what an input method does, with the window at hand.
fn with_window<R>(
    field: &Entity<TextField>,
    cx: &mut VisualTestContext,
    act: impl FnOnce(&mut TextField, &mut Window, &mut Context<TextField>) -> R,
) -> R {
    cx.update(|window, cx| field.update(cx, |field, cx| act(field, window, cx)))
}

/// The painted quads of one colour of the theme, in logical pixels.
fn quads_of(cx: &mut VisualTestContext, color: u32) -> Vec<Bounds<Pixels>> {
    let color: Hsla = rgb(color).into();
    cx.update(|window, _| {
        let scale = window.scale_factor();
        window
            .painted_quads()
            .iter()
            .filter(|quad| quad.background.as_solid() == Some(color))
            .map(|quad| quad.bounds.map(|value| Pixels::from(value.0 / scale)))
            .collect()
    })
}

/// How many underlines are painted in the window.
fn underlines(cx: &mut VisualTestContext) -> usize {
    cx.update(|window, _| window.painted_underlines().len())
}

/// The cursor bars in the window: the border has the same colour while the
/// field has the keyboard, but its quads are as wide as the field.
fn cursor_bars(cx: &mut VisualTestContext) -> Vec<Bounds<Pixels>> {
    quads_of(cx, TEXT)
        .into_iter()
        .filter(|quad| quad.size.width < px(2.))
        .collect()
}

/// How many parts of a border of this colour are painted. A border arrives
/// as four quads of the size of the field, each cut down to one edge.
fn border_parts(cx: &mut VisualTestContext, color: u32) -> usize {
    quads_of(cx, color)
        .into_iter()
        .filter(|quad| quad.size.width > px(100.))
        .count()
}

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

#[gpui::test]
fn a_click_places_the_cursor(cx: &mut TestAppContext) {
    let (field, cx, events) = open(cx);
    set(&field, cx, "hello world");

    let position = at(&field, cx, 3);
    cx.simulate_click(position, Modifiers::none());

    assert_eq!(selection(&field, cx), 3..3);
    assert_eq!(*events.borrow(), [], "a click is no edit");
}

#[gpui::test]
fn a_click_between_multi_byte_characters_lands_on_a_boundary(cx: &mut TestAppContext) {
    let (field, cx, _events) = open(cx);
    set(&field, cx, MIXED);

    let position = at(&field, cx, 6);
    cx.simulate_click(position, Modifiers::none());
    assert_eq!(cursor(&field, cx), 6);

    cx.simulate_input("x");
    assert_eq!(text(&field, cx), "aä漢x🙂");
}

#[gpui::test]
fn a_click_behind_the_text_places_the_cursor_at_its_end(cx: &mut TestAppContext) {
    let (field, cx, _events) = open(cx);
    set(&field, cx, "hello world");
    cx.simulate_keystrokes("home");

    let end = at(&field, cx, 11);
    cx.simulate_click(point(end.x + px(300.), end.y), Modifiers::none());

    assert_eq!(selection(&field, cx), 11..11);
}

#[gpui::test]
fn a_click_gives_the_field_the_keyboard(cx: &mut TestAppContext) {
    cx.update(text_field::init);
    let (field, cx) = cx.add_window_view(|_window, cx| TextField::new(cx));
    set(&field, cx, "hello");

    let position = at(&field, cx, 2);
    cx.simulate_click(position, Modifiers::none());
    cx.simulate_input("x");

    assert_eq!(text(&field, cx), "hexllo");
}

#[gpui::test]
fn a_click_with_shift_extends_the_selection(cx: &mut TestAppContext) {
    let (field, cx, _events) = open(cx);
    set(&field, cx, "hello world");
    cx.simulate_keystrokes("home");

    let position = at(&field, cx, 5);
    cx.simulate_click(position, Modifiers::shift());

    assert_eq!(selected(&field, cx), "hello");
}

#[gpui::test]
fn a_drag_selects_and_fills_the_primary_selection(cx: &mut TestAppContext) {
    let (field, cx, events) = open(cx);
    set(&field, cx, "hello world");

    let (from, to) = (at(&field, cx, 0), at(&field, cx, 5));
    drag(cx, from, to);

    assert_eq!(selection(&field, cx), 0..5);
    assert_eq!(cursor(&field, cx), 5);
    assert_eq!(primary(cx).as_deref(), Some("hello"));
    assert_eq!(clipboard(cx), None, "selecting does not copy");
    assert_eq!(*events.borrow(), [], "selecting is no edit");
}

#[gpui::test]
fn a_drag_to_the_left_selects_backwards(cx: &mut TestAppContext) {
    let (field, cx, _events) = open(cx);
    set(&field, cx, "hello world");

    let (from, to) = (at(&field, cx, 11), at(&field, cx, 6));
    drag(cx, from, to);

    assert_eq!(selected(&field, cx), "world");
    assert_eq!(cursor(&field, cx), 6);
    assert_eq!(primary(cx).as_deref(), Some("world"));
}

#[gpui::test]
fn a_drag_goes_on_outside_the_field(cx: &mut TestAppContext) {
    let (field, cx, _events) = open(cx);
    set(&field, cx, "hello world");

    let from = at(&field, cx, 6);
    let far_below = point(at(&field, cx, 11).x + px(200.), from.y + px(300.));
    drag(cx, from, far_below);

    assert_eq!(selected(&field, cx), "world");
}

#[gpui::test]
fn moving_the_pointer_after_the_release_selects_nothing(cx: &mut TestAppContext) {
    let (field, cx, _events) = open(cx);
    set(&field, cx, "hello world");
    let (first, second) = (at(&field, cx, 2), at(&field, cx, 8));

    cx.simulate_click(first, Modifiers::none());
    cx.simulate_mouse_move(second, None::<MouseButton>, Modifiers::none());

    assert_eq!(selection(&field, cx), 2..2);
}

#[gpui::test]
fn a_double_click_selects_the_word(cx: &mut TestAppContext) {
    let (field, cx, _events) = open(cx);
    set(&field, cx, "hello world");

    let position = at(&field, cx, 7);
    double_click(cx, position);

    assert_eq!(selected(&field, cx), "world");
    assert_eq!(primary(cx).as_deref(), Some("world"));
}

#[gpui::test]
fn a_double_click_selects_a_word_of_multi_byte_characters(cx: &mut TestAppContext) {
    let (field, cx, _events) = open(cx);
    set(&field, cx, WORDS);

    let position = at(&field, cx, 17);
    double_click(cx, position);

    assert_eq!(selected(&field, cx), "日本語");
}

#[gpui::test]
fn a_middle_click_pastes_the_primary_selection(cx: &mut TestAppContext) {
    let (field, cx, events) = open(cx);
    set(&field, cx, "hello world");
    select_elsewhere(cx, "big\n");
    copy_elsewhere(cx, "copied");

    let position = at(&field, cx, 6);
    cx.simulate_mouse_down(position, MouseButton::Middle, Modifiers::none());
    cx.simulate_mouse_up(position, MouseButton::Middle, Modifiers::none());

    assert_eq!(text(&field, cx), "hello big world", "where the pointer is");
    assert_eq!(cursor(&field, cx), 10);
    assert_eq!(changes(&events), 1);
}

#[gpui::test]
fn a_middle_click_with_nothing_selected_pastes_nothing(cx: &mut TestAppContext) {
    let (field, cx, events) = open(cx);
    set(&field, cx, "hello world");
    copy_elsewhere(cx, "copied");

    let position = at(&field, cx, 6);
    cx.simulate_mouse_down(position, MouseButton::Middle, Modifiers::none());
    cx.simulate_mouse_up(position, MouseButton::Middle, Modifiers::none());

    assert_eq!(text(&field, cx), "hello world");
    assert_eq!(*events.borrow(), []);
}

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

#[gpui::test]
fn the_border_is_bright_only_with_the_keyboard(cx: &mut TestAppContext) {
    cx.update(text_field::init);
    let (field, cx) = cx.add_window_view(|_window, cx| TextField::new(cx));
    assert_eq!(border_parts(cx, LINE), 4);
    assert_eq!(border_parts(cx, TEXT), 0);

    cx.focus(&field);

    assert_eq!(border_parts(cx, TEXT), 4);
    assert_eq!(border_parts(cx, LINE), 0);
}

#[gpui::test]
fn the_cursor_shows_only_with_the_keyboard(cx: &mut TestAppContext) {
    cx.update(text_field::init);
    let (field, cx) = cx.add_window_view(|_window, cx| TextField::new(cx));
    set(&field, cx, "hello");
    assert_eq!(cursor_bars(cx).len(), 0);

    cx.focus(&field);

    let bars = cursor_bars(cx);
    assert_eq!(bars.len(), 1);
    let end = field
        .read_with(cx, |field, _| field.position_of(5))
        .expect("the field was painted");
    assert!(
        (bars[0].left() - end.x).abs() < px(1.),
        "the bar at {:?}, the end of the text at {end:?}",
        bars[0]
    );
}

#[gpui::test]
fn the_cursor_shows_in_an_empty_field(cx: &mut TestAppContext) {
    let (field, cx, _events) = open(cx);
    field.update(cx, |field, cx| field.set_placeholder("host or address", cx));

    let bars = cursor_bars(cx);

    assert_eq!(bars.len(), 1);
    let start = field
        .read_with(cx, |field, _| field.position_of(0))
        .expect("the field was painted");
    assert!((bars[0].left() - start.x).abs() < px(1.), "{:?}", bars[0]);
}

#[gpui::test]
fn the_selection_is_highlighted(cx: &mut TestAppContext) {
    let (field, cx, _events) = open(cx);
    set(&field, cx, "hello world");
    assert_eq!(quads_of(cx, SELECTION).len(), 0);

    cx.simulate_keystrokes("ctrl-shift-left");

    let highlighted = quads_of(cx, SELECTION);
    assert_eq!(highlighted.len(), 1);
    let (from, to) = field.read_with(cx, |field, _| {
        (
            field.position_of(6).expect("the field was painted"),
            field.position_of(11).expect("the field was painted"),
        )
    });
    assert!(
        (highlighted[0].left() - from.x).abs() < px(1.)
            && (highlighted[0].right() - to.x).abs() < px(1.),
        "highlighted {:?}, the word from {from:?} to {to:?}",
        highlighted[0]
    );
}

#[gpui::test]
fn long_text_scrolls_so_that_the_cursor_stays_in_view(cx: &mut TestAppContext) {
    let (field, cx, _events) = open(cx);
    cx.simulate_resize(size(px(240.), px(120.)));
    let long = "0123456789".repeat(12);

    set(&field, cx, &long);

    let area = cx
        .debug_bounds("text-field")
        .expect("the field is in the window");
    assert!(area.size.width <= px(240.), "the field is narrow: {area:?}");
    // A cursor outside of the field would not be painted at all.
    let bars = cursor_bars(cx);
    assert_eq!(bars.len(), 1, "the cursor at the end of the text shows");
    assert!(
        bars[0].right() <= area.right() && bars[0].left() > area.right() - px(2. * PAD),
        "the cursor at {:?} in the field at {area:?}",
        bars[0]
    );

    // Back at the start, the start of the text is in view again.
    cx.simulate_keystrokes("home");
    let bars = cursor_bars(cx);
    assert_eq!(bars.len(), 1, "the cursor at the start of the text shows");
    assert!(
        bars[0].left() >= area.left() && bars[0].left() < area.left() + px(2. * PAD),
        "the cursor at {:?} in the field at {area:?}",
        bars[0]
    );

    // Typing at the end brings the end back.
    cx.simulate_keystrokes("end");
    cx.simulate_input("x");
    let bars = cursor_bars(cx);
    assert_eq!(bars.len(), 1);
    assert!(
        bars[0].left() > area.right() - px(2. * PAD),
        "{:?}",
        bars[0]
    );
}

#[gpui::test]
fn a_click_in_scrolled_text_finds_the_character_under_the_pointer(cx: &mut TestAppContext) {
    let (field, cx, _events) = open(cx);
    cx.simulate_resize(size(px(240.), px(120.)));
    set(&field, cx, &"0123456789".repeat(12));

    // The end of the text is in view; five characters before it.
    let position = at(&field, cx, 115);
    cx.simulate_click(position, Modifiers::none());

    assert_eq!(cursor(&field, cx), 115);
}
