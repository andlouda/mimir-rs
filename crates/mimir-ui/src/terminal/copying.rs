//! What a copy leaves out, said and offered.
//!
//! A copy takes what the screen shows (docs/SPEC.md, "Kopiert und gelesen
//! wird, was zu sehen ist"): text a program conceals or writes in the
//! colour of what is behind it is a blank in the copy, and characters that
//! do not show are left out. That is never silent (finding TB-6 of the
//! review of 25 December 2026): the owner of the pane is told how many
//! cells a copy left out ([`TerminalViewEvent::CopyBlanked`]) and says so
//! in the line of notices, and the menu of the pane then offers the text
//! as it is. The pane is the user's: what is in it they can always have.

use gpui::{ClipboardItem, Context};
use mimir_term::without_box_frame;

use super::{TerminalView, TerminalViewEvent};

impl TerminalView {
    /// The selected text as it is copied (`TerminalView::selected_text`),
    /// for a copy that is being made now: the owner is told if cells of
    /// the selection hold something the copy does not.
    pub(super) fn selected_text_told(&mut self, cx: &mut Context<Self>) -> Option<String> {
        let (start, end) = self.selection?.range();
        let copied = self.terminal.copy_between(start, end);
        self.tell_blanked(copied.blanked, cx);
        Some(without_box_frame(&copied.text))
    }

    /// Tells the owner that a copy left out what this many cells hold.
    pub(super) fn tell_blanked(&mut self, blanked: usize, cx: &mut Context<Self>) {
        if blanked > 0 {
            cx.emit(TerminalViewEvent::CopyBlanked(blanked));
        }
    }

    /// How many cells of the selection hold something a copy leaves out.
    pub(super) fn selection_blanked(&self) -> usize {
        self.selection.map_or(0, |selection| {
            let (start, end) = selection.range();
            self.terminal.copy_between(start, end).blanked
        })
    }

    /// "Copy raw": the selection with everything its cells hold, seen or
    /// not, and with the frame of a box around it if there is one.
    pub(super) fn copy_raw(&mut self, cx: &mut Context<Self>) {
        let Some(selection) = self.selection else {
            return;
        };
        let (start, end) = selection.range();
        let text = self.terminal.raw_text_between(start, end);
        if !text.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }
}
