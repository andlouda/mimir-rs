//! Output on its way into the grid of a pane and on to the clients, and
//! what Mimir says about it at places among it.
//!
//! The grid of the pane is one of several that are fed its output: the
//! window keeps a copy, and so may any other client. They show the same
//! screen only if all of them get the same things in the same order and do
//! the same with them. So nothing happens to the grid here that is not
//! also told: output goes on as `Event::Output`, a mark as `Event::Mark`,
//! each right behind what the grid took before it (docs/SPEC.md, "Ein
//! Gitter entscheidet"; finding TB-1 of the review of 25 December 2026:
//! the pane ended an open update on its own grid in a way of its own, and
//! the copies, told with other bytes, read on differently).

use mimir_proto::{ClosedWhy, Event, PaneMark};

use super::Pane;
use crate::pty::OutputPiece;

impl Pane {
    /// Takes output of the program: into the grid, and on to the client.
    pub(super) fn fed(&mut self, bytes: Vec<u8>) {
        if bytes.is_empty() {
            return;
        }
        let requests = self.terminal.feed(&bytes);
        // Output that was on its way when the isolation was lifted: closed
        // like what stood before it. The window counts the same pieces
        // from the same place and closes its copy as it feeds each
        // ([`super::CLOSED_TAIL`]); the event behind the piece says it once
        // more.
        let tail = self.close_tail > 0;
        if tail {
            self.close_tail -= 1;
            self.terminal.close_to_clients();
        }
        self.outbox.push_back(Event::Output {
            pane: self.id,
            bytes,
        });
        self.apply(requests);
        // Behind the events of the piece, so that a title it set is held
        // back as well.
        if tail {
            self.outbox.push_back(Event::PaneClosedToClients {
                pane: self.id,
                why: ClosedWhy::Tail,
            });
        }
    }

    /// Takes what Mimir says about the output at this place of it: the
    /// grid of the pane applies it the one way every grid does
    /// (`Terminal::mark`), and every client is told at the same place.
    pub(super) fn mark(&mut self, mark: PaneMark) {
        let requests = self.terminal.mark(mark);
        self.outbox.push_back(Event::Mark {
            pane: self.id,
            mark,
        });
        self.apply(requests);
    }

    /// Takes output with marks among it, piece by piece.
    pub(super) fn marked(&mut self, pieces: Vec<OutputPiece>) {
        for piece in pieces {
            match piece {
                OutputPiece::Bytes(bytes) => self.fed(bytes),
                OutputPiece::Mark(mark) => self.mark(mark),
            }
        }
    }
}
