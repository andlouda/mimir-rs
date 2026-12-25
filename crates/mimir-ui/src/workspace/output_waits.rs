//! The word in the header of a pane while output waits that is not in its
//! grid yet (docs/SPEC.md, "Derselbe Stand oder ein Wort darüber"). The
//! grid of the window is fed in slices, so in a flood, or with output that
//! costs far more than its bytes, the picture is behind what the program
//! wrote. Mimir says so where the user looks: what is seen then is not
//! what a client reads or the core judges at this moment.

use gpui::{div, prelude::*, rgb, Div};
use rust_i18n::t;

use crate::theme;

/// The note for the header of the pane `id`: faint and small, like the
/// one about the mouse.
pub(super) fn mark(id: impl std::fmt::Display + 'static) -> Div {
    div()
        .debug_selector(move || format!("pane-waits-{id}"))
        .min_w_0()
        .ml(theme::m(theme::PAD))
        .truncate()
        .text_size(theme::m(theme::TEXT_SMALL))
        .text_color(rgb(theme::TEXT_FAINT))
        .child(t!("pane.output_waits").into_owned())
}
