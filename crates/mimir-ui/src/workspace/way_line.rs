//! The way through the jump hosts, in a pane that is on it (`docs/SPEC.md`,
//! "Ketten von Jump Hosts"): while the pane connects, each jump host may ask
//! something of its own there, and the line says where such a question comes
//! from. It stays where the connection was not made, and goes as soon as the
//! shell or the session of the pane is there. Nothing of it goes into the
//! terminal.

use gpui::{div, prelude::*, rgb, Div};
use mimir_proto::PaneId;

use super::Workspace;
use crate::theme;

impl Workspace {
    /// The words of the line; `None` for a pane that goes straight to its
    /// host, runs on this machine, or has arrived.
    pub fn way_words(&self, pane: PaneId) -> Option<String> {
        if self.kept.contains(&pane) || self.fresh_shells.contains(&pane) {
            return None;
        }
        self.route_of(pane)
    }

    /// The way of the profile of this pane, whether it stands or not.
    pub(super) fn route_of(&self, pane: PaneId) -> Option<String> {
        let id = self.pane_profiles.get(&pane)?;
        let profile = self.profiles.iter().find(|profile| profile.id == *id)?;
        crate::way::of_profile(profile)
    }

    pub(super) fn way_line(&self, pane: PaneId) -> Option<Div> {
        let words = self.way_words(pane)?;
        Some(
            div()
                .debug_selector(move || format!("pane-way-{pane}"))
                .flex_shrink_0()
                .px(theme::m(theme::PAD))
                .py(theme::m(theme::PAD_SMALL))
                .border_b_1()
                .border_color(rgb(theme::LINE))
                .text_color(rgb(theme::TEXT_MUTED))
                .font_family(theme::MONO_FONT)
                .text_size(theme::m(theme::TEXT_SMALL))
                .child(words),
        )
    }
}
