//! What stands in the band of the page "Settings" beside its name: the text
//! size, one button for each step, and the way back to the panes; and the
//! button that opens and closes the whole list of what Mimir is built from,
//! which stands in the content. The band is the head of a page
//! ([`crate::page::band`]): it does not scroll, and it is as high as the
//! header of a pane.

use super::*;

impl SettingsPage {
    /// The text size in the band: its name and a button for each step. The
    /// chosen one is filled and has a bar under its number.
    pub(super) fn text_size_choice(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let focused = self.size_focus.is_focused(window);
        let mut choice = div()
            .debug_selector(|| "settings-text-size".into())
            .track_focus(&self.size_focus)
            .key_context(SIZE_CONTEXT)
            .on_action(cx.listener(Self::smaller))
            .on_action(cx.listener(Self::larger))
            // The name takes a line of its own where the band is too narrow.
            .max_w_full()
            .flex()
            .flex_wrap()
            .justify_end()
            .items_center()
            // The sizes are neighbours like any two controls.
            .gap(m(CONTROL_GAP))
            .child(
                div()
                    .flex_none()
                    .mr(m(PAD_SMALL))
                    .whitespace_nowrap()
                    .text_color(rgb(TEXT_MUTED))
                    .child(t!("settings.text_size").into_owned()),
            );
        for size in TextSize::STEPS {
            let pixels = size.pixels();
            let chosen = size == self.text_size;
            // A press gives the keyboard to the buttons as well: from there
            // the arrow keys go on.
            let button = div()
                .id(("settings-text-size", usize::from(pixels)))
                .debug_selector(move || format!("settings-text-size-{pixels}"))
                .relative()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, _, cx| this.choose_text_size(size, cx)),
                );
            let tone = if chosen { Tone::Primary } else { Tone::Plain };
            let button = page::button_look(button, tone, focused && chosen)
                .hover(|style| style.bg(rgb(SURFACE_RAISED)).text_color(rgb(TEXT)))
                .child(pixels.to_string())
                .when(chosen, |button| button.child(chosen_bar()));
            choice = choice.child(button);
        }
        choice
    }

    /// The button that opens the whole list, or closes it. The keyboard is
    /// on the page and never on the button; Escape closes the list.
    pub(super) fn built_from_button(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let open = self.built_from_open;
        let label = if open {
            t!("settings.built_from_close").into_owned()
        } else {
            let count = crate::built_from::parts().len();
            t!("settings.built_from_open", count = count).into_owned()
        };
        let button = div()
            .id("settings-built-from-toggle")
            .debug_selector(|| "settings-built-from-toggle".into())
            .hover(|style| style.bg(rgb(SURFACE_RAISED)).text_color(rgb(TEXT)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| this.show_built_from(!open, cx)),
            )
            .child(label);
        page::button_look(button, Tone::Plain, false)
    }

    /// The way back to the panes, the last thing in the band.
    pub(super) fn back(cx: &mut Context<Self>) -> Stateful<Div> {
        // The id lets the button repaint when the pointer comes or goes.
        let back = div()
            .id("settings-back")
            .debug_selector(|| "settings-back".into())
            .hover(|style| style.bg(rgb(SURFACE_RAISED)).text_color(rgb(TEXT)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|_, _, window, cx| {
                    // Where the keyboard goes from here is up to the owner;
                    // it does not stop at the page on the way.
                    window.prevent_default();
                    cx.emit(SettingsPageEvent::Closed);
                }),
            )
            .child(t!("settings.back").into_owned());
        // The keyboard is on the page and never on the button: Escape is
        // its key. So its frame is always the quiet one.
        page::button_look(back, Tone::Plain, false)
    }
}

/// The mark of the chosen text size: a bar under its number, inside its
/// frame, in the colour of text.
fn chosen_bar() -> Div {
    div()
        .debug_selector(|| "settings-text-size-chosen".into())
        .absolute()
        .left(m(PAD_SMALL))
        .right(m(PAD_SMALL))
        .bottom(m(CHOSEN_BAR))
        .h(m(CHOSEN_BAR))
        .bg(rgb(TEXT))
}
