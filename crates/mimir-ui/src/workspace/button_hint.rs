//! What a button in the header of a pane says while the pointer rests on
//! it: what it does, in the words the list of the shortcuts has for the same
//! action, and for the pane with the keyboard the keys that do the same
//! (`docs/SPEC.md`, "Seiten statt Dialoge"; finding of the owner of 30
//! December 2026: the buttons were there, and nobody could tell what they
//! are).
//!
//! The buttons are signs made of lines, painted by the workspace over the
//! right end of a header; they are no elements, so they cannot carry a
//! tooltip of the kind a tag has (`crate::tags`). The words are painted the
//! same way: under the button, inside the pane, in a hairline on the raised
//! surface, like the words of a tag on hover. They take no pointer and no
//! key, change nothing, and are gone with the pointer.

use gpui::{
    fill, font, outline, point, px, rgb, size, App, BorderStyle, Bounds, Pixels, SharedString,
    TextAlign, TextRun, Window,
};
use rust_i18n::t;

use super::HeaderButton;
use crate::shortcuts;
use crate::theme;

/// The translation key of what a button does: that of the shortcut for the
/// same action, so that a button and its key are named by one text.
fn label(button: HeaderButton) -> &'static str {
    match button {
        HeaderButton::AgentPanel => "keys.toggle_agent_panel",
        HeaderButton::SplitRight => "keys.split_right",
        HeaderButton::SplitDown => "keys.split_down",
        HeaderButton::Zoom => "keys.zoom_pane",
        HeaderButton::Minimize => "keys.minimize_pane",
        HeaderButton::Close => "keys.close_pane",
    }
}

/// What a button does, and the keys that do the same for the pane with the
/// keyboard, as they are written for the user. No keys where the list of
/// the shortcuts has none for it.
pub fn words(button: HeaderButton) -> (String, Option<String>) {
    let label = label(button);
    let keys = shortcuts::all()
        .iter()
        .find(|shortcut| shortcut.label == label)
        .map(|shortcut| shortcuts::display(shortcut.keys));
    (t!(label).into_owned(), keys)
}

/// Paints the words of the button at `place` under it. `with_keys`: its
/// pane has the keyboard, so the keys do what the button does; for another
/// pane they would act elsewhere and are left out. `within` is the room of
/// the panes: the words never start left of it.
pub(super) fn paint(
    button: HeaderButton,
    with_keys: bool,
    place: Bounds<Pixels>,
    within: Bounds<Pixels>,
    scale: f32,
    window: &mut Window,
    cx: &mut App,
) {
    let (words, keys) = words(button);
    let keys = keys.filter(|_| with_keys);
    let font_size = px(theme::TEXT_SMALL * scale);
    let line_height = theme::raster(theme::TEXT_LINE, scale);
    let shape = |text: String, colour: u32, window: &mut Window| {
        let text = SharedString::from(text);
        let run = TextRun {
            len: text.len(),
            font: font(theme::MONO_FONT),
            color: rgb(colour).into(),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        window
            .text_system()
            .shape_line(text, font_size, &[run], None)
    };
    let words = shape(words, theme::TEXT, window);
    let keys = keys.map(|keys| shape(keys, theme::TEXT_MUTED, window));
    let pad = theme::raster(theme::PAD, scale);
    let between = theme::raster(2. * theme::PAD, scale);
    let keys_width = keys.as_ref().map_or(px(0.), |keys| between + keys.width);
    let width = pad + words.width + keys_width + pad;
    let height = line_height + theme::raster(theme::PAD_SMALL, scale);
    // Its right edge on the button's, as far as the room of the panes goes.
    let left = (place.right() - width).max(within.left());
    let frame = Bounds::new(point(left, place.bottom() + px(1.)), size(width, height));
    window.paint_quad(fill(frame, rgb(theme::SURFACE_RAISED)));
    window.paint_quad(outline(frame, rgb(theme::LINE), BorderStyle::Solid));
    let top = frame.top() + (height - line_height) / 2.;
    let start = point(frame.left() + pad, top);
    let _ = words.paint(start, line_height, TextAlign::Left, None, window, cx);
    if let Some(keys) = keys {
        let start = point(frame.right() - pad - keys.width, top);
        let _ = keys.paint(start, line_height, TextAlign::Left, None, window, cx);
    }
}
