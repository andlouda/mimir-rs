//! The view of an agent answer: formatted blocks and one selection across
//! them. GPUI lays the text out; the view maps the pointer to a position in
//! the document and copies from the document, not from the screen.

use std::ops::Range;

use gpui::{
    actions, div, point, prelude::*, px, rgb, AnyElement, App, Bounds, ClipboardItem, Context,
    DispatchPhase, ElementId, Entity, FocusHandle, Focusable, FontStyle, FontWeight,
    GlobalElementId, HighlightStyle, InspectorElementId, KeyBinding, LayoutId, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, Position, SharedString,
    StrikethroughStyle, Style, StyledText, TextLayout, UnderlineStyle, Window,
};

use super::document::{Block, BlockKind, DocPoint, Document, InlineStyle};

actions!(
    markdown,
    [
        /// Copies the selection to the clipboard.
        Copy
    ]
);

const KEY_CONTEXT: &str = "Markdown";
// Fonts and colours become settings and a theme with the agent panel.
const BODY_FONT: &str = "DejaVu Sans";
const CODE_FONT: &str = "DejaVu Sans Mono";
const BACKGROUND: u32 = 0x10131b;
const FOREGROUND: u32 = 0xd0d4dc;
const CODE_BACKGROUND: u32 = 0x0c0e14;
const INLINE_CODE_BACKGROUND: u32 = 0x232838;
const LINK: u32 = 0x6cb6ff;
const RULE: u32 = 0x3a4050;
/// Background of selected text.
pub const SELECTION_BACKGROUND: u32 = 0x264f78;

/// Registers the key bindings of the answer view.
pub fn init(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("ctrl-c", Copy, Some(KEY_CONTEXT)),
        KeyBinding::new("ctrl-shift-c", Copy, Some(KEY_CONTEXT)),
    ]);
}

/// One agent answer.
pub struct MarkdownView {
    document: Document,
    /// Where the drag started and where the pointer is.
    selection: Option<(DocPoint, DocPoint)>,
    /// The pressed position while the left button is held.
    drag: Option<DocPoint>,
    /// The text layout of every block in the last frame; `None` for blocks
    /// without text.
    layouts: Vec<Option<TextLayout>>,
    focus_handle: FocusHandle,
}

impl MarkdownView {
    pub fn new(markdown: &str, cx: &mut Context<Self>) -> Self {
        Self {
            document: Document::parse(markdown),
            selection: None,
            drag: None,
            layouts: Vec::new(),
            focus_handle: cx.focus_handle(),
        }
    }

    pub fn document(&self) -> &Document {
        &self.document
    }

    /// Start and end of the selection in reading order.
    pub fn selection(&self) -> Option<(DocPoint, DocPoint)> {
        let (anchor, head) = self.selection?;
        Some(if anchor <= head {
            (anchor, head)
        } else {
            (head, anchor)
        })
    }

    /// The selected text as it is copied, see `Document::text_between`.
    pub fn selected_text(&self) -> Option<String> {
        let (start, end) = self.selection()?;
        Some(self.document.text_between(start, end))
    }

    /// Where a block was painted in the last frame, in window coordinates.
    pub fn block_bounds(&self, block: usize) -> Option<Bounds<Pixels>> {
        Some(self.layouts.get(block)?.as_ref()?.bounds())
    }

    /// The left edge of the character at `at`, in the middle of its line.
    pub fn position_of(&self, at: DocPoint) -> Option<Point<Pixels>> {
        let layout = self.layouts.get(at.block)?.as_ref()?;
        let position = layout.position_for_index(at.index)?;
        Some(point(position.x, position.y + layout.line_height() / 2.))
    }

    /// The document position nearest to a pointer position. Between two
    /// blocks it is the end of the upper one.
    pub fn point_at(&self, position: Point<Pixels>) -> Option<DocPoint> {
        let mut nearest = None;
        for (number, layout) in self.layouts.iter().enumerate() {
            let Some(layout) = layout else {
                continue;
            };
            let text = &self.document.blocks()[number].text;
            let bounds = layout.bounds();
            if position.y < bounds.top() {
                return Some(nearest.unwrap_or(DocPoint::new(number, 0)));
            }
            if position.y < bounds.bottom() {
                return Some(DocPoint::new(number, caret_at(layout, text, position)));
            }
            nearest = Some(DocPoint::new(number, text.len()));
        }
        nearest
    }

    fn mouse_down(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        self.selection = None;
        self.drag = self.point_at(position);
        cx.notify();
    }

    fn mouse_drag(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(anchor) = self.drag else {
            return;
        };
        let Some(head) = self.point_at(position) else {
            return;
        };
        // A selection only comes into being once the pointer has moved on.
        if self.selection.is_some() || head != anchor {
            self.selection = Some((anchor, head));
            cx.notify();
        }
    }

    /// Ends the drag. Selecting copies at once: to the clipboard and to the
    /// primary selection.
    fn mouse_up(&mut self, cx: &mut Context<Self>) {
        if self.drag.take().is_none() {
            return;
        }
        if let Some(text) = self.selected_text().filter(|text| !text.is_empty()) {
            cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
            cx.write_to_primary(ClipboardItem::new_string(text));
        }
        cx.notify();
    }

    fn copy(&mut self, _: &Copy, _window: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = self.selected_text().filter(|text| !text.is_empty()) {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    /// The selected bytes of one block.
    fn selected_in(&self, number: usize, block: &Block) -> Option<Range<usize>> {
        let (start, end) = self.selection()?;
        if number < start.block || number > end.block {
            return None;
        }
        let len = block.text.len();
        let from = if number == start.block {
            start.index.min(len)
        } else {
            0
        };
        let to = if number == end.block {
            end.index.min(len)
        } else {
            len
        };
        (from < to).then_some(from..to)
    }

    fn block_element(&self, number: usize, block: &Block) -> (Option<TextLayout>, AnyElement) {
        if block.kind == BlockKind::Rule {
            let rule = div().h(px(1.)).bg(rgb(RULE)).into_any_element();
            return (None, rule);
        }
        let selected = self.selected_in(number, block);
        let mut text = StyledText::new(SharedString::from(block.text.clone()))
            .with_highlights(highlights(block, selected));
        let mut code: Vec<Range<usize>> = block
            .spans
            .iter()
            .filter(|span| span.style == InlineStyle::Code)
            .map(|span| span.range.clone())
            .collect();
        if !code.is_empty() {
            code.sort_by_key(|range| range.start);
            let font = SharedString::from(CODE_FONT);
            text = text
                .with_font_family_overrides(code.into_iter().map(|range| (range, font.clone())));
        }
        let layout = text.layout().clone();
        let element = match &block.kind {
            BlockKind::Heading(level) => div()
                .font_weight(FontWeight::BOLD)
                .text_size(px(match level {
                    1 => 22.,
                    2 => 18.,
                    _ => 15.,
                }))
                .child(text),
            BlockKind::Code { .. } => div()
                .p_2()
                .rounded_md()
                .bg(rgb(CODE_BACKGROUND))
                .font_family(CODE_FONT)
                .child(text),
            BlockKind::ListItem { depth } => div().pl(px(16. * *depth as f32)).child(text),
            BlockKind::Quote => div()
                .pl_3()
                .border_l_2()
                .border_color(rgb(RULE))
                .child(text),
            BlockKind::TableRow { header } => {
                let row = div().font_family(CODE_FONT);
                if *header {
                    row.font_weight(FontWeight::BOLD).child(text)
                } else {
                    row.child(text)
                }
            }
            BlockKind::Paragraph | BlockKind::Rule => div().child(text),
        };
        (Some(layout), element.into_any_element())
    }
}

/// The caret position nearest to the pointer inside one block.
fn caret_at(layout: &TextLayout, text: &str, position: Point<Pixels>) -> usize {
    let (Ok(index) | Err(index)) = layout.index_for_position(position);
    let mut index = index.min(text.len());
    while !text.is_char_boundary(index) {
        index -= 1;
    }
    // `index` is the character under the pointer. In its right half the
    // caret belongs behind it.
    let Some(character) = text[index..].chars().next() else {
        return index;
    };
    let next = index + character.len_utf8();
    if let (Some(left), Some(right)) = (
        layout.position_for_index(index),
        layout.position_for_index(next),
    ) {
        if left.y == right.y && position.x >= left.x + (right.x - left.x) / 2. {
            return next;
        }
    }
    index
}

/// Inline styles and the selection as sorted ranges that do not overlap.
fn highlights(
    block: &Block,
    selected: Option<Range<usize>>,
) -> Vec<(Range<usize>, HighlightStyle)> {
    let mut edges = vec![0, block.text.len()];
    for span in &block.spans {
        edges.extend([span.range.start, span.range.end]);
    }
    if let Some(selected) = &selected {
        edges.extend([selected.start, selected.end]);
    }
    edges.sort_unstable();
    edges.dedup();

    let mut ranges = Vec::new();
    for pair in edges.windows(2) {
        let (from, to) = (pair[0], pair[1]);
        let covers = |range: &Range<usize>| range.start <= from && to <= range.end;
        let mut style = HighlightStyle::default();
        for span in block.spans.iter().filter(|span| covers(&span.range)) {
            match span.style {
                InlineStyle::Strong => style.font_weight = Some(FontWeight::BOLD),
                InlineStyle::Emphasis => style.font_style = Some(FontStyle::Italic),
                InlineStyle::Strikethrough => {
                    style.strikethrough = Some(StrikethroughStyle {
                        thickness: px(1.),
                        color: None,
                    })
                }
                InlineStyle::Code => {
                    style.background_color = Some(rgb(INLINE_CODE_BACKGROUND).into())
                }
                InlineStyle::Link => {
                    style.color = Some(rgb(LINK).into());
                    style.underline = Some(UnderlineStyle {
                        thickness: px(1.),
                        color: None,
                        wavy: false,
                    });
                }
            }
        }
        if selected.as_ref().is_some_and(covers) {
            style.background_color = Some(rgb(SELECTION_BACKGROUND).into());
        }
        if style != HighlightStyle::default() {
            ranges.push((from..to, style));
        }
    }
    ranges
}

impl Focusable for MarkdownView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for MarkdownView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut layouts = Vec::with_capacity(self.document.blocks().len());
        let mut blocks = Vec::with_capacity(self.document.blocks().len());
        for (number, block) in self.document.blocks().iter().enumerate() {
            let (layout, element) = self.block_element(number, block);
            layouts.push(layout);
            blocks.push(element);
        }
        // The layouts are filled in when this frame is laid out, which is
        // before any mouse event can ask for them.
        self.layouts = layouts;

        div()
            .id("markdown")
            .size_full()
            .overflow_y_scroll()
            .track_focus(&self.focus_handle)
            .key_context(KEY_CONTEXT)
            .on_action(cx.listener(Self::copy))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|view, event: &MouseDownEvent, _window, cx| {
                    view.mouse_down(event.position, cx)
                }),
            )
            .bg(rgb(BACKGROUND))
            .text_color(rgb(FOREGROUND))
            .font_family(BODY_FONT)
            .text_size(px(14.))
            .line_height(px(20.))
            .p_3()
            .flex()
            .flex_col()
            .gap_2()
            .children(blocks)
            .child(DragListener { view: cx.entity() })
    }
}

/// Follows a drag wherever the pointer goes. The listeners of a `div` only
/// fire while the pointer is over it; these are window-wide.
struct DragListener {
    view: Entity<MarkdownView>,
}

impl Element for DragListener {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        // Takes no room in the column of blocks.
        let style = Style {
            position: Position::Absolute,
            ..Style::default()
        };
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Self::PrepaintState {
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        _prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        _cx: &mut App,
    ) {
        window.on_mouse_event({
            let view = self.view.clone();
            move |event: &MouseMoveEvent, phase, _window, cx| {
                if phase != DispatchPhase::Bubble {
                    return;
                }
                view.update(cx, |view, cx| {
                    if event.pressed_button == Some(MouseButton::Left) {
                        view.mouse_drag(event.position, cx);
                    } else {
                        // The release happened where the window did not see it.
                        view.mouse_up(cx);
                    }
                });
            }
        });
        window.on_mouse_event({
            let view = self.view.clone();
            move |event: &MouseUpEvent, phase, _window, cx| {
                if phase == DispatchPhase::Bubble && event.button == MouseButton::Left {
                    view.update(cx, |view, cx| view.mouse_up(cx));
                }
            }
        });
    }
}
