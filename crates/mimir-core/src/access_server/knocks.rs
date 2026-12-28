//! The connections that have not said hello yet (`docs/SPEC.md`, "Schlüssel
//! je KI-Client", "Ohne Schlüssel kein Platz"; finding M2 of the review of 27
//! December 2026).
//!
//! They have no place among the clients: any program of the user can open a
//! connection and say nothing, and four of those kept every client out. They
//! stand in a room of their own, a small one, for a short time. When it is
//! full the one that has stood there longest goes, never the newcomer: a
//! client says its hello at once and has left the room long before that, so
//! no number of silent connections keeps it out.

use std::collections::VecDeque;
use std::future::Future;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use tokio::sync::Notify;
use tokio::time::timeout;

/// Those that stand there, the oldest first.
#[derive(Default)]
pub(super) struct Knocks(Mutex<Standing>);

#[derive(Default)]
struct Standing {
    last: u64,
    waiting: VecDeque<(u64, Arc<Notify>)>,
}

/// One of them. Dropping it leaves the room.
pub(super) struct Knocking {
    knocks: Arc<Knocks>,
    number: u64,
    leave: Arc<Notify>,
}

impl Knocks {
    fn standing(&self) -> MutexGuard<'_, Standing> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Lets one in, and sends the oldest away where there are `most` already.
    pub(super) fn enter(self: &Arc<Self>, most: usize) -> Knocking {
        let leave = Arc::new(Notify::new());
        let mut standing = self.standing();
        while standing.waiting.len() >= most.max(1) {
            if let Some((_, oldest)) = standing.waiting.pop_front() {
                oldest.notify_one();
            }
        }
        standing.last = standing.last.wrapping_add(1);
        let number = standing.last;
        standing.waiting.push_back((number, Arc::clone(&leave)));
        drop(standing);
        Knocking {
            knocks: Arc::clone(self),
            number,
            leave,
        }
    }
}

impl Knocking {
    /// Returns when it has to go for a newcomer.
    pub(super) async fn sent_away(&self) {
        self.leave.notified().await;
    }
}

/// How long a connection that has to go for a newcomer is still listened to.
/// Short: each of a flood stays open for as long.
const LAST_MOMENT: Duration = Duration::from_millis(20);

/// What was `said`, or `None` for one that has to `leave` before it said
/// anything. Who has said it already is not sent away unheard (finding N9):
/// the hello can lie there without its task having looked, so one that has to
/// leave is listened to for [`LAST_MOMENT`] more.
pub(super) async fn heard_or_sent_away<T>(
    said: impl Future<Output = T>,
    leave: impl Future<Output = ()>,
) -> Option<T> {
    tokio::pin!(said);
    tokio::select! {
        biased;
        first = &mut said => Some(first),
        () = leave => timeout(LAST_MOMENT, said).await.ok(),
    }
}

impl Drop for Knocking {
    fn drop(&mut self) {
        let mut standing = self.knocks.standing();
        standing
            .waiting
            .retain(|(number, _)| *number != self.number);
    }
}

#[cfg(test)]
mod crowd_tests;

#[cfg(test)]
mod heard_tests;

#[cfg(test)]
mod tests {
    use super::*;

    /// Fails if the newcomer or the one before it goes: a client that is just
    /// saying its hello would be sent away by the next silent connection.
    #[tokio::test]
    async fn the_one_that_has_stood_there_longest_goes() {
        let knocks = Arc::new(Knocks::default());
        let standing: Vec<Knocking> = (0..4).map(|_| knocks.enter(3)).collect();
        let short = Duration::from_millis(20);
        for (at, one) in standing.iter().enumerate() {
            let goes = timeout(short, one.sent_away()).await.is_ok();
            assert_eq!(goes, at == 0, "{at}");
        }
    }
}
