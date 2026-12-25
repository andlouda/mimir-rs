//! Opened is what was seen: a click opens a link only if a program has not
//! just changed it under the resting pointer (docs/SPEC.md, "Geöffnet
//! wird, was zu sehen ist"; finding T-7 of the audit of the terminal of 24
//! December 2026).
//!
//! While the keys that choose a link are held, the pane underlines the
//! link under the pointer and shows where it leads. The link is found anew
//! for every picture, and for a click it was found anew once more. A
//! program can know that the pointer rests on its words (it is told the
//! movements of the mouse) and write another target into the same cells,
//! or flip between two: the user reads one target and the click opens the
//! other.
//!
//! So the pane remembers the link it found under the resting pointer and
//! when output last changed it there. A click within [`LINK_REST`] of
//! such a change opens nothing. What the user changes (the pointer moves,
//! the keys go down, the remote becomes known) is no such change: the
//! user looks at what is there from then on.

use std::time::{Duration, Instant};

use gpui::{Context, Modifiers, Pixels, Point};
use mimir_term::Link;

use super::TerminalView;

/// How long a link has to stand unchanged under the resting pointer before
/// a click opens it, once output has changed it there: long enough to
/// read the line that says where it leads again.
pub const LINK_REST: Duration = Duration::from_millis(300);

/// The link under the resting pointer as it was found last.
#[derive(Debug, Default)]
pub(super) struct Rested {
    /// Where the pointer rested and which keys were held then.
    pointer: Option<(Point<Pixels>, Modifiers)>,
    link: Option<Link>,
    /// When output last changed the link there.
    changed: Option<Instant>,
}

impl TerminalView {
    /// Looks at the link under the resting pointer after output may have
    /// changed it: called for every slice of output, and before a click.
    pub(super) fn note_pointed_link(&mut self, cx: &mut Context<Self>) {
        let link = self.pointed_link();
        if self.rested.pointer != self.link_pointer {
            // The user moved the pointer or the keys.
            self.look_at_link_anew();
        } else if link != self.rested.link {
            self.rested.link = link;
            self.rested.changed = Some(cx.background_executor().now());
        }
    }

    /// The user changed what is under the pointer, or where the pointer
    /// is: what is there now is what they look at.
    pub(super) fn look_at_link_anew(&mut self) {
        self.rested = Rested {
            pointer: self.link_pointer,
            link: self.pointed_link(),
            changed: None,
        };
    }

    /// Whether a click may open the link under the pointer now: not if
    /// output changed it under the resting pointer a moment ago.
    pub(super) fn link_stood(&mut self, cx: &mut Context<Self>) -> bool {
        self.note_pointed_link(cx);
        let now = cx.background_executor().now();
        match (self.rested.pointer, self.rested.changed) {
            (Some(_), Some(changed)) => now.saturating_duration_since(changed) >= LINK_REST,
            _ => true,
        }
    }
}
