//! Text a program on a host put into the clipboard (OSC 52), as the core
//! passed it on (docs/SPEC.md, "Kopieren").
//!
//! The core passes a write on only for a pane whose SSH profile allows it
//! and only for text that keeps the rules of `mimir_term::host_may_write`.
//! The window checks both again before it writes: the pane has to be one
//! of a profile that, as the core listed the profiles last, allows it, and
//! the text has to keep the rules. Anything else leaves the clipboard as it
//! was. Every write the window takes is said in the line at its bottom
//! edge, with the host, the number of characters and the place, never with
//! the text.
//!
//! There is no tool of the control interface for this: the user does not
//! trigger it, a program on the host does, and an AI client never sees
//! the event.

use gpui::{ClipboardItem, Context};
use mimir_proto::{ClipboardText, PaneId};
use mimir_term::host_may_write;
use rust_i18n::t;

use super::Workspace;

impl Workspace {
    /// Puts what a host wrote into the clipboard or, with `primary`, into
    /// the primary selection, if the profile of the pane allows it and the
    /// text keeps the rules; otherwise drops it.
    pub(super) fn host_wrote_clipboard(
        &mut self,
        pane: PaneId,
        primary: bool,
        text: ClipboardText,
        cx: &mut Context<Self>,
    ) {
        if !self.panes.contains_key(&pane) || !self.host_may_write_clipboard(pane) {
            return;
        }
        if !host_may_write(text.as_str()) {
            return;
        }
        let host = self.pane_hosts.get(&pane).cloned().unwrap_or_default();
        let count = text.as_str().chars().count();
        let item = ClipboardItem::new_string(text.into_string());
        // The user must see that a host changed what they will paste.
        let said = if primary {
            cx.write_to_primary(item);
            t!("notice.host_wrote_primary", host = host, count = count)
        } else {
            cx.write_to_clipboard(item);
            t!("notice.host_wrote_clipboard", host = host, count = count)
        };
        self.note = Some(said.into_owned());
        cx.notify();
    }

    /// Whether the profile of a pane allows its host to write to the
    /// clipboard, as the core listed the profiles last. A pane on this
    /// machine, or one whose profile is not known (yet), does not.
    fn host_may_write_clipboard(&self, pane: PaneId) -> bool {
        let Some(id) = self.pane_profiles.get(&pane) else {
            return false;
        };
        self.profiles
            .iter()
            .find(|profile| profile.id == *id)
            .is_some_and(|profile| profile.clipboard_write)
    }
}
