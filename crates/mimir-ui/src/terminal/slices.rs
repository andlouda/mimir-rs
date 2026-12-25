//! Feeding the grid of a pane in slices.
//!
//! The window keeps a grid of its own for every pane and feeds it on the
//! thread that draws and takes the keys. Fed in one go, a flood, or output
//! that costs far more than its bytes, stops the whole window, the way to
//! close the pane included (docs/SPEC.md, "Was Ausgabe kosten darf";
//! finding T-4 of the audit of the terminal of 24 December 2026). So the
//! grid takes one slice of work at once (`mimir_term::Backlog`), and what
//! is left follows slice by slice, with a rest in between for everything
//! else.
//!
//! That makes the grid of the window lag behind what the window was told.
//! Three things keep the lag from doing harm (findings TB-2 and TB-8 of
//! the review of 25 December 2026):
//!
//! - Whoever decides by this grid on behalf of somebody who does not look
//!   at it (the core's question for the line at the cursor before Enter,
//!   for the paste marks, for the alternate screen; the last output for a
//!   client) asks [`TerminalView::settled`], which feeds everything that
//!   waits first. What the user does by hand goes by the grid as it is
//!   painted: that is the picture the user sees.
//! - The owner is told while output waits ([`TerminalViewEvent::OutputWaits`])
//!   and says so in the header of the pane.
//! - Nothing is ever fed in one go to catch up. While more than
//!   `MAX_BACKLOG` waits, the owner is asked to hold the output of this
//!   pane back at its source ([`TerminalViewEvent::HoldOutput`]), and to
//!   let it flow again once little waits. A new size takes its turn among
//!   the output.

use std::time::Duration;

use gpui::Context;
use mimir_term::{Mark, Terminal};

use super::{TerminalView, TerminalViewEvent};

/// How long the window does other things between two slices: draw, take
/// keys, close a pane.
const SLICE_REST: Duration = Duration::from_millis(4);

/// What the owner of a pane was told about the output that waits for it.
#[derive(Debug, Default)]
pub(super) struct Told {
    /// That output waits.
    waits: bool,
    /// That the output is to be held back at its source.
    hold: bool,
}

impl TerminalView {
    /// Takes output of the program: one slice of it into the grid now,
    /// the rest by and by.
    pub(super) fn feed_in_slices(&mut self, bytes: &[u8], cx: &mut Context<Self>) {
        self.backlog.push(bytes);
        // Asked again with every piece that still comes: a hold ends by
        // itself after a while, for the case that who asked is gone.
        if self.backlog.is_over_limit() {
            self.told.hold = true;
            cx.emit(TerminalViewEvent::HoldOutput(true));
        }
        self.work_on_what_waits(cx);
    }

    /// Takes what the core says about the output at this place of it
    /// (`Event::Mark`). It stands in line behind the output that came
    /// before it, so the grid of the window meets it where the grid of
    /// the core did.
    pub fn mark(&mut self, mark: Mark, cx: &mut Context<Self>) {
        self.backlog.push_mark(mark);
        self.work_on_what_waits(cx);
        cx.notify();
    }

    /// Takes a new size of the grid. It stands in line behind the output
    /// that was written for the old size.
    pub(super) fn size_in_its_turn(&mut self, columns: u16, rows: u16, cx: &mut Context<Self>) {
        self.backlog.push_size(columns.into(), rows.into());
        self.work_on_what_waits(cx);
    }

    /// One slice now; the rest by and by.
    fn work_on_what_waits(&mut self, cx: &mut Context<Self>) {
        self.work_a_slice(cx);
        if self.backlog.is_empty() || self.feeding {
            return;
        }
        self.feeding = true;
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(SLICE_REST).await;
            let more = this
                .update(cx, |this, cx| {
                    this.work_a_slice(cx);
                    this.feeding = !this.backlog.is_empty();
                    cx.notify();
                    this.feeding
                })
                .unwrap_or(false);
            if !more {
                break;
            }
        })
        .detach();
    }

    /// Feeds the grid one slice and tells the owner what changed for it.
    fn work_a_slice(&mut self, cx: &mut Context<Self>) {
        let size = self.grid_size();
        self.backlog.work(&mut self.terminal);
        if self.grid_size() != size {
            // A new size took its turn: the cells of a selection are
            // others now.
            self.selection = None;
        }
        // Output may have changed the link under the resting pointer.
        self.note_pointed_link(cx);
        self.tell_owner(cx);
    }

    /// Tells the owner whether output waits, and when output that was held
    /// back may flow again.
    fn tell_owner(&mut self, cx: &mut Context<Self>) {
        let waits = !self.backlog.is_empty();
        if waits != self.told.waits {
            self.told.waits = waits;
            cx.emit(TerminalViewEvent::OutputWaits(waits));
        }
        if self.told.hold && self.backlog.may_be_released() {
            self.told.hold = false;
            cx.emit(TerminalViewEvent::HoldOutput(false));
        }
    }

    /// The grid with everything in it that the window was told: for a
    /// decision that somebody makes by this grid without looking at it. A
    /// grid with output waiting shows a picture of the past, and a program
    /// can choose which (finding TB-2: the line at the cursor that the
    /// core judged before a client's Enter was read from it).
    ///
    /// This is as much work as waits. The owner holds the output back
    /// above `MAX_BACKLOG`, so it is bounded; it is the price of deciding
    /// by the right line.
    pub fn settled(&mut self, cx: &mut Context<Self>) -> &Terminal {
        self.feed_what_waits(cx);
        &self.terminal
    }

    /// Feeds the grid everything that waits.
    pub(super) fn feed_what_waits(&mut self, cx: &mut Context<Self>) {
        if self.backlog.is_empty() {
            return;
        }
        let size = self.grid_size();
        self.backlog.finish(&mut self.terminal);
        if self.grid_size() != size {
            self.selection = None;
        }
        self.tell_owner(cx);
        cx.notify();
    }

    fn grid_size(&self) -> (usize, usize) {
        (self.terminal.columns(), self.terminal.screen_lines())
    }

    /// Whether output waits that is not in the grid yet.
    pub fn output_waits(&self) -> bool {
        !self.backlog.is_empty()
    }
}
