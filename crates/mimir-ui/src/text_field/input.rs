//! The field as an input method sees it.

use super::*;

/// What an input method asks of the field and does to it. Its offsets count
/// units of UTF-16.
impl EntityInputHandler for TextField {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        adjusted_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        // A secret is not handed to the input method.
        if self.masked {
            return None;
        }
        let (text, range) = self.line.text_in_utf16(range_utf16);
        *adjusted_range = Some(range);
        Some(text.to_owned())
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.line.selection_utf16(),
            reversed: self.line.cursor() < self.line.anchor(),
        })
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        self.line.marked_utf16()
    }

    fn unmark_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.line.unmark();
        window.notify_text_input_changed(&self.focus_handle);
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.edit(window, cx, |line| line.replace_utf16(range_utf16, text));
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range_utf16: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.edit(window, cx, |line| {
            line.mark_utf16(range_utf16, new_text, new_selected_range_utf16)
        });
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        element_bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let painted = self.painted.as_ref()?;
        // Between an edit and the next frame the positions are those of
        // another text.
        if painted.shown != self.displayed_text() {
            return None;
        }
        let range = self.line.byte_range(&range_utf16);
        let left = element_bounds.left() - painted.scroll;
        Some(Bounds::from_corners(
            point(
                left + painted.x_of(self.shown_offset(range.start)),
                element_bounds.top(),
            ),
            point(
                left + painted.x_of(self.shown_offset(range.end)),
                element_bounds.bottom(),
            ),
        ))
    }

    fn selection_bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        element_bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<Bounds<Pixels>> {
        self.bounds_for_range(range_utf16, element_bounds, window, cx)
            .into_iter()
            .collect()
    }

    fn character_index_for_point(
        &mut self,
        position: Point<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        let painted = self.painted.as_ref()?;
        if !painted.bounds.contains(&position) || painted.shown != self.displayed_text() {
            return None;
        }
        Some(self.line.utf16_offset(self.offset_at(position)))
    }

    fn set_selected_text_range(
        &mut self,
        range_utf16: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.navigate(window, cx, |line| line.select_utf16(range_utf16));
    }

    fn text_length_utf16(
        &mut self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        Some(self.line.len_utf16())
    }
}
