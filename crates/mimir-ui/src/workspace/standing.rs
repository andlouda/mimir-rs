//! What the window says for as long as it runs because the data directory
//! does not open (`mimir_core::data_place`, `docs/SPEC.md`, "Ein
//! Datenverzeichnis, das sich nicht öffnen lässt").
//!
//! It is no notice like the others: the user cannot click it away, and it
//! comes back whenever nothing newer is to be said, because what it says
//! holds until the directory is mended and Mimir is started again. While
//! it stands every pane begins isolated: which pane the user had isolated
//! is kept in that directory and cannot be read, so the window assumes it
//! of each, and the user ends it in the window, pane by pane.

use gpui::Context;

use super::Workspace;

impl Workspace {
    /// The data directory does not open: `notice` says where it is, why,
    /// and what mends it. Called once, before the first pane is known.
    pub fn stand_on_unusable_data(&mut self, notice: String, cx: &mut Context<Self>) {
        self.data_unusable = Some(notice);
        cx.notify();
    }

    /// The standing notice, if there is one.
    pub fn standing_notice(&self) -> Option<&str> {
        self.data_unusable.as_deref()
    }
}
