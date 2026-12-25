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
//! A slice is measured in work, not in time: bytes of output plus what the
//! terminal counts for sequences that cost more than their bytes
//! ([`SLICE_WORK`]). The same output is therefore cut at the same places on
//! every machine and in every test.
//!
//! What waits is not output alone. Whatever has its place among the output
//! stands in the same line and is applied when its turn comes: what Mimir
//! says about the output ([`Mark`]). So the grid of the window goes
//! through the same states as the grid of the pane's owner, only later.

use std::collections::VecDeque;

use crate::limits::{MAX_BACKLOG, SLICE_PIECE, SLICE_WORK};
use crate::terminal::Terminal;
use crate::Mark;

/// One thing that waits for the grid.
#[derive(Debug)]
enum Item {
    Output(Vec<u8>),
    Mark(Mark),
}

/// What waits for a terminal, in the order it came.
#[derive(Debug, Default)]
pub struct Backlog {
    items: VecDeque<Item>,
    /// How much of the first item is fed already, if it is output.
    fed: usize,
    /// How many bytes of output wait.
    waiting: usize,
}

impl Backlog {
    /// Adds output behind what waits already.
    pub fn push(&mut self, bytes: &[u8]) {
        if bytes.is_empty() {
            return;
        }
        self.waiting += bytes.len();
        let alone = self.items.len() == 1;
        match self.items.back_mut() {
            Some(Item::Output(last)) => {
                // What is fed of it already makes room first.
                if alone && self.fed >= last.len() / 2 {
                    last.drain(..self.fed);
                    self.fed = 0;
                }
                last.extend_from_slice(bytes);
            }
            _ => self.items.push_back(Item::Output(bytes.to_vec())),
        }
    }

    /// Adds what Mimir says about the output at this place of it.
    pub fn push_mark(&mut self, mark: Mark) {
        self.items.push_back(Item::Mark(mark));
    }

    /// Whether nothing waits.
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// How many bytes of output wait.
    pub fn len(&self) -> usize {
        self.waiting
    }

    /// Feeds `terminal` one slice of what waits. More than one slice only
    /// while more than [`MAX_BACKLOG`] bytes wait: output that comes faster
    /// than it is fed for good must not pile up without end.
    ///
    /// What the program asks for in the output is not collected: the
    /// owner of the program answers it, not a copy of its grid.
    pub fn work(&mut self, terminal: &mut Terminal) {
        self.feed(terminal, SLICE_WORK);
    }

    /// Feeds `terminal` everything that waits: before anything that has to
    /// find the grid as the output left it.
    pub fn finish(&mut self, terminal: &mut Terminal) {
        self.feed(terminal, usize::MAX);
    }

    fn feed(&mut self, terminal: &mut Terminal, most: usize) {
        let mut work: usize = 0;
        // Repeats from before this slice are not its work.
        terminal.take_repeated();
        while work < most || self.waiting > MAX_BACKLOG {
            match self.items.front() {
                None => break,
                Some(Item::Mark(mark)) => {
                    let mark = *mark;
                    self.items.pop_front();
                    terminal.mark(mark);
                }
                Some(Item::Output(bytes)) => {
                    let length = bytes.len();
                    let end = length.min(self.fed + SLICE_PIECE);
                    terminal.feed(&bytes[self.fed..end]);
                    work = work
                        .saturating_add(end - self.fed)
                        .saturating_add(terminal.take_repeated());
                    self.waiting -= end - self.fed;
                    self.fed = end;
                    if end == length {
                        self.items.pop_front();
                        self.fed = 0;
                    }
                }
            }
        }
    }
}
