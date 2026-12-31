//! The second entry of a call in the log, and the tools that go on after
//! their client has left.
//!
//! No entry of a call is written on a thread of the core: the log may be
//! somebody else's for a while (`crate::audit::RECORD_PATIENCE`), and the
//! core has two threads for everything (finding R25 of the seventh review).

use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex, PoisonError};
use std::task::{Context, Poll};

use tokio::runtime::Handle;
use tokio::task::JoinHandle;
use tokio::time::timeout;

use super::{AnswerWay, Carried, Clock, Refusal, Reply, State, LEFT_PATIENCE};
use crate::audit::{AuditEntry, AuditOutcome, AuditSink};
use crate::talk_permit::TalkPermit;

/// How many tools may still be carried out for one client after it left,
/// and for all together, before its next call is refused: a client that
/// calls, goes and comes back would otherwise have any number under way.
///
/// The bound for all together holds a client only if it left something
/// behind itself (finding C13 of the review of 24 December 2026). A client
/// is known by the name it gives itself: one that takes a new name for
/// every connection filled all sixteen places, and every other client was
/// refused for up to a minute. A client that left nothing behind always
/// has its place.
pub const MAX_LEFT_PER_CLIENT: usize = 4;
pub const MAX_LEFT_ALL_CLIENTS: usize = 16;
/// How many tools at most go on for clients that have left, whatever names
/// they gave themselves. Beyond it a tool whose client leaves is not waited
/// for: the window does what it was told all the same, and the log says
/// that what came of it is not known, as it does when Mimir ends.
pub const MAX_LEFT_KEPT: usize = 64;

/// Whom something is counted for: the role and the name of a client.
type Client = (&'static str, String);

/// An entry the log is owed: written when this is dropped. So it is written
/// also where the thread it was handed to does not come to it any more,
/// because the runtime ends. One that cannot be written is counted, and the
/// window says so.
struct Owed {
    audit: Arc<dyn AuditSink>,
    entry: AuditEntry,
}

impl Drop for Owed {
    fn drop(&mut self) {
        // Its loss changes nothing about what happened, but is never silent.
        self.audit.record_or_count(&self.entry);
    }
}

impl Owed {
    /// Has it written away from the threads of the core. What comes back is
    /// done once it is; nobody has to wait for it.
    fn write_aside(self) -> Option<JoinHandle<()>> {
        match Handle::try_current() {
            Ok(runtime) => Some(runtime.spawn_blocking(move || drop(self))),
            Err(_) => None,
        }
    }
}

/// Writes an entry whose loss changes nothing, away from the threads of the
/// core, and waits for it: what a client is told comes after its entry.
pub(super) async fn note(audit: Arc<dyn AuditSink>, entry: AuditEntry) {
    if let Some(written) = (Owed { audit, entry }).write_aside() {
        let _ = written.await;
    }
}

/// A call the log says was let through, for as long as the log does not say
/// what became of it. The call holds one, and so does the tool while it is
/// carried out ([`Carrying`]); when the last of them is dropped the second
/// entry is written, with what stands then. There is no other way to that
/// entry, so none can leave it out: neither an early return nor a future
/// that is dropped because the client went (the rest of finding G13).
/// Without it, `allowed` would stand alone in the log, and nobody could say
/// whether the call was carried out.
#[derive(Clone)]
pub(super) struct OpenCall(Arc<OpenEntry>);

struct OpenEntry {
    audit: Arc<dyn AuditSink>,
    clock: Clock,
    /// The entry as it is written if nothing more happens; `None` once it
    /// is handed over.
    entry: Mutex<Option<AuditEntry>>,
}

impl OpenCall {
    /// Writes that a call is let through. `None` if that cannot be written.
    /// What it gives back owes the log the second entry, from the moment
    /// the first one stands: also if nobody waits for this any more.
    pub(super) async fn let_through(
        audit: Arc<dyn AuditSink>,
        clock: Clock,
        allowed: AuditEntry,
    ) -> Option<Self> {
        let write = move || {
            audit.record(&allowed).ok()?;
            Some(Self(Arc::new(OpenEntry {
                audit,
                clock,
                entry: Mutex::new(Some(AuditEntry {
                    outcome: AuditOutcome::ClientLeft,
                    ..allowed
                })),
            })))
        };
        match Handle::try_current() {
            Ok(runtime) => runtime.spawn_blocking(write).await.ok().flatten(),
            Err(_) => write(),
        }
    }

    /// What became of the call if it ends now.
    pub(super) fn stands(&self, outcome: AuditOutcome) {
        let mut entry = self.0.entry.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(entry) = entry.as_mut() {
            entry.outcome = outcome;
        }
    }

    /// The user said yes to the question about this call, and the window
    /// said how the yes came: the second entry names it. Nothing else let
    /// the call through, or the user would not have been asked.
    pub(super) fn allowed_by_the_user(&self, way: Option<AnswerWay>) {
        let Some(way) = way else {
            return;
        };
        let mut entry = self.0.entry.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(entry) = entry.as_mut() {
            entry.allowed_by = Some(way.word().to_owned());
        }
    }

    /// The call is over, and this came of it. Done once that is in the log,
    /// unless its tool is still under way and owes the entry.
    pub(super) async fn ends(self, outcome: AuditOutcome) {
        self.stands(outcome);
        let written = Arc::into_inner(self.0)
            .and_then(|entry| entry.owed())
            .and_then(Owed::write_aside);
        if let Some(written) = written {
            let _ = written.await;
        }
    }
}

impl OpenEntry {
    /// The entry with the time of now, once.
    fn owed(&self) -> Option<Owed> {
        let mut entry = self
            .entry
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()?;
        entry.time = (self.clock)();
        Some(Owed {
            audit: Arc::clone(&self.audit),
            entry,
        })
    }
}

impl Drop for OpenEntry {
    fn drop(&mut self) {
        if let Some(owed) = self.owed() {
            drop(owed.write_aside());
        }
    }
}

/// How many tools are carried out for clients that have left.
#[derive(Debug, Default)]
pub(super) struct LeftWork {
    of: HashMap<Client, usize>,
    all: usize,
}

impl LeftWork {
    /// Whether another call of this client may begin: it has left fewer
    /// than its own share behind, and is held to the bound for all only if
    /// some of what is under way is its own.
    pub(super) fn has_room(&self, client: &Client) -> bool {
        let mine = self.of.get(client).copied().unwrap_or(0);
        mine < MAX_LEFT_PER_CLIENT && (mine == 0 || self.all < MAX_LEFT_ALL_CLIENTS)
    }
}

/// One tool that is carried out for a client that has left. Dropping it
/// gives the place back.
struct LeftPlace {
    state: Arc<Mutex<State>>,
    client: Client,
}

impl LeftPlace {
    /// A place for one more; `None` once [`MAX_LEFT_KEPT`] are taken.
    fn take(state: Arc<Mutex<State>>, client: Client) -> Option<Self> {
        {
            let mut held = state.lock().unwrap_or_else(PoisonError::into_inner);
            if held.left_work.all >= MAX_LEFT_KEPT {
                return None;
            }
            *held.left_work.of.entry(client.clone()).or_default() += 1;
            held.left_work.all += 1;
        }
        Some(Self { state, client })
    }
}

impl Drop for LeftPlace {
    fn drop(&mut self) {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let left = &mut state.left_work;
        left.all = left.all.saturating_sub(1);
        if let Some(mine) = left.of.get_mut(&self.client) {
            *mine = mine.saturating_sub(1);
            if *mine == 0 {
                left.of.remove(&self.client);
            }
        }
    }
}

/// A tool that is being carried out (`Gate::carry`). Dropped before its
/// answer is there, because the client of the call went, it goes on on a
/// task of its own for at most [`LEFT_PATIENCE`]: the window does what it
/// was told either way, and the log has to say what came of it. Text and
/// Enter for an agent are the exception: what has not gone in by then does
/// not go in any more (`permit`).
pub(super) struct Carrying {
    /// `None` once it is done.
    work: Option<Reply<'static, Result<Carried, Refusal>>>,
    /// Whom it is counted for if it is left behind; `None` for a call that
    /// came over no connection.
    client: Option<Client>,
    state: Arc<Mutex<State>>,
    /// What lets its text and Enter go to an agent, where it is such a call
    /// (`auto_mode::talking`). It ends when the client goes: nobody is left
    /// to hear what came of the Enter, and the user who disconnects a client
    /// means its Enter as well (finding M2 of the review of
    /// `d5067bfd..52146341`).
    permit: Option<TalkPermit>,
}

impl Carrying {
    pub(super) fn new(
        work: Reply<'static, Result<Carried, Refusal>>,
        client: Option<Client>,
        state: Arc<Mutex<State>>,
        permit: Option<TalkPermit>,
    ) -> Self {
        Self {
            work: Some(work),
            client,
            state,
            permit,
        }
    }
}

impl Future for Carrying {
    type Output = Result<Carried, Refusal>;

    fn poll(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Self::Output> {
        let Some(work) = self.work.as_mut() else {
            return Poll::Pending;
        };
        let polled = work.as_mut().poll(context);
        if polled.is_ready() {
            self.work = None;
        }
        polled
    }
}

impl Drop for Carrying {
    fn drop(&mut self) {
        let Some(work) = self.work.take() else {
            return;
        };
        // The client went before the answer was there: nothing more of it
        // goes into the pane. What is left of the work goes on below so that
        // the log says what came of it, and finds the permit ended right
        // before each write.
        if let Some(permit) = self.permit.take() {
            permit.end();
        }
        // Without a runtime (Mimir ends) the work is dropped here, and the
        // log says that what became of it is not known.
        if let Ok(runtime) = Handle::try_current() {
            let place = match self.client.take() {
                Some(client) => match LeftPlace::take(Arc::clone(&self.state), client) {
                    Some(place) => Some(place),
                    // No place left: nobody waits for it, and the log says
                    // that what came of it is not known.
                    None => return,
                },
                None => None,
            };
            runtime.spawn(async move {
                let _ = timeout(LEFT_PATIENCE, work).await;
                drop(place);
            });
        }
    }
}
