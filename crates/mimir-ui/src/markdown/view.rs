//! The view of an agent answer: formatted blocks and one selection across
//! them. GPUI lays the text out; the view maps the pointer to a position in
//! the document and copies from the document, not from the screen.
//!
//! # The text is data
//!
//! What an agent wrote may be hostile. The view opens nothing and runs
//! nothing. A link that is chosen is told to the owner as an event, and only
//! the stretches of text the owner has declared to be links can be chosen
//! ([`MarkdownView::set_links`]): a link in the Markdown source is plain
//! text until the owner says otherwise. When the pointer comes onto a link
//! the owner is told where it leads ([`MarkdownEvent::LinkPointed`]), so
//! that it can show the address before anything is opened.
//!
//! # Two ways to be shown
//!
//! Alone, the view fills the room it is given, scrolls, and takes the
//! keyboard when it is clicked. Embedded ([`MarkdownView::embed`]) it is one
//! part of something that scrolls and has the keyboard itself, such as the
//! agent panel: it is as high as its text, does not scroll, and takes no
//! keyboard. Its owner then says where the keyboard is among the links and
//! copy actions ([`MarkdownView::set_cursor`]) and presses for the user
//! ([`MarkdownView::press`]).
//!
//! # The look
//!
//! Prose is set in the typeface of prose, everything literal in the
//! terminal's. A code block is a piece of terminal inside the answer: it
//! starts with a rule that carries its language and the action that copies
//! it, it is never wrapped (it scrolls sideways), and it ends with a rule.
//! Nothing here paints an area: no background behind the answer or behind a
//! code block, because the window may be drawn by the processor. A link is
//! told by its underline, not by a colour.

use std::ops::Range;
use std::time::Duration;

use gpui::{
    actions, div, point, prelude::*, px, rgb, size, AnyElement, App, AvailableSpace, Bounds,
    ClipboardItem, Context, CursorStyle, DispatchPhase, Div, ElementId, Entity, EventEmitter,
    FocusHandle, Focusable, FontStyle, FontWeight, GlobalElementId, HighlightStyle, Hitbox,
    HitboxBehavior, InspectorElementId, KeyBinding, LayoutId, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, Pixels, Point, Position, ScrollHandle, SharedString,
    StrikethroughStyle, Style, StyledText, Task, TextLayout, UnderlineStyle, Window,
};
use rust_i18n::t;

use super::document::{Block, BlockKind, DocPoint, Document, InlineStyle};
use crate::page::{self, Tone};
use crate::theme::{
    self, m, INDENT, LINE, MONO_FONT, PAD, PAD_SMALL, PROSE_FONT, PROSE_HEADING, PROSE_LINE,
    PROSE_SIZE, RADIUS, ROW_HEIGHT, SELECTION, SURFACE_RAISED, TEXT, TEXT_FAINT, TEXT_LINE,
    TEXT_MUTED, TEXT_SIZE, TEXT_SMALL,
};

mod blocks;
mod overlay;

use overlay::{caret_at, highlights, laid_out, rects_of, Overlay};

actions!(
    markdown,
    [
        /// Copies the selection to the clipboard.
        Copy
    ]
);

const KEY_CONTEXT: &str = "Markdown";
/// Background of selected text.
pub const SELECTION_BACKGROUND: u32 = SELECTION;
/// How long the action of a code block says that the block was copied.
pub const COPIED_FOR: Duration = Duration::from_secs(2);
/// List items nested deeper than this are indented no further: the depth
/// comes from the answer, and the room is narrow.
const DEEPEST_INDENT: usize = 8;
/// How high the first row of a code block is: the row of its action, with a
/// pixel above and below its frame.
const CODE_HEAD: f32 = ROW_HEIGHT + 2.;
/// How far the frame around a link with the keyboard stands off its text.
const MARK_INSET: f32 = 2.;

/// Registers the key bindings of the answer view.
pub fn init(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("ctrl-c", Copy, Some(KEY_CONTEXT)),
        KeyBinding::new("ctrl-shift-c", Copy, Some(KEY_CONTEXT)),
    ]);
}

/// What the answer view tells its owner.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MarkdownEvent {
    /// A link was chosen, by a click or by [`MarkdownView::press`]; this is
    /// what `set_links` gave for it. The view itself opens nothing.
    LinkChosen(String),
    /// The pointer came onto a link (this is what `set_links` gave for it),
    /// or left the link it was on.
    LinkPointed(Option<String>),
    /// The left button went down on the text: a selection may begin here.
    Pressed,
}

/// A stretch of a block's text that can be chosen, and what the owner is
/// told when it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextLink {
    /// The number of the block in the document.
    pub block: usize,
    /// The bytes of the block's text.
    pub range: Range<usize>,
    pub url: String,
}

/// Something in an answer the keyboard can be on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MarkdownStop {
    /// The link with this number in [`MarkdownView::links`].
    Link(usize),
    /// The action that copies the code block with this block number.
    Copy(usize),
}

/// The names under which tests find the links and the code blocks of a
/// view. Each name is followed by a number: the links count from
/// `first_link` in reading order, the code blocks from `first_code`. An
/// owner that shows several views gives each its own numbers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Names {
    /// Before the number of a link.
    pub link: &'static str,
    /// Before the number of a code block, for the code itself.
    pub code: &'static str,
    /// Before the number of a code block, for the action that copies it.
    pub copy: &'static str,
    pub first_link: usize,
    pub first_code: usize,
}

impl Default for Names {
    fn default() -> Self {
        Self {
            link: "markdown-link-",
            code: "markdown-code-",
            copy: "markdown-copy-",
            first_link: 0,
            first_code: 0,
        }
    }
}

/// The links as a view shows them: those that lie in the text, in reading
/// order; of two that overlap the earlier one stays.
pub fn tidy_links(document: &Document, links: Vec<TextLink>) -> Vec<TextLink> {
    let blocks = document.blocks();
    let mut links: Vec<TextLink> = links
        .into_iter()
        .filter(|link| {
            blocks.get(link.block).is_some_and(|block| {
                link.range.start < link.range.end
                    && link.range.end <= block.text.len()
                    && block.text.is_char_boundary(link.range.start)
                    && block.text.is_char_boundary(link.range.end)
            })
        })
        .collect();
    links.sort_by_key(|link| (link.block, link.range.start));
    let mut kept: Vec<TextLink> = Vec::with_capacity(links.len());
    for link in links {
        let overlaps = kept
            .last()
            .is_some_and(|last| last.block == link.block && link.range.start < last.range.end);
        if !overlaps {
            kept.push(link);
        }
    }
    kept
}

/// Where the keyboard can be in an answer, in the order it is read: every
/// link, and for every code block the action that copies it. `links` are
/// the links as the view shows them ([`tidy_links`]).
pub fn stops_of(document: &Document, links: &[TextLink]) -> Vec<MarkdownStop> {
    let mut stops = Vec::new();
    let mut link = 0;
    for (number, block) in document.blocks().iter().enumerate() {
        while links.get(link).is_some_and(|next| next.block <= number) {
            stops.push(MarkdownStop::Link(link));
            link += 1;
        }
        if matches!(block.kind, BlockKind::Code { .. }) {
            stops.push(MarkdownStop::Copy(number));
        }
    }
    stops
}

/// What the layer over the blocks needs of the frame that is being painted.
struct Settled {
    /// Every link that has a place, with the rectangles of its text: one
    /// for each line it is on.
    links: Vec<(usize, Vec<Bounds<Pixels>>)>,
    cursor: Option<MarkdownStop>,
    /// The place to bring into view, asked for once.
    reveal: Option<Bounds<Pixels>>,
    names: Names,
}

/// One agent answer.
pub struct MarkdownView {
    document: Document,
    /// Where the drag started and where the pointer is.
    selection: Option<(DocPoint, DocPoint)>,
    /// The pressed position while the left button is held.
    drag: Option<DocPoint>,
    /// The text layout of every block in the frame that is being built;
    /// `None` for blocks without text. A frame that is built is not always
    /// painted: a list measures what it does not show.
    pending: Vec<Option<TextLayout>>,
    /// The text layouts of the last frame that was painted. Only these have
    /// a place on the screen, so only these are ever asked for one.
    layouts: Vec<Option<TextLayout>>,
    /// What the owner declared to be links, in reading order; no two overlap.
    links: Vec<TextLink>,
    /// Where the links were painted: the number of a link and the place of
    /// one line of its text.
    hits: Vec<(usize, Hitbox)>,
    /// The link the left button went down on.
    pressed_link: Option<usize>,
    /// The link the pointer is on, as the owner was told last.
    pointed: Option<usize>,
    /// Where the owner says the keyboard is.
    cursor: Option<MarkdownStop>,
    /// Whether the place of `cursor` is to be brought into view with the
    /// next frame.
    reveal: bool,
    /// The code block whose action was used a moment ago.
    copied: Option<usize>,
    /// Takes `copied` back after `COPIED_FOR`.
    copied_reset: Option<Task<()>>,
    embedded: bool,
    names: Names,
    scroll: ScrollHandle,
    focus_handle: FocusHandle,
}

impl EventEmitter<MarkdownEvent> for MarkdownView {}

impl MarkdownView {
    pub fn new(markdown: &str, cx: &mut Context<Self>) -> Self {
        Self::from_document(Document::parse(markdown), cx)
    }

    /// A view of a document that is parsed already.
    pub fn from_document(document: Document, cx: &mut Context<Self>) -> Self {
        Self {
            document,
            selection: None,
            drag: None,
            pending: Vec::new(),
            layouts: Vec::new(),
            links: Vec::new(),
            hits: Vec::new(),
            pressed_link: None,
            pointed: None,
            cursor: None,
            reveal: false,
            copied: None,
            copied_reset: None,
            embedded: false,
            names: Names::default(),
            scroll: ScrollHandle::new(),
            focus_handle: cx.focus_handle(),
        }
    }

    /// A view that is embedded from its first frame on (see [`Self::embed`]),
    /// with its links ([`Self::set_links`]) and its names for tests.
    pub fn embedded(
        document: Document,
        links: Vec<TextLink>,
        names: Names,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut view = Self::from_document(document, cx);
        view.links = tidy_links(&view.document, links);
        view.names = names;
        view.embedded = true;
        view
    }

    /// Makes the view a part of something that scrolls and has the keyboard
    /// itself: from now on it is as high as its text, does not scroll and
    /// takes no keyboard. See the module documentation.
    pub fn embed(&mut self, cx: &mut Context<Self>) {
        if !self.embedded {
            self.embedded = true;
            cx.notify();
        }
    }

    /// Says under which names tests find the links and code blocks.
    pub fn set_names(&mut self, names: Names, cx: &mut Context<Self>) {
        if self.names != names {
            self.names = names;
            cx.notify();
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

    /// Takes the selection back, as a press beside it does.
    pub fn clear_selection(&mut self, cx: &mut Context<Self>) {
        if self.selection.is_some() || self.drag.is_some() {
            self.selection = None;
            self.drag = None;
            cx.notify();
        }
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
            let Some(block) = self.document.blocks().get(number) else {
                continue;
            };
            let text = &block.text;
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

    /// Says which stretches of the text are links. Without this call none
    /// is: a link in an answer leads wherever the agent wrote, so the owner
    /// decides which of them may be chosen and what is reported for each.
    /// Links outside the text are dropped, and of two that overlap the
    /// earlier one stays ([`tidy_links`]).
    pub fn set_links(&mut self, links: Vec<TextLink>, cx: &mut Context<Self>) {
        let links = tidy_links(&self.document, links);
        if links != self.links {
            self.links = links;
            // The numbers of the links mean other links now.
            self.hits.clear();
            self.pressed_link = None;
            self.pointed = None;
            if matches!(self.cursor, Some(MarkdownStop::Link(_))) {
                self.cursor = None;
            }
            cx.notify();
        }
    }

    /// The links as they are shown, in reading order.
    pub fn links(&self) -> &[TextLink] {
        &self.links
    }

    /// Where the keyboard can be, in the order it is read ([`stops_of`]).
    pub fn stops(&self) -> Vec<MarkdownStop> {
        stops_of(&self.document, &self.links)
    }

    /// Says where the keyboard is, for an owner that has it: the link gets
    /// a frame, the action of a code block its frame in the colour of text.
    /// With `reveal` the place is brought into view with the next frame, if
    /// what the view is embedded in scrolls for its parts (a list does).
    pub fn set_cursor(
        &mut self,
        cursor: Option<MarkdownStop>,
        reveal: bool,
        cx: &mut Context<Self>,
    ) {
        let reveal = reveal && cursor.is_some();
        if self.cursor != cursor || reveal {
            self.cursor = cursor;
            self.reveal = reveal;
            cx.notify();
        }
    }

    /// Where the owner said the keyboard is.
    pub fn cursor(&self) -> Option<MarkdownStop> {
        self.cursor
    }

    /// Does what a click on a link or on the action of a code block does:
    /// the link is told to the owner, the code is copied. A stop the view
    /// does not have does nothing.
    pub fn press(&mut self, stop: MarkdownStop, cx: &mut Context<Self>) {
        match stop {
            MarkdownStop::Link(link) => {
                if let Some(link) = self.links.get(link) {
                    cx.emit(MarkdownEvent::LinkChosen(link.url.clone()));
                }
            }
            MarkdownStop::Copy(block) => self.copy_block(block, cx),
        }
    }

    /// Copies the text of a code block to the clipboard, byte for byte, and
    /// lets its action say so for a moment. Does nothing for other blocks.
    pub fn copy_block(&mut self, block: usize, cx: &mut Context<Self>) {
        let code = self
            .document
            .blocks()
            .get(block)
            .filter(|block| matches!(block.kind, BlockKind::Code { .. }));
        let Some(code) = code else {
            return;
        };
        cx.write_to_clipboard(ClipboardItem::new_string(code.text.clone()));
        self.copied = Some(block);
        // A task that is replaced is cancelled: the moment starts anew.
        self.copied_reset = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(COPIED_FOR).await;
            let _ = this.update(cx, |this, cx| {
                this.copied = None;
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// The code block whose action says that it was copied.
    pub fn copied_block(&self) -> Option<usize> {
        self.copied
    }

    /// Forgets which link the pointer is on, without telling the owner: for
    /// an owner that moved the view under the pointer, or took the keyboard
    /// to another link. The owner hears of a link again when the pointer
    /// moves.
    pub fn pointer_left(&mut self) {
        self.pointed = None;
    }

    /// The link under the pointer: one whose text is hit, and not hidden
    /// behind something else or cut off by what the view is shown in.
    fn link_under_pointer(&self, window: &Window) -> Option<usize> {
        self.hits
            .iter()
            .find(|(_, hitbox)| hitbox.is_hovered(window))
            .map(|(link, _)| *link)
    }

    /// Tells the owner when the pointer is on another link than before, or
    /// on none any more.
    fn point_to(&mut self, link: Option<usize>, cx: &mut Context<Self>) {
        if link == self.pointed {
            return;
        }
        self.pointed = link;
        let url = link
            .and_then(|link| self.links.get(link))
            .map(|link| link.url.clone());
        cx.emit(MarkdownEvent::LinkPointed(url));
    }

    fn mouse_down(&mut self, position: Point<Pixels>, window: &Window, cx: &mut Context<Self>) {
        self.selection = None;
        self.drag = self.point_at(position);
        self.pressed_link = self.link_under_pointer(window);
        // A press without a move before it: where the link leads is said
        // from the press on.
        self.point_to(self.pressed_link, cx);
        cx.emit(MarkdownEvent::Pressed);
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

    /// Ends the drag; `released_on` is the link the button came up on, if
    /// the window saw the release and it was on one. Selecting copies at
    /// once: to the clipboard and to the primary selection. A press and a
    /// release on the same link without a selection in between is a click
    /// on that link.
    fn mouse_up(&mut self, released_on: Option<usize>, cx: &mut Context<Self>) {
        let pressed_link = self.pressed_link.take();
        if self.drag.take().is_none() {
            return;
        }
        if let Some(text) = self.selected_text().filter(|text| !text.is_empty()) {
            cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
            cx.write_to_primary(ClipboardItem::new_string(text));
        } else if self.selection.is_none() {
            let chosen = pressed_link
                .filter(|pressed| released_on == Some(*pressed))
                .and_then(|pressed| self.links.get(pressed));
            if let Some(link) = chosen {
                cx.emit(MarkdownEvent::LinkChosen(link.url.clone()));
            }
        }
        cx.notify();
    }

    fn copy(&mut self, _: &Copy, _window: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = self.selected_text().filter(|text| !text.is_empty()) {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    /// Runs when a frame of the view is painted and every block has its
    /// place: from now on positions are asked of this frame.
    fn settle(&mut self, scale: f32) -> Settled {
        self.layouts = self.pending.clone();
        let mut links = Vec::with_capacity(self.links.len());
        for (number, link) in self.links.iter().enumerate() {
            let Some(Some(layout)) = self.layouts.get(link.block) else {
                continue;
            };
            links.push((number, rects_of(layout, &link.range)));
        }
        let reveal = if std::mem::take(&mut self.reveal) {
            self.cursor
                .and_then(|stop| self.place_of(stop, &links, scale))
        } else {
            None
        };
        Settled {
            links,
            cursor: self.cursor,
            reveal,
            names: self.names,
        }
    }

    /// Where a stop is on the screen: the first line of a link, or the
    /// first row of a code block with the line under it.
    fn place_of(
        &self,
        stop: MarkdownStop,
        links: &[(usize, Vec<Bounds<Pixels>>)],
        scale: f32,
    ) -> Option<Bounds<Pixels>> {
        match stop {
            MarkdownStop::Link(link) => links
                .iter()
                .find(|(number, _)| *number == link)
                .and_then(|(_, rects)| rects.first().copied()),
            MarkdownStop::Copy(block) => {
                let layout = self.layouts.get(block)?.as_ref()?;
                let code = layout.bounds();
                Some(Bounds::from_corners(
                    point(code.left(), code.top() - px(CODE_HEAD * scale)),
                    point(code.right(), code.top() + layout.line_height()),
                ))
            }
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
}

impl Focusable for MarkdownView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for MarkdownView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let count = self.document.blocks().len();
        let mut layouts = Vec::with_capacity(count);
        let mut blocks = Vec::with_capacity(count);
        let mut code = 0;
        for (number, block) in self.document.blocks().iter().enumerate() {
            let (layout, element) = self.block_element(number, code, block, cx);
            if matches!(block.kind, BlockKind::Code { .. }) {
                code += 1;
            }
            layouts.push(layout);
            blocks.push(element);
        }
        // These get their places when this frame is painted, if it is: see
        // `settle`.
        self.pending = layouts;

        let column = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(m(PAD))
            .text_color(rgb(TEXT))
            .font_family(PROSE_FONT)
            .text_size(m(PROSE_SIZE))
            .line_height(m(PROSE_LINE))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|view, event: &MouseDownEvent, window, cx| {
                    view.mouse_down(event.position, window, cx)
                }),
            )
            .children(blocks)
            .child(Overlay { view: cx.entity() });
        if self.embedded {
            return column.into_any_element();
        }
        column
            .id("markdown")
            .size_full()
            .overflow_y_scroll()
            // Keeps the place when the view is not shown for a while.
            .track_scroll(&self.scroll)
            .track_focus(&self.focus_handle)
            .key_context(KEY_CONTEXT)
            .on_action(cx.listener(Self::copy))
            .p(m(PAD))
            .into_any_element()
    }
}
