//! How a field is laid out and drawn.

use super::*;

/// The runs of a shaped text: one, or up to three with the text that an
/// input method still works on underlined.
fn runs(plain: TextRun, marked: Option<Range<usize>>) -> Vec<TextRun> {
    let marked = marked.filter(|marked| !marked.is_empty() && marked.end <= plain.len);
    let Some(marked) = marked else {
        return vec![plain];
    };
    let before = TextRun {
        len: marked.start,
        ..plain.clone()
    };
    let underlined = TextRun {
        len: marked.len(),
        underline: Some(UnderlineStyle {
            thickness: px(1.),
            color: Some(plain.color),
            wavy: false,
        }),
        ..plain.clone()
    };
    let after = TextRun {
        len: plain.len - marked.end,
        ..plain
    };
    [before, underlined, after]
        .into_iter()
        .filter(|run| run.len > 0)
        .collect()
}

/// Paints the text of a field, its selection and its cursor, and takes the
/// input method and the pointer for it.
pub(super) struct FieldElement {
    pub(super) field: Entity<TextField>,
}

pub(super) struct FieldPrepaint {
    /// The text that `text` is the shape of.
    shown: String,
    /// `None` while the field is empty.
    text: Option<ShapedLine>,
    /// Only while the field is empty.
    placeholder: Option<ShapedLine>,
    scroll: Pixels,
    selection: Option<Bounds<Pixels>>,
    /// Only with the keyboard.
    cursor: Option<Bounds<Pixels>>,
}

impl Element for FieldElement {
    type RequestLayoutState = ();
    type PrepaintState = FieldPrepaint;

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
        // As wide as the field lets it be, one line high: the line of the
        // text size the window is drawn at.
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        style.size.height = m(TEXT_LINE).into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let field = self.field.read(cx);
        let shown = field.displayed_text();
        let cursor = field.shown_offset(field.line.cursor());
        let selected = field.line.selection();
        let selected = field.shown_offset(selected.start)..field.shown_offset(selected.end);
        let marked = field
            .line
            .marked()
            .map(|marked| field.shown_offset(marked.start)..field.shown_offset(marked.end));
        let scroll = field
            .painted
            .as_ref()
            .map_or(px(0.), |painted| painted.scroll);
        let focused = field.focus_handle.is_focused(window);
        let placeholder = field.placeholder.clone();

        // Font, size and colour come from the style of the field.
        let style = window.text_style();
        let font_size = style.font_size.to_pixels(window.rem_size());
        let plain = TextRun {
            len: shown.len(),
            font: style.font(),
            color: style.color,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let (text, placeholder) = if !shown.is_empty() {
            let runs = runs(plain, marked);
            let text = window.text_system().shape_line(
                SharedString::from(shown.clone()),
                font_size,
                &runs,
                None,
            );
            (Some(text), None)
        } else if !placeholder.is_empty() {
            let run = TextRun {
                len: placeholder.len(),
                color: rgb(TEXT_FAINT).into(),
                ..plain
            };
            let placeholder = window
                .text_system()
                .shape_line(placeholder, font_size, &[run], None);
            (None, Some(placeholder))
        } else {
            (None, None)
        };

        let x_of = |offset: usize| {
            text.as_ref()
                .map_or(px(0.), |line| line.x_for_index(offset))
        };
        let width = text.as_ref().map_or(px(0.), |line| line.width());
        // The cursor at the end of the text still has to show.
        let room = (bounds.size.width - px(CURSOR_WIDTH)).max(px(0.));
        let scroll = px(scroll_to_show(
            f32::from(scroll),
            f32::from(x_of(cursor)),
            f32::from(width),
            f32::from(room),
        ));
        let left = bounds.left() - scroll;
        let selection = (!selected.is_empty()).then(|| {
            Bounds::from_corners(
                point(left + x_of(selected.start), bounds.top()),
                point(left + x_of(selected.end), bounds.bottom()),
            )
        });
        let cursor = focused.then(|| {
            Bounds::new(
                point(left + x_of(cursor), bounds.top()),
                size(px(CURSOR_WIDTH), bounds.size.height),
            )
        });
        FieldPrepaint {
            shown,
            text,
            placeholder,
            scroll,
            selection,
            cursor,
        }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let focus_handle = self.field.read(cx).focus_handle.clone();
        // Typed text and the input method reach the field through this; it
        // only counts while the field has the keyboard.
        window.handle_input(
            &focus_handle,
            ElementInputHandler::new(bounds, self.field.clone()),
            cx,
        );

        // The element is one line high.
        let line_height = bounds.size.height;
        let scroll = prepaint.scroll;
        // Nothing clips to the element by itself, and scrolled text is
        // wider than the field.
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            // Back to front: selection, text, cursor.
            if let Some(selection) = prepaint.selection {
                window.paint_quad(fill(selection, rgb(SELECTION)));
            }
            if let Some(text) = &prepaint.text {
                let origin = point(bounds.left() - scroll, bounds.top());
                let _ = text.paint(origin, line_height, TextAlign::Left, None, window, cx);
            } else if let Some(placeholder) = &prepaint.placeholder {
                let _ = placeholder.paint(
                    bounds.origin,
                    line_height,
                    TextAlign::Left,
                    None,
                    window,
                    cx,
                );
            }
            if let Some(cursor) = prepaint.cursor {
                window.paint_quad(fill(cursor, rgb(TEXT)));
            }
        });

        // Hands the geometry to the field without `cx.notify()`: this
        // records where the text is, it does not change what is shown.
        let painted = Painted {
            shown: std::mem::take(&mut prepaint.shown),
            line: prepaint.text.take(),
            bounds,
            scroll,
        };
        let stale = self.field.update(cx, |field, _| {
            field.painted = Some(painted);
            std::mem::take(&mut field.input_method_stale)
        });
        if stale {
            window.notify_text_input_changed(&focus_handle);
        }

        // Mouse listeners are window-wide and live for one frame. The press
        // is taken by the field itself, which is larger than its text; a
        // drag goes on outside of it, so move and release are taken here
        // without a test for the place.
        window.on_mouse_event({
            let field = self.field.clone();
            move |event: &MouseMoveEvent, phase, window, cx| {
                if phase != DispatchPhase::Bubble || !field.read(cx).selecting {
                    return;
                }
                field.update(cx, |field, cx| {
                    if event.pressed_button == Some(MouseButton::Left) {
                        field.dragged(event.position, window, cx);
                    } else {
                        // The release happened where the window did not see it.
                        field.released(cx);
                    }
                });
            }
        });
        window.on_mouse_event({
            let field = self.field.clone();
            move |event: &MouseUpEvent, phase, _window, cx| {
                if phase == DispatchPhase::Bubble && event.button == MouseButton::Left {
                    field.update(cx, |field, cx| field.released(cx));
                }
            }
        });
    }
}
