//! What the field draws.

use super::*;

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
