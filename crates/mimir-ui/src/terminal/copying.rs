//! What a copy leaves out, said and offered.
//!
//! A copy takes what the screen shows (docs/SPEC.md, "Kopiert und gelesen
//! wird, was zu sehen ist"): text a program conceals or writes in the
//! colour of what is behind it is a blank in the copy, and characters that
//! do not show are left out; and the frame of a whole box goes. That is
//! never silent (finding TB-6 of the review of 25 December 2026, TB2-10
//! of the second): the owner of the pane is told what a copy left out
//! ([`TerminalViewEvent::CopyLeftOut`]) and says so in the line of
//! notices, and the menu of the pane then offers the text as it is. The
//! pane is the user's: what is in it they can always have.

use gpui::{ClipboardItem, Context};
use mimir_term::without_box_frame;

use super::{TerminalView, TerminalViewEvent};

impl TerminalView {
    /// The selected text as it is copied (`TerminalView::selected_text`),
    /// for a copy that is being made now: the owner is told if the copy
    /// leaves something of the selection out.
    pub(super) fn selected_text_told(&mut self, cx: &mut Context<Self>) -> Option<String> {
        let (text, blanked, frame) = self.selection_as_copied()?;
        self.tell_left_out(blanked, frame, cx);
        Some(text)
    }

    /// Tells the owner that a copy left out what this many cells hold, or
    /// the frame of a box.
    pub(super) fn tell_left_out(&mut self, blanked: usize, frame: bool, cx: &mut Context<Self>) {
        if blanked > 0 || frame {
            cx.emit(TerminalViewEvent::CopyLeftOut { blanked, frame });
        }
    }

    /// Whether a copy of the selection would leave something out: then
    /// the menu offers the raw text.
    pub(super) fn copy_leaves_out(&self) -> bool {
        self.selection_as_copied()
            .is_some_and(|(_, blanked, frame)| blanked > 0 || frame)
    }

    /// The selection as it is copied, how many of its cells hold something
    /// the copy does not, and whether the frame of a box was taken off.
    fn selection_as_copied(&self) -> Option<(String, usize, bool)> {
        let (start, end) = self.selection?.range();
        let copied = self.terminal.copy_between(start, end);
        let text = without_box_frame(&copied.text);
        let frame = text != copied.text;
        Some((text, copied.blanked, frame))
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
