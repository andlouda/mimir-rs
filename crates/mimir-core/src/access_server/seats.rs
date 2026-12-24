//! Places among the connections that give way (finding L5 of the audit of
//! the control interface, 24 December 2026).
//!
//! The server serves a few clients at once and had no limit for a client
//! that is silent: any process of the user (an agent in a pane, also in an
//! isolated one) could take every place and keep `mimir mcp` out for as
//! long as it liked, without a single call in the log. Now, when every
//! place is taken and another client comes, the admitted client that has
//! been silent longest gives its place, if it has been silent for at least
//! [`super::Limits::yield_after`]. A client inside a call never gives way.
//!
//! This does not make a place safe from a program that keeps calling: the
//! socket admits every process of the user (`docs/SPEC.md`). But keeping a
//! place now costs a call a minute, and every call is in the audit log and
//! on the page "AI". `mimir mcp` opens its connection anew before its next
//! call if Mimir closed it meanwhile (`crate::mcp`), so giving way loses
//! an agent nothing but what the user allowed "for this pane", which
//! belongs to the connection.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use tokio::sync::Notify;
use tokio::time::Instant;

/// The admitted connections, by their number.
#[derive(Default)]
pub(super) struct Seats(Mutex<BTreeMap<u64, Held>>);

struct Held {
    /// Since when the client is silent; `None` while a call of it is under
    /// way, and once it was asked to leave.
    silent_since: Option<Instant>,
    leave: Arc<Notify>,
}

/// The place of one admitted connection. Dropping it gives the place up.
pub(super) struct Seat<'a> {
    seats: &'a Seats,
    connection: u64,
    leave: Arc<Notify>,
}

impl Seats {
    fn held(&self) -> MutexGuard<'_, BTreeMap<u64, Held>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The place of a connection that was just admitted: silent from now.
    pub(super) fn take(&self, connection: u64) -> Seat<'_> {
        let leave = Arc::new(Notify::new());
        self.held().insert(
            connection,
            Held {
                silent_since: Some(Instant::now()),
                leave: Arc::clone(&leave),
            },
        );
        Seat {
            seats: self,
            connection,
            leave,
        }
    }

    /// Asks the client that has been silent longest to leave, if it has
    /// been silent for at least `after`. `true` if one was asked: its place
    /// becomes free in a moment.
    pub(super) fn ask_the_most_silent_to_leave(&self, after: Duration) -> bool {
        let now = Instant::now();
        let mut held = self.held();
        let longest = held
            .iter()
            .filter_map(|(connection, held)| Some((held.silent_since?, *connection)))
            .filter(|(since, _)| now.saturating_duration_since(*since) >= after)
            .min();
        let Some((_, connection)) = longest else {
            return false;
        };
        if let Some(held) = held.get_mut(&connection) {
            // Not asked twice for two newcomers.
            held.silent_since = None;
            held.leave.notify_one();
        }
        true
    }
}

impl Seat<'_> {
    fn set(&self, silent_since: Option<Instant>) {
        if let Some(held) = self.seats.held().get_mut(&self.connection) {
            held.silent_since = silent_since;
        }
    }

    /// The client is waited for: silent from now.
    pub(super) fn silent(&self) {
        self.set(Some(Instant::now()));
    }

    /// A message of the client came: it is not silent while it is served.
    pub(super) fn heard(&self) {
        self.set(None);
    }

    /// Returns when this client was asked to give its place.
    pub(super) async fn asked_to_leave(&self) {
        self.leave.notified().await;
    }
}

impl Drop for Seat<'_> {
    fn drop(&mut self) {
        self.seats.held().remove(&self.connection);
    }
}
