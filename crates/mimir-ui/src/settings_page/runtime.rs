//! The section about what panes run in (`docs/SPEC.md`, "Laufzeit eines
//! Panes"): the choice for new panes, what really holds here, every open pane
//! without a box with the reason, and what a box does not hold. The words are
//! `crate::runtime_view`'s.

use mimir_proto::PaneRuntime;

use super::*;
use crate::runtime_view::{always_in_parts, replaceable, RuntimeState};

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

    /// How the section stands, for its head and for the list of the
    /// sections: in place where new panes get a box and no open pane runs
    /// without one; to be looked at otherwise. Nothing until the core said
    /// what holds.
    pub(super) fn runtime_stands(&self) -> Option<(Status, String)> {
        let Shown { state, .. } = self.runtimes.as_ref()?;
        let mut panes = state.panes.iter();
        let all_boxed = !panes.any(|one| one.runtime == PaneRuntime::Plain);
        Some(match (state.set, state.no_box) {
            (PaneRuntime::Box, None) if all_boxed => (Status::On, t!("runtime.box").into_owned()),
            // A box is set and this machine makes none, the last one could
            // not be made, or an open pane has none: the rows say which, and
            // the head says to look.
            (PaneRuntime::Box, _) => page_parts::head_standing(Status::Risky),
            (PaneRuntime::Plain, _) => (Status::Risky, t!("runtime.plain").into_owned()),
        })
    }

    /// The rows of the section; none while nothing is known.
    pub(super) fn runtime_rows(&self, window: &Window, cx: &mut Context<Self>) -> Vec<Div> {
        let Some(Shown { state, display }) = &self.runtimes else {
            return Vec::new();
        };
        let stands = self.runtime_stands();
        let title = page_parts::section_head(t!("runtime.title").into_owned(), stands)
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
        // The section was thirty lines of prose under three buttons. Each
        // part has its name on a hairline now, in the order it had: what new
        // panes get, which open panes have no box, and what holds whatever
        // is set. The names run across the content like the head; what
        // stands under them keeps to the width a line reads well.
        let name = |key: &str| page_parts::group(t!(key).into_owned());
        let said = |line: String| page::note(line).mt(m(PAD_SMALL)).max_w(m(READING_WIDTH));
        let mut rows = vec![
            title,
            // The first name stands right under the head.
            name("runtime.group_new").mt(m(0.)),
            said(state.holds()),
            buttons,
            name("runtime.group_open"),
        ];
        for (index, line) in state.without_box().into_iter().enumerate() {
            let line = div()
                .mt(m(PAD_SMALL))
                .max_w(m(READING_WIDTH))
                .text_color(rgb(TEXT))
                .child(line);
            rows.push(line.debug_selector(move || format!("settings-runtime-pane-{index}")));
        }
        let always = always_in_parts(*display);
        rows.push(name("runtime.group_differs"));
        rows.push(said(always.differs));
        rows.push(name("runtime.group_ends"));
        rows.push(said(always.ends));
        rows.push(name("runtime.group_not_held"));
        rows.extend(always.not_held.into_iter().map(said));
        rows.push(name("runtime.group_programs"));
        rows.push(said(replaceable(&self.info.replaceable, &self.info.loose)));
        rows
    }
}
