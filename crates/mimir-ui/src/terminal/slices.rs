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

use std::time::Duration;

use gpui::Context;
use mimir_term::Mark;

use super::TerminalView;

/// How long the window does other things between two slices: draw, take
/// keys, close a pane.
const SLICE_REST: Duration = Duration::from_millis(4);

impl TerminalView {
    /// Takes output of the program: one slice of it into the grid now,
    /// the rest by and by.
    pub(super) fn feed_in_slices(&mut self, bytes: &[u8], cx: &mut Context<Self>) {
        self.backlog.push(bytes);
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

    /// One slice now; the rest by and by.
    fn work_on_what_waits(&mut self, cx: &mut Context<Self>) {
        self.backlog.work(&mut self.terminal);
        if self.backlog.is_empty() || self.feeding {
            return;
        }
        self.feeding = true;
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(SLICE_REST).await;
            let more = this
                .update(cx, |this, cx| {
                    this.backlog.work(&mut this.terminal);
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

    /// Feeds the grid everything that waits, before something that has to
    /// find it as the output left it: a new size (the output before was
    /// written for the old one), or the closing to clients of all the
    /// pane holds (what waits is from before, too).
    pub(super) fn feed_what_waits(&mut self) {
        self.backlog.finish(&mut self.terminal);
    }

    /// Whether output waits that is not in the grid yet.
    pub fn output_waits(&self) -> bool {
        !self.backlog.is_empty()
    }
}
