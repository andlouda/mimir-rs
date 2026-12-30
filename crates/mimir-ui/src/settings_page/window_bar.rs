//! The section about the bar of the window (`docs/SPEC.md`, "Fensterleiste
//! und Tabs der Agenten"): who draws it, the choice, what holds right now
//! and why, and what Mimir's own bar costs where it costs something. The
//! deciding is `crate::window_bar`'s; this is what the page says of it.

use super::*;
use crate::window_bar::{Holds, WindowBar};

/// What the section shows, as the owner of the page said it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Shown {
    /// What the user chose.
    pub choice: WindowBar,
    /// Whose the bar is right now, and why.
    pub holds: Holds,
    /// The window is drawn in software on Wayland: there a window with
    /// Mimir's own bar paints its whole ground at every key press.
    pub software_on_wayland: bool,
}

impl SettingsPage {
    /// Says who draws the bar of the window and why. Until then the section
    /// is not there.
    pub fn set_window_bar(&mut self, shown: Shown, cx: &mut Context<Self>) {
        if self.window_bar != Some(shown) {
            self.window_bar = Some(shown);
            cx.notify();
        }
    }

    /// What the section shows, for its owner and for tests.
    pub fn window_bar(&self) -> Option<Shown> {
        self.window_bar
    }

    /// How the section stands, for its head and for the list of the
    /// sections: in place where Mimir draws the bar; off where the system
    /// does because that was chosen or costs nothing to leave; missing
    /// where Mimir asked for its own and the system insists on its.
    /// Nothing until the owner said what holds.
    pub(super) fn window_bar_stands(&self) -> Option<(Status, String)> {
        let shown = self.window_bar?;
        Some(match shown.holds {
            Holds::Own | Holds::OwnForWantOfOne => {
                (Status::On, t!("window_bar.stands_own").into_owned())
            }
            Holds::SystemChosen | Holds::SystemForSpeed => {
                (Status::Off, t!("window_bar.stands_system").into_owned())
            }
            Holds::SystemInsists => (
                Status::Missing,
                t!("window_bar.stands_system").into_owned(),
            ),
        })
    }

    /// The rows of the section; none while nothing is known.
    pub(super) fn window_bar_rows(&self, window: &Window, cx: &mut Context<Self>) -> Vec<Div> {
        let Some(shown) = self.window_bar else {
            return Vec::new();
        };
        let title =
            page_parts::section_head(t!("window_bar.title").into_owned(), self.window_bar_stands())
                .debug_selector(|| "settings-window-bar".into());
        let about = page_parts::purpose(t!("window_bar.about").into_owned());
        let holds = match shown.holds {
            Holds::Own => t!("window_bar.holds_own"),
            Holds::SystemChosen => t!("window_bar.holds_system_chosen"),
            Holds::SystemForSpeed => t!("window_bar.holds_system_for_speed"),
            Holds::SystemInsists => t!("window_bar.holds_system_insists"),
            Holds::OwnForWantOfOne => t!("window_bar.holds_own_for_want"),
        };
        let holds = page_parts::lead(holds.into_owned())
            .debug_selector(|| "settings-window-bar-holds".into());
        let buttons: Vec<_> = WindowBar::ALL
            .into_iter()
            .zip(&self.window_bar_focus)
            .map(|(choice, focus)| {
                let (name, label) = match choice {
                    WindowBar::Auto => ("auto", t!("window_bar.choice_auto")),
                    WindowBar::Mimir => ("mimir", t!("window_bar.choice_mimir")),
                    WindowBar::System => ("system", t!("window_bar.choice_system")),
                };
                let event = SettingsPageEvent::WindowBarChosen(choice);
                let button = div()
                    .id(SharedString::from(format!("settings-window-bar-{name}")))
                    .debug_selector(move || format!("settings-window-bar-{name}"))
                    .track_focus(focus)
                    // The keys of a button on this page: Enter and space.
                    .key_context(COPY_CONTEXT)
                    .on_action(cx.listener(move |_, _: &Press, _, cx| cx.emit(event)))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |_, _, _, cx| cx.emit(event)),
                    );
                let tone = if choice == shown.choice {
                    Tone::Primary
                } else {
                    Tone::Plain
                };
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
        let mut rows = vec![holds, buttons];
        // What the choices mean, each in a sentence; and what Mimir's own
        // bar costs in this window, where it costs something.
        rows.push(page::note(t!("window_bar.choices").into_owned()).mt(m(PAD_SMALL)));
        if shown.software_on_wayland {
            rows.push(
                page::note(t!("window_bar.cost").into_owned())
                    .mt(m(PAD_SMALL))
                    .debug_selector(|| "settings-window-bar-cost".into()),
            );
        }
        rows.push(page::note(t!("window_bar.kept").into_owned()).mt(m(PAD_SMALL)));
        // The head runs across the content like every head; what stands
        // under it keeps to the width a line reads well.
        let rows = rows.into_iter().map(|row| row.max_w(m(READING_WIDTH)));
        [title, about].into_iter().chain(rows).collect()
    }
}
