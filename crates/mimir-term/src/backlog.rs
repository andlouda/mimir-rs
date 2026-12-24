//! Output that waits for a terminal which is fed in slices.
//!
//! The window keeps a grid of its own for every pane and feeds it on the
//! thread that draws and takes the keys. A program can write faster than
//! any grid parses, and some sequences cost far more than their bytes: fed
//! in one go, such output stops the whole window, the way to close the
//! pane included (finding T-4 of the audit of the terminal of 24 December
//! 2026). So the window feeds a slice ([`Backlog::work`]), lets everything
//! else have its turn, and comes back for the rest.
//!
//! A slice is measured in work, not in time: bytes of output plus the
//! characters that repeats wrote ([`SLICE_WORK`]). The same output is
//! therefore cut at the same places on every machine and in every test.

use crate::limits::{MAX_BACKLOG, SLICE_PIECE, SLICE_WORK};
use crate::terminal::{Terminal, TerminalEvent};

/// Output in the order it came, and how far it has been fed.
#[derive(Debug, Default)]
pub struct Backlog {
    bytes: Vec<u8>,
    /// Where the bytes begin that are not fed yet.
    fed: usize,
}

impl Backlog {
    /// Adds output behind what waits already.
    pub fn push(&mut self, bytes: &[u8]) {
        // What is fed already makes room first.
        if self.fed > 0 && self.fed >= self.bytes.len() / 2 {
            self.bytes.drain(..self.fed);
            self.fed = 0;
        }
        self.bytes.extend_from_slice(bytes);
    }

    /// Whether nothing waits.
    pub fn is_empty(&self) -> bool {
        self.fed == self.bytes.len()
    }

    /// How many bytes wait.
    pub fn len(&self) -> usize {
        self.bytes.len() - self.fed
    }

    /// Feeds `terminal` one slice of what waits and returns what the
    /// program asked for in it. More than one slice only while more than
    /// [`MAX_BACKLOG`] bytes wait: output that comes faster than it is fed
    /// for good must not pile up without end.
    pub fn work(&mut self, terminal: &mut Terminal) -> Vec<TerminalEvent> {
        self.feed(terminal, SLICE_WORK)
    }

    /// Feeds `terminal` everything that waits: before anything that has to
    /// find the grid as the output left it, such as a new size.
    pub fn finish(&mut self, terminal: &mut Terminal) -> Vec<TerminalEvent> {
        self.feed(terminal, usize::MAX)
    }

    fn feed(&mut self, terminal: &mut Terminal, most: usize) -> Vec<TerminalEvent> {
        let mut events = Vec::new();
        let mut work: usize = 0;
        // Repeats from before this slice are not its work.
        terminal.take_repeated();
        while !self.is_empty() && (work < most || self.len() > MAX_BACKLOG) {
            let end = self.bytes.len().min(self.fed + SLICE_PIECE);
            events.extend(terminal.feed(&self.bytes[self.fed..end]));
            work = work
                .saturating_add(end - self.fed)
                .saturating_add(terminal.take_repeated());
            self.fed = end;
        }
        if self.is_empty() {
            // A flood does not leave its room behind.
            self.bytes = Vec::new();
            self.fed = 0;
        }
        events
    }
}
