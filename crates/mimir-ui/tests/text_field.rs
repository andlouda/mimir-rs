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

#[path = "text_field/drawing.rs"]
mod drawing;
#[path = "text_field/editing_a_line.rs"]
mod editing_a_line;
#[path = "text_field/input_method.rs"]
mod input_method;
#[path = "text_field/keys.rs"]
mod keys;
#[path = "text_field/masked.rs"]
mod masked;
#[path = "text_field/pointer.rs"]
mod pointer;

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
