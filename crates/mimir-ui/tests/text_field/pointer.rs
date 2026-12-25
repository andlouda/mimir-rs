//! The field under the pointer, and the primary selection.

use super::*;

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
