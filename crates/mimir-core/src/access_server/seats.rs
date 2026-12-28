//! Places among the connections that give way (finding L5 of the audit of
//! the control interface, 24 December 2026; narrowed after finding GF-M3 of
//! the review of its first form).
//!
//! The server serves a few clients at once and had no limit for a client
//! that is silent: any process of the user (an agent in a pane, also in an
//! isolated one) could take every place and keep `mimir mcp` out for as
//! long as it liked, without a single call in the log. Now, when every
//! place is taken and another client comes, one admitted client may be
//! asked to give its place:
//!
//! - one that never made a call since its hello and has been silent for
//!   [`super::Limits::yield_after`] (a minute): it holds a place and uses
//!   nothing;
//! - or one that has made calls and has been silent for
//!   [`super::Limits::yield_after_calls`] (ten minutes).
//!
//! A client inside a call never gives way, and at most one client is asked
//! in [`super::Limits::yield_pause`] (a minute). The first form took the
//! place of whoever had been silent for a minute: the adapter of an agent
//! is silent for minutes while the agent thinks, so any local process
//! could put the user's real client out, which it could not before, and
//! keep the places with a call a minute. A client that worked within the
//! last ten minutes keeps its place now, as it did before the finding.
//!
//! Every client that gives way is told to the gate before its connection
//! ends ([`crate::access::Service::gave_way`]): the audit log gets an entry
//! that names it and says whether permissions "for this pane" went with
//! the connection. `mimir mcp` opens its connection anew before its next
//! call (`crate::mcp`).
//!
//! Since 27 December 2026 only a client the gate has admitted by its key gets
//! a place or asks another for its own (`docs/SPEC.md`, "Schlüssel je
//! KI-Client"). A client that keeps calling keeps its place; every call is in
//! the audit log under its name, and the user can remove it.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use tokio::sync::Notify;
use tokio::time::Instant;

/// When a silent client gives its place.
#[derive(Debug, Clone, Copy)]
pub(super) struct Yielding {
    /// The silence after which a client that never called gives way.
    pub(super) never_called: Duration,
    /// The silence after which a client that has called gives way.
    pub(super) after_calls: Duration,
    /// The least time between two clients that are asked to leave.
    pub(super) pause: Duration,
}

/// The admitted connections, by their number.
#[derive(Default)]
pub(super) struct Seats(Mutex<Held>);

#[derive(Default)]
struct Held {
    seats: BTreeMap<u64, Taken>,
    /// When a client was last asked to leave.
    last_asked: Option<Instant>,
}

struct Taken {
    /// Since when the client is silent; `None` while a call of it is under
    /// way, and once it was asked to leave.
    silent_since: Option<Instant>,
    /// Whether it has sent anything since its hello.
    called: bool,
    leave: Arc<Notify>,
}

/// The place of one admitted connection. Dropping it gives the place up.
pub(super) struct Seat<'a> {
    seats: &'a Seats,
    connection: u64,
    leave: Arc<Notify>,
}

impl Seats {
    fn held(&self) -> MutexGuard<'_, Held> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The place of a connection that was just admitted: silent from now.
    pub(super) fn take(&self, connection: u64) -> Seat<'_> {
        let leave = Arc::new(Notify::new());
        self.held().seats.insert(
            connection,
            Taken {
                silent_since: Some(Instant::now()),
                called: false,
                leave: Arc::clone(&leave),
            },
        );
        Seat {
            seats: self,
            connection,
            leave,
        }
    }

    /// Asks one client to leave, if one may be asked (see the description
    /// of this module): the one silent longest among those that have been
    /// silent long enough for what they are. `true` if one was asked: its
    /// place becomes free in a moment.
    pub(super) fn ask_one_to_leave(&self, yielding: Yielding) -> bool {
        let now = Instant::now();
        let mut held = self.held();
        let paused = held
            .last_asked
            .is_some_and(|last| now.saturating_duration_since(last) < yielding.pause);
        if paused {
            return false;
        }
        let longest = held
            .seats
            .iter()
            .filter_map(|(connection, taken)| {
                Some((taken.silent_since?, taken.called, *connection))
            })
            .filter(|(since, called, _)| {
                let needed = if *called {
                    yielding.after_calls
                } else {
                    yielding.never_called
                };
                now.saturating_duration_since(*since) >= needed
            })
            .map(|(since, _, connection)| (since, connection))
            .min();
        let Some((_, connection)) = longest else {
            return false;
        };
        if let Some(taken) = held.seats.get_mut(&connection) {
            // Not asked twice for two newcomers.
            taken.silent_since = None;
            taken.leave.notify_one();
        }
        held.last_asked = Some(now);
        true
    }
}

impl Seat<'_> {
    /// The client is waited for: silent from now.
    pub(super) fn silent(&self) {
        if let Some(taken) = self.seats.held().seats.get_mut(&self.connection) {
            taken.silent_since = Some(Instant::now());
        }
    }

    /// A call of the client begins, once it was looked at where it runs: it
    /// is not silent while it is served, and it is one that has called.
    pub(super) fn heard(&self) {
        if let Some(taken) = self.seats.held().seats.get_mut(&self.connection) {
            taken.silent_since = None;
            taken.called = true;
        }
    }

    /// Returns when this client was asked to give its place.
    pub(super) async fn asked_to_leave(&self) {
        self.leave.notified().await;
    }
}

impl Drop for Seat<'_> {
    fn drop(&mut self) {
        self.seats.held().seats.remove(&self.connection);
    }
}
