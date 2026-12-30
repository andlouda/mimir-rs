//! The section about what panes run in (`docs/SPEC.md`, "Laufzeit eines
//! Panes"): the choice for new panes, what really holds here, every open pane
//! without a box with the reason, and what a box does not hold. The words are
//! `crate::runtime_view`'s.

use mimir_proto::PaneRuntime;

use super::*;
use crate::runtime_view::{always, replaceable, RuntimeState};

/// What the section shows, as the owner of the page said it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Shown {
    state: RuntimeState,
    /// A display is there whose server also listens past a box.
    display: bool,
}

impl SettingsPage {
    /// Says what the core said of the panes and what they run in. Until then
    /// the section is not there.
    pub fn set_runtimes(&mut self, state: RuntimeState, display: bool, cx: &mut Context<Self>) {
        let shown = Some(Shown { state, display });
        if self.runtimes != shown {
            self.runtimes = shown;
            cx.notify();
        }
    }

    /// What the section shows, for its owner and for tests.
    pub fn runtimes(&self) -> Option<&RuntimeState> {
        self.runtimes.as_ref().map(|shown| &shown.state)
    }

    /// The rows of the section; none while nothing is known.
    pub(super) fn runtime_rows(&self, window: &Window, cx: &mut Context<Self>) -> Vec<Div> {
        let Some(Shown { state, display }) = &self.runtimes else {
            return Vec::new();
        };
        let title = page::section(t!("runtime.title").into_owned())
            .debug_selector(|| "settings-runtime".into());
        let [boxed, plain, open] = &self.runtime_focus;
        let choice = [
            (
                "box",
                t!("runtime.box"),
                state.set == PaneRuntime::Box,
                SettingsPageEvent::PaneRuntimeChosen(PaneRuntime::Box),
                boxed,
            ),
            (
                "plain",
                t!("runtime.plain"),
                state.set == PaneRuntime::Plain,
                SettingsPageEvent::PaneRuntimeChosen(PaneRuntime::Plain),
                plain,
            ),
            // The one way to a pane without a box while the others have one:
            // the user's own click.
            (
                "open-plain",
                t!("runtime.open_plain"),
                false,
                SettingsPageEvent::PaneWithoutBoxRequested,
                open,
            ),
        ];
        let buttons: Vec<_> = choice
            .into_iter()
            .map(|(name, label, chosen, event, focus)| {
                let button = div()
                    .id(SharedString::from(format!("settings-runtime-{name}")))
                    .debug_selector(move || format!("settings-runtime-{name}"))
                    .track_focus(focus)
                    // The keys of a button on this page: Enter and space.
                    .key_context(COPY_CONTEXT)
                    .on_action(cx.listener(move |_, _: &Press, _, cx| cx.emit(event)))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |_, _, _, cx| cx.emit(event)),
                    );
                let tone = if chosen { Tone::Primary } else { Tone::Plain };
                page::button_look(button, tone, focus.is_focused(window))
                    .hover(|style| style.bg(rgb(SURFACE_RAISED)).text_color(rgb(TEXT)))
                    .child(label.into_owned())
            })
            .collect();
        let buttons = div()
            .flex()
            .flex_wrap()
            .gap(m(PAD_SMALL))
            .py(m(PAD_SMALL))
            .children(buttons);
        let mut rows = vec![title, page::note(state.holds()), buttons];
        for (index, line) in state.without_box().into_iter().enumerate() {
            let line = div().text_color(rgb(TEXT)).child(line);
            rows.push(line.debug_selector(move || format!("settings-runtime-pane-{index}")));
        }
        let below = always(*display)
            .into_iter()
            .chain([replaceable(&self.info.replaceable, &self.info.loose)]);
        rows.extend(below.map(|line| page::note(line).mt(m(PAD_SMALL))));
        rows.into_iter()
            .map(|row| row.max_w(m(READING_WIDTH)))
            .collect()
    }
}
