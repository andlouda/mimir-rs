//! Mimir's own words in a pane whose connection to its host was not made
//! (`docs/SPEC.md`, "SSH und Persistenz", "Wenn die Verbindung nicht
//! zustande kommt").
//!
//! The core says why ([`mimir_proto::Event::PaneUnreached`]) right before
//! the pane ends; the pane stays, and a line between its header and its
//! terminal says what happened and what to do. `ssh`'s own words stay in
//! the terminal below, as they were. The line offers nothing to click:
//! refusing a changed host key is the only built-in action. Nothing of it
//! goes into the terminal, so a client that reads the pane reads what it
//! read before.

use gpui::{div, prelude::*, relative, rgb, Div, FontWeight, Stateful};
use mimir_proto::PaneId;

use super::Workspace;
use crate::connect_failure::{words, ConnectFailureWords};
use crate::theme;

impl Workspace {
    /// The words for a pane whose connection was not made, in the language
    /// of the interface.
    fn unreached_said(&self, pane: PaneId) -> Option<ConnectFailureWords> {
        let failure = self.unreached.get(&pane)?;
        Some(words(failure, &rust_i18n::locale()))
    }

    /// The lines the pane shows about a connection that was not made, in
    /// order; `None` where it shows none. For tests and the test interface.
    pub fn unreached_words(&self, pane: PaneId) -> Option<Vec<String>> {
        self.unreached_said(pane).map(|said| said.lines())
    }

    /// The line in the pane, if its connection was not made.
    pub(super) fn unreached_line(&self, pane: PaneId) -> Option<Stateful<Div>> {
        let said = self.unreached_said(pane)?;
        // The fingerprint stands on its own, in the letters of the
        // terminal, so that it can be compared character by character.
        let fingerprint = said.fingerprint.map(|fingerprint| {
            div()
                .debug_selector(move || format!("pane-unreached-fingerprint-{pane}"))
                .font_family(theme::MONO_FONT)
                .child(fingerprint)
        });
        Some(
            div()
                .id(("pane-unreached", pane.0 as usize))
                .debug_selector(move || format!("pane-unreached-{pane}"))
                .flex_shrink_0()
                // In a small pane the words take at most half of it and
                // scroll, so that ssh's own words stay in view below.
                .max_h(relative(0.5))
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .px(theme::m(theme::PAD))
                .py(theme::m(theme::PAD_SMALL))
                .border_b_1()
                .border_color(rgb(theme::FAILED))
                .bg(rgb(theme::FAILED_SURFACE))
                .text_color(rgb(theme::TEXT))
                .font_family(theme::PROSE_FONT)
                .text_size(theme::m(theme::PROSE_SIZE))
                .line_height(theme::m(theme::PROSE_LINE))
                .child(div().font_weight(FontWeight::BOLD).child(said.what))
                .children(said.allowed.map(|allowed| div().child(allowed)))
                .children(fingerprint)
                .child(div().child(said.todo))
                .child(div().text_color(rgb(theme::TEXT_MUTED)).child(said.below)),
        )
    }
}
