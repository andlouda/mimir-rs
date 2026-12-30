//! How a message is closed, wherever it stands (`docs/SPEC.md`, "Jede
//! Meldung lässt sich schließen"): the one control for it, the key, and what
//! was closed in this run.
//!
//! Closing hides a message and changes nothing it stands for. Its words are
//! kept until the vault is locked or the program ends, and the settings page
//! lists them. No file is written for that.

use gpui::{actions, div, prelude::*, rgb, App, Div, Global, MouseButton, MouseDownEvent, Window};
use gpui::{KeyBinding, Stateful};
use rust_i18n::t;

use crate::theme;

actions!(
    message,
    [
        /// Closes the message that is shown first.
        CloseMessage
    ]
);

/// The keys of [`CloseMessage`], as GPUI writes them.
pub const CLOSE_KEYS: &str = "ctrl-shift-j";

/// The binding of the key, for the whole window.
pub fn key(context: &'static str) -> KeyBinding {
    KeyBinding::new(CLOSE_KEYS, CloseMessage, Some(context))
}

/// What was closed in this run, the oldest first, each in full.
#[derive(Debug, Default)]
struct ClosedMessages(Vec<String>);

impl Global for ClosedMessages {}

/// Keeps the words of a message the user closed.
pub fn keep(words: String, cx: &mut App) {
    cx.default_global::<ClosedMessages>().0.push(words);
}

/// Forgets every one of them: the vault was locked, and what they say may name
/// hosts and profiles.
pub fn forget(cx: &mut App) {
    if !closed(cx).is_empty() {
        cx.default_global::<ClosedMessages>().0.clear();
    }
}

/// The messages closed in this run since the vault was last locked, the oldest
/// first.
pub fn closed(cx: &App) -> &[String] {
    cx.try_global::<ClosedMessages>()
        .map(|closed| closed.0.as_slice())
        .unwrap_or_default()
}

/// Has `changed` called whenever a message was closed.
pub fn observe<T: 'static>(
    cx: &mut gpui::Context<T>,
    changed: impl FnMut(&mut T, &mut gpui::Context<T>) + 'static,
) {
    cx.observe_global::<ClosedMessages>(changed).detach();
}

/// The control that closes a message: a button with its word, which keeps
/// its size however narrow the row is. A click leaves the keyboard where it
/// is and reaches nothing under the button; the second click of a double
/// click does not close the message that moved up.
pub fn control(
    selector: String,
    close: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let name = selector.clone();
    div()
        .id(selector)
        .debug_selector(move || name)
        .flex_none()
        .px(theme::m(theme::PAD))
        .border_1()
        .border_color(rgb(theme::LINE))
        .text_color(rgb(theme::TEXT))
        .whitespace_nowrap()
        .cursor_pointer()
        .hover(|style| style.bg(rgb(theme::SURFACE)))
        .on_mouse_down(MouseButton::Left, move |event, window, cx| {
            let _ = crate::triggers::notice_dismiss();
            window.prevent_default();
            cx.stop_propagation();
            if event.click_count <= 1 {
                close(event, window, cx);
            }
        })
        .child(t!("notice.close").into_owned())
}

/// The least room words have beside the control: a long word and a short one.
const ROOM_FOR_WORDS: f32 = 120.;

/// What is said, with its control at the end of the row and level with its
/// first line. The words take the room the control leaves, and wrap in it;
/// where that is less than [`ROOM_FOR_WORDS`] the control stands below them.
pub fn row(said: impl IntoElement, control: Stateful<Div>) -> Div {
    div()
        .w_full()
        .flex()
        .flex_wrap()
        .items_start()
        .gap(theme::m(theme::PAD))
        .child(
            div()
                .flex_1()
                .flex_basis(theme::m(ROOM_FOR_WORDS))
                .min_w_0()
                .child(said),
        )
        .child(control.ml_auto())
}
