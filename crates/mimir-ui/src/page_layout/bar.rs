//! The bar under the band of a page whose list of sections has no room
//! beside the content: which section is read, the way to its neighbours,
//! and what the marks of the page mean ([`crate::page_layout`]).

use super::*;

/// The bar under the band where the list has no room: which section is
/// read, which of how many it is, and the way to its neighbours.
pub fn section_bar<P: LaidOut>(
    name: &'static str,
    layout: &PageLayout,
    cx: &mut Context<P>,
) -> Div {
    let current = layout.current();
    let count = layout.sections.len();
    let title = layout
        .sections
        .get(current)
        .map(|section| section.title.clone())
        .unwrap_or_default();
    // The mark of the section that is read, before its name.
    let status = layout
        .sections
        .get(current)
        .and_then(|section| section.status)
        .map(|status| page_parts::mark(status).debug_selector(move || format!("{name}-mark")));
    let way = |forward: bool, part: &'static str, words: String| {
        let selector = SharedString::from(format!("{name}-{part}"));
        let found = selector.clone();
        let button = div()
            .id(selector)
            .debug_selector(move || found.to_string())
            .hover(|style| style.bg(rgb(SURFACE_RAISED)).text_color(rgb(TEXT)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |page: &mut P, _: &MouseDownEvent, window, cx| {
                    // Else the click itself gives the keyboard away after.
                    window.prevent_default();
                    go(page, |layout| layout.step_section(forward), window, cx);
                }),
            )
            .child(words);
        page::button_look(button, Tone::Plain, false)
    };
    let previous = way(false, "previous", t!("page.previous").into_owned());
    let next = way(true, "next", t!("page.next").into_owned());
    // Where the page shows marks, the bar says what they mean, on a line of
    // its own: here there is no list to say it under.
    let used = layout.marks_used();
    let legend = (!used.is_empty()).then(|| {
        page_parts::legend_line(&used).debug_selector(move || format!("{name}-legend"))
    });
    let place = t!("page.section_of", at = current + 1, count = count).into_owned();
    div()
        .debug_selector(move || name.into())
        .relative()
        .flex_none()
        .w_full()
        .px(m(PAD))
        .py(m(PAD_SMALL))
        .flex()
        .flex_wrap()
        .items_center()
        .justify_end()
        .gap_x(m(PAD))
        .gap_y(m(PAD_SMALL))
        .children(status)
        .child(
            div()
                .debug_selector(move || format!("{name}-names-{current}"))
                // The name takes a line of its own before it is cut.
                .flex_grow(1.)
                .flex_shrink(1.)
                .flex_basis(m(SECTION_NAME_MIN))
                .min_w_0()
                .truncate()
                .text_color(rgb(TEXT))
                .child(title),
        )
        .child(
            div()
                .flex_none()
                .whitespace_nowrap()
                .text_size(m(TEXT_SMALL))
                .text_color(rgb(TEXT_FAINT))
                .child(place),
        )
        .child(previous)
        .child(next)
        .children(legend)
        .child(
            div()
                .absolute()
                .left_0()
                .right_0()
                .bottom_0()
                .h(px(GAP))
                .bg(rgb(LINE)),
        )
}
