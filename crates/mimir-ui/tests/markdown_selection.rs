//! Probe 3 (docs/PROBE-RESULTS.md): selecting and copying formatted Markdown
//! with the mouse, driven by simulated input without a window. Further down:
//! what the view does for the agent panel, which shows answers through it:
//! links the owner declares, the action that copies a code block, and where
//! the keyboard is.
//!
//! The test platform has stub font metrics, so positions always come from
//! the layout the view reports, never from fixed pixel values.

use std::cell::RefCell;
use std::rc::Rc;

use gpui::{
    point, px, rgb, ClipboardItem, Entity, Focusable, Hsla, Modifiers, MouseButton, Pixels, Point,
    TestAppContext, VisualTestContext,
};
use mimir_ui::markdown::{
    self, stops_of, tidy_links, BlockKind, DocPoint, Document, MarkdownEvent, MarkdownStop,
    MarkdownView, TextLink, COPIED_FOR, SELECTION_BACKGROUND,
};
use mimir_ui::theme::TEXT;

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

// What the view does for the agent panel.

type Events = Rc<RefCell<Vec<MarkdownEvent>>>;

const DOCS: &str = "https://example.org/vte";

/// A view of this answer, and what it tells its owner.
fn open_with_events<'a>(
    cx: &'a mut TestAppContext,
    source: &str,
) -> (Entity<MarkdownView>, &'a mut VisualTestContext, Events) {
    let (view, cx) = open(cx, source);
    let events = Events::default();
    cx.update(|_, cx| {
        let events = events.clone();
        cx.subscribe(&view, move |_, event: &MarkdownEvent, _| {
            events.borrow_mut().push(event.clone())
        })
        .detach();
    });
    (view, cx, events)
}

/// What an owner declares for the words "the docs" of the paragraph.
fn docs_link() -> TextLink {
    let from = PARAGRAPH.find("the docs").unwrap();
    TextLink {
        block: 1,
        range: from..from + "the docs".len(),
        url: DOCS.to_owned(),
    }
}

/// Does what the owner does when it has judged the links of the answer.
fn declare(view: &Entity<MarkdownView>, cx: &mut VisualTestContext, links: Vec<TextLink>) {
    view.update(cx, |view, cx| view.set_links(links, cx));
    cx.run_until_parked();
}

/// The middle of the first character of `word` in a block. The texts of
/// these tests are ASCII where they are clicked.
fn middle_of(
    view: &Entity<MarkdownView>,
    cx: &mut VisualTestContext,
    block: usize,
    word: &str,
) -> Point<Pixels> {
    let index = view.read_with(cx, |view, _| {
        view.document().blocks()[block]
            .text
            .find(word)
            .unwrap_or_else(|| panic!("block {block} does not say {word}"))
    });
    let left = at(view, cx, block, index);
    let right = at(view, cx, block, index + 1);
    assert_eq!(left.y, right.y, "the character is not at the end of a line");
    point(left.x + (right.x - left.x) / 2., left.y)
}

/// Whether the thing with this name has a frame in the colour of text,
/// painted where the thing is: the frame of the keyboard.
fn outlined(cx: &mut VisualTestContext, selector: &'static str) -> bool {
    let Some(place) = cx.debug_bounds(selector) else {
        return false;
    };
    let left = f32::from(place.left());
    let top = f32::from(place.top());
    let colour: Hsla = rgb(TEXT).into();
    cx.update(|window, _| {
        let scale = window.scale_factor();
        window.painted_quads().iter().any(|quad| {
            quad.border_color == colour
                && quad.border_widths.top.0 > 0.
                && (quad.bounds.origin.x.0 / scale - left).abs() < 1.
                && (quad.bounds.origin.y.0 / scale - top).abs() < 1.
        })
    })
}

#[test]
fn links_that_do_not_lie_in_the_text_are_dropped_and_the_rest_put_in_order() {
    // "Gr\u{fc}n" is five bytes: the letter in its middle takes two.
    let document = Document::parse("Gr\u{fc}n and blue.");
    assert_eq!(document.blocks()[0].text, "Gr\u{fc}n and blue.");
    let link = |block: usize, range: std::ops::Range<usize>, url: &str| TextLink {
        block,
        range,
        url: url.to_owned(),
    };

    let kept = tidy_links(
        &document,
        vec![
            link(0, 6..9, "and"),
            link(0, 0..5, "green"),
            // It starts inside a character.
            link(0, 3..5, "half a letter"),
            // It starts inside the link before it.
            link(0, 8..12, "overlaps"),
            // No such block, nothing in it, more than there is.
            link(1, 0..1, "no block"),
            link(0, 10..10, "empty"),
            link(0, 10..99, "too long"),
        ],
    );

    assert_eq!(kept, vec![link(0, 0..5, "green"), link(0, 6..9, "and")]);
}

#[test]
fn the_keyboard_stops_at_links_and_copy_actions_in_the_order_they_are_read() {
    let document = Document::parse(
        "See [a](https://example.org/a).\n\n```sh\nmake\n```\n\n\
         And [b](https://example.org/b) or [c](https://example.org/c).\n\n```\nx\n```\n",
    );
    let written: Vec<TextLink> = document
        .blocks()
        .iter()
        .enumerate()
        .flat_map(|(number, block)| {
            block.links.iter().map(move |link| TextLink {
                block: number,
                range: link.range.clone(),
                url: link.url.clone(),
            })
        })
        .collect();
    let links = tidy_links(&document, written);
    assert_eq!(links.len(), 3);

    assert_eq!(
        stops_of(&document, &links),
        [
            MarkdownStop::Link(0),
            MarkdownStop::Copy(1),
            MarkdownStop::Link(1),
            MarkdownStop::Link(2),
            MarkdownStop::Copy(3),
        ]
    );
    // Without links the copy actions are all there is.
    assert_eq!(
        stops_of(&document, &[]),
        [MarkdownStop::Copy(1), MarkdownStop::Copy(3)]
    );
}

#[gpui::test]
fn a_link_in_the_source_is_plain_text_until_the_owner_declares_it(cx: &mut TestAppContext) {
    let (view, cx, events) = open_with_events(cx, ANSWER);
    cx.write_to_clipboard(ClipboardItem::new_string("kept".into()));
    assert!(view.read_with(cx, |view, _| view.links().is_empty()));
    assert!(cx.debug_bounds("markdown-link-0").is_none());

    // The answer says where its link leads. That is the agent's word: a
    // click on it tells the owner of a press and of nothing else.
    let on_docs = middle_of(&view, cx, 1, "docs");
    cx.simulate_click(on_docs, Modifiers::none());
    assert_eq!(*events.borrow(), [MarkdownEvent::Pressed]);

    events.borrow_mut().clear();
    declare(&view, cx, vec![docs_link()]);
    assert_eq!(view.read_with(cx, |view, _| view.links().len()), 1);
    // The link has a place of its own, where its words begin.
    let link = cx
        .debug_bounds("markdown-link-0")
        .expect("the link has a place");
    let begins = at(&view, cx, 1, PARAGRAPH.find("the docs").unwrap());
    assert!(
        (link.left() - begins.x).abs() <= px(3.),
        "{link:?}, {begins:?}"
    );
    assert!(link.top() <= begins.y && begins.y <= link.bottom());
    let on_docs = middle_of(&view, cx, 1, "docs");

    cx.simulate_click(on_docs, Modifiers::none());

    // Where it leads is said from the press on, and the click chooses it.
    assert_eq!(
        *events.borrow(),
        [
            MarkdownEvent::LinkPointed(Some(DOCS.to_owned())),
            MarkdownEvent::Pressed,
            MarkdownEvent::LinkChosen(DOCS.to_owned()),
        ]
    );
    // The view opened nothing and copied nothing.
    assert_eq!(clipboard(cx).as_deref(), Some("kept"));
    assert!(view.read_with(cx, |view, _| view.selection().is_none()));
}

#[gpui::test]
fn the_pointer_on_a_link_tells_where_it_leads_and_when_it_leaves(cx: &mut TestAppContext) {
    let (view, cx, events) = open_with_events(cx, ANSWER);
    declare(&view, cx, vec![docs_link()]);
    let on_docs = middle_of(&view, cx, 1, "docs");
    let on_the = middle_of(&view, cx, 1, "the docs");
    let beside = middle_of(&view, cx, 1, "bug");

    cx.simulate_mouse_move(on_docs, None::<MouseButton>, Modifiers::none());
    assert_eq!(
        *events.borrow(),
        [MarkdownEvent::LinkPointed(Some(DOCS.to_owned()))]
    );

    // On the same link it is said once.
    cx.simulate_mouse_move(on_the, None::<MouseButton>, Modifiers::none());
    assert_eq!(events.borrow().len(), 1);

    cx.simulate_mouse_move(beside, None::<MouseButton>, Modifiers::none());
    assert_eq!(
        *events.borrow(),
        [
            MarkdownEvent::LinkPointed(Some(DOCS.to_owned())),
            MarkdownEvent::LinkPointed(None),
        ]
    );

    // An owner that moved the view under the pointer hears of the link
    // again when the pointer moves.
    cx.simulate_mouse_move(on_docs, None::<MouseButton>, Modifiers::none());
    view.update(cx, |view, _| view.pointer_left());
    cx.simulate_mouse_move(on_the, None::<MouseButton>, Modifiers::none());
    assert_eq!(events.borrow().len(), 4);
    assert_eq!(
        events.borrow()[3],
        MarkdownEvent::LinkPointed(Some(DOCS.to_owned()))
    );
}

#[gpui::test]
fn a_drag_that_starts_on_a_link_selects_and_chooses_nothing(cx: &mut TestAppContext) {
    let (view, cx, events) = open_with_events(cx, ANSWER);
    declare(&view, cx, vec![docs_link()]);
    let on_docs = middle_of(&view, cx, 1, "docs");
    let before_see = at(&view, cx, 1, PARAGRAPH.find("See").unwrap());

    drag(cx, on_docs, before_see);

    assert_eq!(clipboard(cx).as_deref(), Some("See the d"));
    assert!(!events
        .borrow()
        .iter()
        .any(|event| matches!(event, MarkdownEvent::LinkChosen(_))));

    // Nor does a press on the link that is released beside it.
    events.borrow_mut().clear();
    let beside = middle_of(&view, cx, 1, "bug");
    cx.simulate_mouse_down(on_docs, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(beside, MouseButton::Left, Modifiers::none());
    assert!(!events
        .borrow()
        .iter()
        .any(|event| matches!(event, MarkdownEvent::LinkChosen(_))));
}

#[gpui::test]
fn the_action_of_a_code_block_copies_it_and_says_so_for_a_moment(cx: &mut TestAppContext) {
    let (view, cx, events) = open_with_events(cx, ANSWER);
    let code = cx
        .debug_bounds("markdown-code-0")
        .expect("the code has a place");
    let action = cx
        .debug_bounds("markdown-copy-0")
        .expect("so has its action");
    assert!(
        action.bottom() <= code.top() + px(0.5),
        "the action is above"
    );
    assert!(cx.debug_bounds("markdown-copy-1").is_none());
    assert_eq!(view.read_with(cx, |view, _| view.copied_block()), None);

    cx.simulate_click(action.center(), Modifiers::none());

    // Byte for byte, with its tab and its empty line.
    assert_eq!(
        clipboard(cx).map(String::into_bytes),
        Some(CODE.as_bytes().to_vec())
    );
    assert_eq!(view.read_with(cx, |view, _| view.copied_block()), Some(2));
    // The press was the action's: nothing is selected, nothing went to
    // the primary selection, and the owner heard of no press on the text.
    assert!(view.read_with(cx, |view, _| view.selection().is_none()));
    assert_eq!(primary(cx), None);
    assert!(events.borrow().is_empty());

    cx.executor().advance_clock(COPIED_FOR / 2);
    cx.run_until_parked();
    assert_eq!(view.read_with(cx, |view, _| view.copied_block()), Some(2));
    cx.executor().advance_clock(COPIED_FOR);
    cx.run_until_parked();
    assert_eq!(view.read_with(cx, |view, _| view.copied_block()), None);
}

#[gpui::test]
fn press_does_for_the_keyboard_what_a_click_does(cx: &mut TestAppContext) {
    let (view, cx, events) = open_with_events(cx, ANSWER);
    declare(&view, cx, vec![docs_link()]);
    assert_eq!(
        view.read_with(cx, |view, _| view.stops()),
        [MarkdownStop::Link(0), MarkdownStop::Copy(2)]
    );

    view.update(cx, |view, cx| view.press(MarkdownStop::Link(0), cx));
    cx.run_until_parked();
    assert_eq!(
        *events.borrow(),
        [MarkdownEvent::LinkChosen(DOCS.to_owned())]
    );

    view.update(cx, |view, cx| view.press(MarkdownStop::Copy(2), cx));
    cx.run_until_parked();
    assert_eq!(clipboard(cx).as_deref(), Some(CODE));

    // What the view does not have does nothing: no such link, and a block
    // that is no code.
    cx.write_to_clipboard(ClipboardItem::new_string("kept".into()));
    view.update(cx, |view, cx| {
        view.press(MarkdownStop::Link(7), cx);
        view.press(MarkdownStop::Copy(1), cx);
        view.press(MarkdownStop::Copy(99), cx);
    });
    cx.run_until_parked();
    assert_eq!(events.borrow().len(), 1);
    assert_eq!(clipboard(cx).as_deref(), Some("kept"));
}

#[gpui::test]
fn the_keyboard_on_a_link_or_an_action_gives_it_a_frame(cx: &mut TestAppContext) {
    let (view, cx, _events) = open_with_events(cx, ANSWER);
    declare(&view, cx, vec![docs_link()]);
    assert!(!outlined(cx, "markdown-link-0"));
    assert!(!outlined(cx, "markdown-copy-0"));

    view.update(cx, |view, cx| {
        view.set_cursor(Some(MarkdownStop::Link(0)), false, cx)
    });
    cx.run_until_parked();
    assert!(outlined(cx, "markdown-link-0"));
    assert!(!outlined(cx, "markdown-copy-0"));

    view.update(cx, |view, cx| {
        view.set_cursor(Some(MarkdownStop::Copy(2)), false, cx)
    });
    cx.run_until_parked();
    assert!(!outlined(cx, "markdown-link-0"));
    assert!(outlined(cx, "markdown-copy-0"));

    view.update(cx, |view, cx| view.set_cursor(None, false, cx));
    cx.run_until_parked();
    assert!(!outlined(cx, "markdown-link-0"));
    assert!(!outlined(cx, "markdown-copy-0"));
}

#[gpui::test]
fn an_embedded_view_leaves_the_keyboard_to_its_owner(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, ANSWER);
    let focused = |cx: &mut VisualTestContext| {
        cx.update(|window, cx| view.focus_handle(cx).is_focused(window))
    };

    // Alone, a click gives the view the keyboard.
    let position = at(&view, cx, 1, 2);
    cx.simulate_click(position, Modifiers::none());
    assert!(focused(cx));

    cx.update(|window, cx| window.blur(cx));
    view.update(cx, |view, cx| view.embed(cx));
    cx.run_until_parked();

    // Embedded, it selects as before and takes no keyboard: its owner has
    // it, and copies with its own keys.
    select(&view, cx, (1, 0), (1, 3));
    assert_eq!(clipboard(cx).as_deref(), Some("The"));
    assert!(!focused(cx));
    cx.write_to_clipboard(ClipboardItem::new_string("something else".into()));
    cx.simulate_keystrokes("ctrl-c");
    assert_eq!(clipboard(cx).as_deref(), Some("something else"));
    assert_eq!(
        view.read_with(cx, |view, _| view.selected_text())
            .as_deref(),
        Some("The")
    );
}
