//! What lies over the text: selection, links and the place under a point.

use super::*;

/// A block's text as it is laid out. A tab takes the room of one blank
/// there: the typeface has no sign for it. The text that is copied keeps
/// its tabs, and every byte keeps its place, so positions in the two texts
/// are the same.
pub(super) fn laid_out(text: &str) -> SharedString {
    if text.contains('\t') {
        SharedString::from(text.replace('\t', " "))
    } else {
        SharedString::from(text.to_owned())
    }
}

/// Where a stretch of a block's text was painted: one rectangle for each
/// line it is on. On the lines between its first and its last the stretch
/// is all there is, so the rectangle is as wide as the block.
pub(super) fn rects_of(layout: &TextLayout, range: &Range<usize>) -> Vec<Bounds<Pixels>> {
    let (Some(start), Some(end)) = (
        layout.position_for_index(range.start),
        layout.position_for_index(range.end),
    ) else {
        return Vec::new();
    };
    let line = layout.line_height();
    if start.y == end.y {
        return vec![Bounds::from_corners(start, point(end.x, end.y + line))];
    }
    let block = layout.bounds();
    let mut rects = vec![Bounds::from_corners(
        start,
        point(block.right(), start.y + line),
    )];
    if end.y > start.y + line {
        rects.push(Bounds::from_corners(
            point(block.left(), start.y + line),
            point(block.right(), end.y),
        ));
    }
    if end.x > block.left() {
        rects.push(Bounds::from_corners(
            point(block.left(), end.y),
            point(end.x, end.y + line),
        ));
    }
    rects
}

/// The caret position nearest to the pointer inside one block.
pub(super) fn caret_at(layout: &TextLayout, text: &str, position: Point<Pixels>) -> usize {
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

/// Inline styles, links and the selection as sorted ranges that do not
/// overlap. A link in the Markdown source is only shown as one where
/// `links` has it.
pub(super) fn highlights(
    block: &Block,
    links: &[Range<usize>],
    selected: Option<Range<usize>>,
) -> Vec<(Range<usize>, HighlightStyle)> {
    let mut edges = vec![0, block.text.len()];
    for span in &block.spans {
        edges.extend([span.range.start, span.range.end]);
    }
    for link in links {
        edges.extend([link.start, link.end]);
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
                // Code in a line is told apart by its typeface and by the
                // surface behind it.
                InlineStyle::Code => style.background_color = Some(rgb(SURFACE_RAISED).into()),
                // Whether it is shown as a link is up to `links`.
                InlineStyle::Link => {}
            }
        }
        // A link is told by its line, not by a colour: the panel stays
        // dark while nothing needs a hand.
        if links.iter().any(covers) {
            style.color = Some(rgb(TEXT).into());
            style.underline = Some(UnderlineStyle {
                thickness: px(1.),
                color: Some(rgb(TEXT).into()),
                wavy: false,
            });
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

/// What lies over the blocks of a view and takes no room among them. It
/// follows a drag wherever the pointer goes (the listeners of a `div` only
/// fire while the pointer is over it; these are window-wide), and it knows
/// where the links are: it makes the pointer a hand over them, tells which
/// one the pointer is on, and frames the one with the keyboard.
pub(super) struct Overlay {
    pub(super) view: Entity<MarkdownView>,
}

/// What the overlay made of a frame.
pub(super) struct OverlayFrame {
    /// A place for each line of each link, for the shape of the pointer.
    hits: Vec<Hitbox>,
    /// The frames around the links: shown where the keyboard is, and the
    /// first of each link is what tests find the link by.
    marks: Vec<AnyElement>,
}

/// The frame around one line of a link. It shows only where the keyboard
/// is, and it takes no clicks: the text under it does.
fn link_mark(rect: Bounds<Pixels>, inset: Pixels, focused: bool, name: Option<String>) -> Div {
    let mark = div()
        .w(rect.size.width + 2. * inset)
        .h(rect.size.height)
        .border_1()
        .border_color(page::outline(focused))
        .rounded(m(RADIUS));
    match name {
        Some(name) => mark.debug_selector(move || name),
        None => mark,
    }
}

impl Element for Overlay {
    type RequestLayoutState = ();
    type PrepaintState = OverlayFrame;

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
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        // This element is the last child, so every block has its place in
        // this frame already.
        let scale = theme::scale(window);
        let settled = self.view.update(cx, |view, _| view.settle(scale));
        let inset = px(MARK_INSET * scale);
        if let Some(place) = settled.reveal {
            // What the view is part of scrolls to this place, if it does
            // that for its parts.
            window.request_autoscroll(place);
        }
        let names = settled.names;
        let mut hits: Vec<(usize, Hitbox)> = Vec::new();
        let mut marks = Vec::new();
        for (link, rects) in settled.links {
            let focused = settled.cursor == Some(MarkdownStop::Link(link));
            for (line, rect) in rects.into_iter().enumerate() {
                hits.push((link, window.insert_hitbox(rect, HitboxBehavior::Normal)));
                let name =
                    (line == 0).then(|| format!("{}{}", names.link, names.first_link + link));
                let room = size(
                    AvailableSpace::Definite(rect.size.width + 2. * inset),
                    AvailableSpace::Definite(rect.size.height),
                );
                let mut mark = link_mark(rect, inset, focused, name).into_any_element();
                mark.layout_as_root(room, window, cx);
                mark.prepaint_at(point(rect.origin.x - inset, rect.origin.y), window, cx);
                marks.push(mark);
            }
        }
        let places = hits.iter().map(|(_, hitbox)| hitbox.clone()).collect();
        self.view.update(cx, |view, _| view.hits = hits);
        OverlayFrame {
            hits: places,
            marks,
        }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        frame: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        for hitbox in &frame.hits {
            window.set_cursor_style(CursorStyle::PointingHand, hitbox);
        }
        for mark in &mut frame.marks {
            mark.paint(window, cx);
        }

        window.on_mouse_event({
            let view = self.view.clone();
            move |event: &MouseMoveEvent, phase, window, cx| {
                if phase != DispatchPhase::Bubble {
                    return;
                }
                view.update(cx, |view, cx| {
                    if event.pressed_button == Some(MouseButton::Left) {
                        view.mouse_drag(event.position, cx);
                    } else {
                        // The release happened where the window did not see it.
                        view.mouse_up(None, cx);
                        let link = view.link_under_pointer(window);
                        view.point_to(link, cx);
                    }
                });
            }
        });
        window.on_mouse_event({
            let view = self.view.clone();
            move |event: &MouseUpEvent, phase, window, cx| {
                if phase == DispatchPhase::Bubble && event.button == MouseButton::Left {
                    view.update(cx, |view, cx| {
                        let link = view.link_under_pointer(window);
                        view.mouse_up(link, cx);
                    });
                }
            }
        });
    }
}
