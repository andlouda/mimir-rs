//! The elements of the blocks of a document.

use super::*;

impl MarkdownView {
    /// One block: its text laid out by GPUI, and what stands around it.
    /// `code` counts the code blocks before this one.
    pub(super) fn block_element(
        &self,
        number: usize,
        code: usize,
        block: &Block,
        cx: &Context<Self>,
    ) -> (Option<TextLayout>, AnyElement) {
        if block.kind == BlockKind::Rule {
            return (None, page::rule().into_any_element());
        }
        let selected = self.selected_in(number, block);
        let links: Vec<Range<usize>> = self
            .links
            .iter()
            .filter(|link| link.block == number)
            .map(|link| link.range.clone())
            .collect();
        let mut text = StyledText::new(laid_out(&block.text))
            .with_highlights(highlights(block, &links, selected));
        let mut code_spans: Vec<Range<usize>> = block
            .spans
            .iter()
            .filter(|span| span.style == InlineStyle::Code)
            .map(|span| span.range.clone())
            .collect();
        if !code_spans.is_empty() {
            code_spans.sort_by_key(|range| range.start);
            let font = SharedString::from(MONO_FONT);
            let overrides = code_spans.into_iter().map(|range| (range, font.clone()));
            text = text.with_font_family_overrides(overrides);
        }
        let layout = text.layout().clone();
        let element = match &block.kind {
            // One step up for the headings that divide an answer; the ones
            // below them are told apart by their weight alone.
            BlockKind::Heading(level) => div()
                .flex_none()
                .font_weight(FontWeight::BOLD)
                .text_size(m(if *level <= 2 {
                    PROSE_HEADING
                } else {
                    PROSE_SIZE
                }))
                .when(number > 0, |heading| heading.pt(m(PAD_SMALL)))
                .child(text),
            BlockKind::Code { language } => {
                self.code_block(number, code, language.as_deref(), text, cx)
            }
            BlockKind::ListItem { depth } => div()
                .flex_none()
                .pl(m(INDENT * (*depth).min(DEEPEST_INDENT) as f32))
                .child(text),
            // A quote steps back behind a hairline: it is somebody else's
            // sentence inside the answer.
            BlockKind::Quote => div()
                .flex_none()
                .pl(m(PAD))
                .border_l_1()
                .border_color(rgb(LINE))
                .text_color(rgb(TEXT_MUTED))
                .child(text),
            // The cells of a table are literal: they stand in the
            // terminal's typeface, the names of the columns heavier.
            BlockKind::TableRow { header } => div()
                .flex_none()
                .font_family(MONO_FONT)
                .text_size(m(TEXT_SIZE))
                .line_height(m(TEXT_LINE))
                .when(*header, |row| row.font_weight(FontWeight::BOLD))
                .child(text),
            BlockKind::Paragraph | BlockKind::Rule => div().flex_none().child(text),
        };
        (Some(layout), element.into_any_element())
    }

    /// A code block: a rule with the language and the action that copies
    /// the block, the code in the terminal's typeface, and a rule under it.
    /// The code is never wrapped; a line too long for the room scrolls
    /// sideways, and the block stays as wide as the room.
    fn code_block(
        &self,
        number: usize,
        code: usize,
        language: Option<&str>,
        text: StyledText,
        cx: &Context<Self>,
    ) -> Div {
        let copied = self.copied == Some(number);
        let focused = self.cursor == Some(MarkdownStop::Copy(number));
        let label = if copied {
            t!("agent_panel.code_copied").into_owned()
        } else {
            t!("agent_panel.code_copy").into_owned()
        };
        // The name of the language is the agent's text, like the code: a
        // character that does not show has no place in it.
        let language: String = language
            .unwrap_or_default()
            .chars()
            .filter(|character| !mimir_proto::hidden::is_hidden(*character))
            .collect();
        let count = self.names.first_code + code;
        let copy_name = format!("{}{count}", self.names.copy);
        let code_name = format!("{}{count}", self.names.code);

        let action = div()
            .id(("markdown-copy", number))
            .debug_selector(move || copy_name)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |view, event: &MouseDownEvent, window, cx| {
                    // The press is the action's: no selection starts under
                    // it, and the keyboard stays where it is.
                    window.prevent_default();
                    cx.stop_propagation();
                    // The second click of a double click is no second wish.
                    if event.click_count <= 1 {
                        view.copy_block(number, cx);
                    }
                }),
            );
        let action = page::button_look(action, Tone::Plain, focused)
            .hover(|style| style.bg(rgb(SURFACE_RAISED)).text_color(rgb(TEXT)))
            // What was just done is as bright as text that is read.
            .when(copied, |action| action.text_color(rgb(TEXT)))
            .child(label);
        let name = (!language.is_empty()).then(|| {
            div()
                .min_w_0()
                .truncate()
                .text_size(m(TEXT_SMALL))
                .text_color(rgb(TEXT_FAINT))
                .child(language)
        });
        let head = div()
            .h(m(CODE_HEAD))
            .flex_none()
            .flex()
            .items_center()
            .gap(m(PAD))
            .children(name)
            .child(page::rule().flex_1().min_w(m(INDENT)))
            .child(action);
        let lines = div()
            .id(("markdown-code", number))
            .debug_selector(move || code_name)
            .flex_none()
            .overflow_x_scroll()
            // The wheel over a code block scrolls what the block is part
            // of; only a sideways gesture moves the code.
            .restrict_scroll_to_axis()
            .py(m(PAD_SMALL))
            .whitespace_nowrap()
            .child(text);
        div()
            .flex_none()
            .min_w_0()
            .font_family(MONO_FONT)
            .text_size(m(TEXT_SIZE))
            .line_height(m(TEXT_LINE))
            .child(head)
            .child(lines)
            .child(page::rule())
    }
}
