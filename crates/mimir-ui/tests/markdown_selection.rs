//! Probe 3 (docs/PROBE-RESULTS.md): selecting and copying formatted Markdown
//! with the mouse, driven by simulated input without a window.
//!
//! The test platform has stub font metrics, so positions always come from
//! the layout the view reports, never from fixed pixel values.

use gpui::{
    point, px, rgb, ClipboardItem, Entity, Hsla, Modifiers, MouseButton, Pixels, Point,
    TestAppContext, VisualTestContext,
};
use mimir_ui::markdown::{self, BlockKind, DocPoint, MarkdownView, SELECTION_BACKGROUND};

/// An answer the way Claude Code writes them: prose with inline formatting,
/// a fenced code block with indentation, an empty line and a tab, and lists.
const ANSWER: &str = "\
# Fix for the parser

The bug is in `advance`: it reports **all** bytes as *consumed*,
even the ones it did not print. See [the docs](https://example.org/vte).

```rust
fn feed(&mut self, bytes: &[u8]) {
    if self.partial.is_empty() {

        let complete = len(bytes);
\tself.advance(&bytes[..complete]);
    }
}
```

1. Run the tests
2. Commit
";

const CODE: &str = "fn feed(&mut self, bytes: &[u8]) {\n    if self.partial.is_empty() {\n\n        let complete = len(bytes);\n\tself.advance(&bytes[..complete]);\n    }\n}";

const PARAGRAPH: &str = "The bug is in advance: it reports all bytes as consumed, \
                         even the ones it did not print. See the docs.";

fn open<'a>(
    cx: &'a mut TestAppContext,
    source: &str,
) -> (Entity<MarkdownView>, &'a mut VisualTestContext) {
    cx.update(markdown::init);
    cx.add_window_view(|_window, cx| MarkdownView::new(source, cx))
}

/// The left edge of a character, in the middle of its line.
fn at(
    view: &Entity<MarkdownView>,
    cx: &mut VisualTestContext,
    block: usize,
    index: usize,
) -> Point<Pixels> {
    view.read_with(cx, |view, _| view.position_of(DocPoint::new(block, index)))
        .expect("the block was laid out")
}

fn clipboard(cx: &mut VisualTestContext) -> Option<String> {
    cx.read_from_clipboard().and_then(|item| item.text())
}

fn primary(cx: &mut VisualTestContext) -> Option<String> {
    cx.update(|_, cx| cx.read_from_primary())
        .and_then(|item| item.text())
}

/// Drags from one character to another, given as (block, byte index).
fn select(
    view: &Entity<MarkdownView>,
    cx: &mut VisualTestContext,
    from: (usize, usize),
    to: (usize, usize),
) {
    let start = at(view, cx, from.0, from.1);
    let end = at(view, cx, to.0, to.1);
    drag(cx, start, end);
}

fn drag(cx: &mut VisualTestContext, from: Point<Pixels>, to: Point<Pixels>) {
    cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(to, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
}

#[gpui::test]
fn acceptance_3_a_code_block_is_copied_byte_for_byte(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, ANSWER);
    let code = view.read_with(cx, |view, _| {
        view.document()
            .blocks()
            .iter()
            .position(|block| matches!(block.kind, BlockKind::Code { .. }))
            .expect("a code block")
    });

    // From the first character to the lower right corner of the block.
    let bounds = view
        .read_with(cx, |view, _| view.block_bounds(code))
        .expect("the block was laid out");
    let corner = point(bounds.right() - px(1.), bounds.bottom() - px(1.));
    let start = at(&view, cx, code, 0);
    drag(cx, start, corner);

    // Indentation, the empty line and the tab are those of the source.
    let from = ANSWER.find("fn feed").unwrap();
    let to = ANSWER.find("\n```\n\n1.").unwrap();
    assert_eq!(CODE, &ANSWER[from..to]);
    assert_eq!(
        clipboard(cx).map(String::into_bytes),
        Some(CODE.as_bytes().to_vec())
    );
    assert_eq!(primary(cx).as_deref(), Some(CODE));
}

#[gpui::test]
fn formatting_adds_nothing_to_the_copy(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, ANSWER);
    let bounds = view.read_with(cx, |view, _| view.block_bounds(1)).unwrap();
    let end = point(bounds.right() - px(1.), bounds.bottom() - px(1.));
    let start = at(&view, cx, 1, 0);
    drag(cx, start, end);
    assert_eq!(clipboard(cx).as_deref(), Some(PARAGRAPH));

    // A range that starts and ends inside styled text.
    let from = PARAGRAPH.find("vance").unwrap();
    let to = PARAGRAPH.find("sumed").unwrap();
    select(&view, cx, (1, from), (1, to));
    assert_eq!(
        clipboard(cx).as_deref(),
        Some("vance: it reports all bytes as con")
    );
}

#[gpui::test]
fn a_soft_wrap_adds_no_line_break(cx: &mut TestAppContext) {
    let sentence = "This sentence is long enough to be wrapped by the panel. ";
    let source = sentence.repeat(12);
    let text = source.trim_end();
    let (view, cx) = open(cx, &source);

    let (from, to) = (10, text.len() - 10);
    let (start, end) = (at(&view, cx, 0, from), at(&view, cx, 0, to));
    assert!(end.y > start.y, "the paragraph did not wrap");
    drag(cx, start, end);
    assert_eq!(clipboard(cx).as_deref(), Some(&text[from..to]));
    assert!(!text[from..to].contains('\n'));
}

#[gpui::test]
fn a_selection_runs_across_blocks_in_both_directions(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, ANSWER);
    let in_heading = at(&view, cx, 0, 8);
    let in_code = at(&view, cx, 2, 7);
    let expected = format!("the parser\n\n{PARAGRAPH}\n\nfn feed");

    drag(cx, in_heading, in_code);
    assert_eq!(clipboard(cx), Some(expected.clone()));
    let selection = view.read_with(cx, |view, _| view.selection());
    assert_eq!(selection, Some((DocPoint::new(0, 8), DocPoint::new(2, 7))));

    cx.write_to_clipboard(ClipboardItem::new_string(String::new()));
    drag(cx, in_code, in_heading);
    assert_eq!(clipboard(cx), Some(expected));
}

#[gpui::test]
fn the_caret_goes_behind_a_character_from_its_middle_on(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, ANSWER);
    let (h, e, space) = (
        at(&view, cx, 1, 1),
        at(&view, cx, 1, 2),
        at(&view, cx, 1, 3),
    );
    let width = e.x - h.x;
    let pointer = |x: Pixels| point(x, h.y);
    let end = at(&view, cx, 1, 6);

    // Left half of the "h" of "The": the selection includes it.
    drag(cx, pointer(h.x + width * 0.25), end);
    assert_eq!(clipboard(cx).as_deref(), Some("he bu"));
    // Right half: it starts behind it.
    drag(cx, pointer(h.x + width * 0.75), end);
    assert_eq!(clipboard(cx).as_deref(), Some("e bu"));
    drag(cx, pointer(space.x), end);
    assert_eq!(clipboard(cx).as_deref(), Some(" bu"));
}

#[gpui::test]
fn the_selection_is_highlighted(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, ANSWER);
    let highlight: Hsla = rgb(SELECTION_BACKGROUND).into();
    let highlighted = |cx: &mut VisualTestContext| {
        cx.update(|window, _| window.painted_quads())
            .iter()
            .filter(|quad| quad.background.as_solid() == Some(highlight))
            .count()
    };
    assert_eq!(highlighted(cx), 0);
    select(&view, cx, (0, 8), (2, 7));
    assert!(highlighted(cx) >= 3, "one quad per block at least");
}

#[gpui::test]
fn a_click_without_movement_selects_nothing(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, ANSWER);
    select(&view, cx, (1, 0), (1, 3));
    assert_eq!(clipboard(cx).as_deref(), Some("The"));

    let position = at(&view, cx, 2, 4);
    drag(cx, position, position);
    view.read_with(cx, |view, _| assert!(view.selection().is_none()));
    assert_eq!(clipboard(cx).as_deref(), Some("The"));
}

#[gpui::test]
fn ctrl_c_copies_the_selection_again(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, ANSWER);
    select(&view, cx, (3, 0), (4, 9));
    assert_eq!(
        clipboard(cx).as_deref(),
        Some("1. Run the tests\n2. Commit")
    );

    for keystroke in ["ctrl-c", "ctrl-shift-c"] {
        cx.write_to_clipboard(ClipboardItem::new_string("something else".into()));
        cx.simulate_keystrokes(keystroke);
        assert_eq!(
            clipboard(cx).as_deref(),
            Some("1. Run the tests\n2. Commit"),
            "{keystroke}"
        );
    }
}

#[gpui::test]
fn a_drag_goes_on_outside_the_view(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, ANSWER);
    let start = at(&view, cx, 3, 3);
    cx.simulate_mouse_down(start, MouseButton::Left, Modifiers::none());
    // Above the window: the selection reaches back to the first character.
    let outside = point(px(40.), px(-50.));
    cx.simulate_mouse_move(outside, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(outside, MouseButton::Left, Modifiers::none());
    assert_eq!(
        clipboard(cx),
        Some(format!(
            "Fix for the parser\n\n{PARAGRAPH}\n\n{CODE}\n\n1. "
        ))
    );
}
